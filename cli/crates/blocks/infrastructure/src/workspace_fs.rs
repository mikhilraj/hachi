//! Read-only consumer workspace scanner, non-destructive `toml_edit` patchers, and wiring inspector.

use crate::catalog_fs::read_dir_string_optional;
use crate::kernel_syntax::{BoundedSourceRead, extract_canonical_kernel_api};
use blocks_application::glob::{
    CargoGlob, contains_glob_meta, is_excluded_path, normalize_workspace_exclude,
};
use blocks_application::install::LOCK_REL_PATH;
use blocks_application::ports::{
    CrateDepEdgeSpec, CrateDepKind, CrateDepObserved, CratePackageObserved, KernelCrateApi,
    KernelManifestObserved, LocalCrateObserved, OwnerEntryObserved, OwnerEntrySpec,
    WorkspaceDepObserved, WorkspaceDepSpec, WorkspacePackageFields, WorkspaceStore,
    WorkspaceWiringSnapshot,
};
use blocks_domain::model::{
    BlocksLock, CatalogSourceKind, InstallMode, LocalOwner, LockedBlock, LockedFile, UpdatePolicy,
    WorkspaceLocalView, join_workspace_rel_path, normalize_workspace_root,
};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::Dir;
use shared_serialization_infrastructure::{serde, toml, toml_edit};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_GLOB_DEPTH: usize = 32;
const MAX_GLOB_WALK_DIRS: usize = 4_096;
const MAX_GLOB_ENTRIES: usize = 16_384;
const MAX_IMPLICIT_MEMBERS: usize = 4_096;
const MAX_PATH_DEP_DEPTH: usize = 64;

enum PathWorkItem {
    /// Member of the inspected workspace (keyed by workspace-relative path, e.g. `"."`, `"crates/app"`, or `"../tools"`).
    WorkspaceMember(String),
    /// External, excluded, or nested-workspace local path crate (keyed by repo-relative normalized dir).
    ExternalPathCrate(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PathVisitState {
    NonMember {
        is_nested_workspace: bool,
        opts_into_this_workspace: bool,
        has_wrong_workspace_for_member: bool,
    },
    Member,
    Failed,
}

#[derive(Debug)]
struct GlobExpansion {
    matched: Vec<String>,
    missing_manifest_dirs: Vec<String>,
    raw_hits: Vec<usize>,
}

enum ExternalWorkspaceCacheEntry {
    Missing,
    NotWorkspace,
    Invalid(String),
    Workspace {
        excludes: Vec<String>,
        deps: BTreeMap<String, WorkspaceDepObserved>,
    },
}

/// Read-only workspace adapter (never writes files directly; all writes flow through `hachi_apply_plan`).
#[derive(Clone, Debug)]
pub struct FsWorkspaceStore {
    repo_root: PathBuf,
}

impl FsWorkspaceStore {
    pub fn new(repo_root: impl Into<PathBuf>) -> Self {
        Self {
            repo_root: repo_root.into(),
        }
    }

    fn known_rust_workspaces(target: Option<&str>) -> Vec<(&'static str, &'static str)> {
        let all = [
            ("rust-backend", "backend"),
            ("rust-sdk", "sdk"),
            ("rust-runtime", "runtime"),
            ("wasm-runtime", "wasm"),
            ("desktop", "desktop"),
            ("graphics", "graphics"),
        ];
        match target {
            Some(t) => all.into_iter().filter(|(id, _)| *id == t).collect(),
            None => all.to_vec(),
        }
    }
    fn push_canonical_kernel_owner(&self, view: &mut WorkspaceLocalView) -> Result<()> {
        // Check canonical cross-workspace contracts kernel crate with exact package name check.
        if let Some(kernel_manifest) = self.inspect_canonical_kernel_manifest()?
            && kernel_manifest.parse_error.is_none()
            && kernel_manifest.package_name.as_deref() == Some("shared-kernel-domain")
        {
            view.has_shared_kernel_domain = true;
            view.owners.push(LocalOwner {
                target: "_cross_target".into(),
                workspace_root: "contracts".into(),
                slot: "kernel".into(),
                layer: "domain".into(),
                crate_path: "contracts/crates/shared/kernel/domain".into(),
                package_name: "shared-kernel-domain".into(),
                owns_external: vec![],
                source: "kernel".into(),
                is_kernel_port: true,
            });
        }
        Ok(())
    }

    fn scan_workspace_root(&self, target_id: &str, ws_root: &str, view: &mut WorkspaceLocalView) {
        let norm_ws = normalize_workspace_root(ws_root);
        let ws_dir = if norm_ws == "." {
            self.repo_root.clone()
        } else {
            self.repo_root.join(&norm_ws)
        };
        if !ws_dir.is_dir() {
            return;
        }
        // Read workspace dependency aliases without blindly trusting a `shared-kernel-domain` key.
        // Supports both `[workspace.dependencies]` tables and inline `[workspace] dependencies = {}`.
        let ws_cargo_path = ws_dir.join("Cargo.toml");
        let mut ws_aliases: BTreeMap<String, String> = BTreeMap::new();
        if let Ok(raw) = fs::read_to_string(&ws_cargo_path)
            && let Ok(doc) = raw.parse::<toml_edit::DocumentMut>()
            && let Some(deps) = doc
                .get("workspace")
                .and_then(|w| w.get("dependencies"))
                .and_then(|d| d.as_table_like())
        {
            for (key, item) in deps.iter() {
                if let Some(pkg) = item
                    .as_table_like()
                    .and_then(|t| t.get("package"))
                    .and_then(|v| v.as_str())
                {
                    ws_aliases.insert(key.to_string(), pkg.to_string());
                }
            }
        }

        // Read declared owners strictly from `<ws_root>/dependency-owners.toml` if present
        // (supporting both catalog `owns_external` and SDK rulebook `external` keys).
        let mut recorded_external: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let owners_path = ws_dir.join("dependency-owners.toml");
        if let Ok(raw) = fs::read_to_string(&owners_path)
            && let Ok(table) = raw.parse::<toml::Table>()
            && let Some(owners) = table.get("owners").and_then(toml::Value::as_table)
        {
            for (k, v) in owners {
                if let Some(tbl) = v.as_table() {
                    let cpath = tbl
                        .get("crate_path")
                        .and_then(toml::Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            // Support SDK rulebook key form `[owners.shared-<cap>-<layer>]`
                            // when `crate_path` is omitted.
                            k.strip_prefix("shared-")
                                .and_then(|rest| rest.rsplit_once('-'))
                                .map(|(cap, layer)| format!("crates/shared/{cap}/{layer}"))
                                .unwrap_or_default()
                        });
                    let mut exts: BTreeSet<String> = BTreeSet::new();
                    for field in ["owns_external", "external"] {
                        if let Some(arr) = tbl.get(field).and_then(toml::Value::as_array) {
                            for item in arr.iter().filter_map(toml::Value::as_str) {
                                exts.insert(item.replace('_', "-"));
                            }
                        }
                    }
                    if !cpath.is_empty() {
                        recorded_external.entry(cpath).or_default().extend(exts);
                    }
                }
            }
        }

        // Scan physical `<ws_root>/crates/shared/<slot>/<layer>/Cargo.toml` crates.
        let shared_root = ws_dir.join("crates/shared");
        if !shared_root.is_dir() {
            return;
        }
        let Ok(slot_entries) = fs::read_dir(&shared_root) else {
            return;
        };
        let mut slot_dirs: Vec<PathBuf> = slot_entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| p.is_dir())
            .collect();
        slot_dirs.sort();

        for slot_dir in slot_dirs {
            let Some(slot_name) = slot_dir.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            for layer in ["domain", "application", "infrastructure", "presentation"] {
                let layer_dir = slot_dir.join(layer);
                let manifest_path = layer_dir.join("Cargo.toml");
                if !manifest_path.is_file() {
                    continue;
                }
                let rel_member = format!("crates/shared/{slot_name}/{layer}");
                let repo_rel = join_workspace_rel_path(&norm_ws, &rel_member);
                let (pkg_name, crate_ext) = inspect_crate_manifest(&manifest_path, &ws_aliases);
                let mut owns_external: BTreeSet<String> = crate_ext.into_iter().collect();
                if let Some(reg) = recorded_external.get(&rel_member) {
                    owns_external.extend(reg.iter().cloned());
                }
                view.owners.push(LocalOwner {
                    target: target_id.into(),
                    workspace_root: norm_ws.clone(),
                    slot: slot_name.into(),
                    layer: layer.into(),
                    crate_path: repo_rel,
                    package_name: pkg_name.unwrap_or_else(|| format!("shared-{slot_name}-{layer}")),
                    owns_external: owns_external.into_iter().collect(),
                    source: "crate".into(),
                    is_kernel_port: false,
                });
            }
        }
    }

    fn load_workspace_manifest_cached<'a>(
        &self,
        ws_norm_dir: &str,
        cache: &'a mut BTreeMap<String, ExternalWorkspaceCacheEntry>,
    ) -> Result<&'a ExternalWorkspaceCacheEntry> {
        if !cache.contains_key(ws_norm_dir) {
            let cargo_rel = if ws_norm_dir.is_empty() {
                "Cargo.toml".to_string()
            } else {
                format!("{ws_norm_dir}/Cargo.toml")
            };
            let entry = match self.read_file(&cargo_rel)? {
                None => ExternalWorkspaceCacheEntry::Missing,
                Some(raw) => match raw.parse::<toml::Table>() {
                    Err(err) => ExternalWorkspaceCacheEntry::Invalid(format!("{cargo_rel}: {err}")),
                    Ok(table) => match table.get("workspace") {
                        None => ExternalWorkspaceCacheEntry::NotWorkspace,
                        Some(ws_val) => match ws_val.as_table() {
                            None => ExternalWorkspaceCacheEntry::Invalid(format!(
                                "{cargo_rel}: [workspace] is not a TOML table"
                            )),
                            Some(ws) => {
                                let mut excludes = Vec::new();
                                if let Some(arr) = ws.get("exclude").and_then(toml::Value::as_array)
                                {
                                    for item in arr {
                                        if let Some(s) = item.as_str()
                                            && let Ok(norm) = normalize_workspace_exclude(s)
                                        {
                                            excludes.push(norm);
                                        }
                                    }
                                }
                                let mut deps = BTreeMap::new();
                                if let Some(ws_deps) =
                                    ws.get("dependencies").and_then(toml::Value::as_table)
                                {
                                    for (k, v) in ws_deps {
                                        deps.insert(k.clone(), parse_workspace_dep_observed(v));
                                    }
                                }
                                ExternalWorkspaceCacheEntry::Workspace { excludes, deps }
                            }
                        },
                    },
                },
            };
            cache.insert(ws_norm_dir.to_string(), entry);
        }
        Ok(cache.get(ws_norm_dir).expect("inserted above"))
    }

    fn resolve_enclosing_external_workspace(
        &self,
        src_dir: &str,
        pkg_workspace: Option<&str>,
        has_self_workspace: bool,
        cache: &mut BTreeMap<String, ExternalWorkspaceCacheEntry>,
    ) -> Result<std::result::Result<String, String>> {
        if has_self_workspace {
            match self.load_workspace_manifest_cached(src_dir, cache)? {
                ExternalWorkspaceCacheEntry::Workspace { .. } => {
                    return Ok(Ok(src_dir.to_string()));
                }
                ExternalWorkspaceCacheEntry::Invalid(err) => return Ok(Err(err.clone())),
                _ => {
                    return Ok(Err(format!(
                        "'{src_dir}/Cargo.toml' has invalid [workspace]"
                    )));
                }
            }
        }
        if let Some(raw_ws) = pkg_workspace {
            let Some(target) = normalize_rel_join(src_dir, raw_ws) else {
                return Ok(Err(format!(
                    "[package].workspace '{raw_ws}' escapes repository root"
                )));
            };
            return match self.load_workspace_manifest_cached(&target, cache)? {
                ExternalWorkspaceCacheEntry::Workspace { .. } => Ok(Ok(target)),
                ExternalWorkspaceCacheEntry::Missing => Ok(Err(format!(
                    "[package].workspace '{raw_ws}' points to missing manifest"
                ))),
                ExternalWorkspaceCacheEntry::NotWorkspace => Ok(Err(format!(
                    "[package].workspace '{raw_ws}' does not define [workspace]"
                ))),
                ExternalWorkspaceCacheEntry::Invalid(err) => Ok(Err(err.clone())),
            };
        }

        // Walk up ancestor directories inside the repository root to locate the nearest
        // enclosing workspace root (exact Cargo workspace discovery semantics).
        let mut cursor = src_dir;
        loop {
            let parent = match cursor.rsplit_once('/') {
                Some((p, _)) => p,
                None if !cursor.is_empty() => "",
                None => break,
            };
            match self.load_workspace_manifest_cached(parent, cache)? {
                ExternalWorkspaceCacheEntry::Missing
                | ExternalWorkspaceCacheEntry::NotWorkspace => {}
                ExternalWorkspaceCacheEntry::Invalid(err) => return Ok(Err(err.clone())),
                ExternalWorkspaceCacheEntry::Workspace { excludes, .. } => {
                    let parent_ws_root = if parent.is_empty() { "." } else { parent };
                    if let Some(rel_in_parent) = relative_to_workspace(parent_ws_root, src_dir)
                        && rel_in_parent != "."
                        && is_excluded_path(&rel_in_parent, excludes)
                    {
                        return Ok(Err(format!(
                            "crate '{src_dir}' is excluded by enclosing workspace '{parent_ws_root}' and cannot inherit via workspace = true"
                        )));
                    }
                    return Ok(Ok(parent.to_string()));
                }
            }
            if parent.is_empty() {
                break;
            }
            cursor = parent;
        }
        Ok(Err(format!(
            "no enclosing workspace found for '{src_dir}' to satisfy workspace = true"
        )))
    }

    #[allow(clippy::too_many_arguments)]
    fn visit_local_path_dep_target(
        &self,
        workspace_root: &str,
        norm_ws_root: &str,
        norm_dir: &str,
        next_depth: usize,
        parent_is_ws_member: bool,
        excludes: &[String],
        discovered_members: &mut BTreeSet<String>,
        visited_repo_dirs: &mut BTreeMap<String, PathVisitState>,
        ext_ws_cache: &mut BTreeMap<String, ExternalWorkspaceCacheEntry>,
        worklist: &mut VecDeque<(PathWorkItem, usize)>,
        snap: &mut WorkspaceWiringSnapshot,
    ) -> Result<()> {
        let ws_cargo_rel = join_workspace_rel_path(workspace_root, "Cargo.toml");
        let crate_cargo_rel = if norm_dir.is_empty() {
            "Cargo.toml".to_string()
        } else {
            format!("{norm_dir}/Cargo.toml")
        };

        match visited_repo_dirs.get(norm_dir).copied() {
            Some(PathVisitState::Member | PathVisitState::Failed) => return Ok(()),
            Some(PathVisitState::NonMember { .. }) if !parent_is_ws_member => return Ok(()),
            Some(PathVisitState::NonMember {
                is_nested_workspace,
                opts_into_this_workspace,
                has_wrong_workspace_for_member,
            }) => {
                // Previously reached only via a non-member, now reached from an actual workspace
                // member: promote into workspace membership (or fail closed on unexcluded nested
                // `[workspace]` / wrong `[package].workspace`) and re-enqueue under member rules.
                let promote_key = if let Some(rel_in_ws) =
                    relative_to_workspace(workspace_root, norm_dir)
                {
                    if rel_in_ws == "." || is_excluded_path(&rel_in_ws, excludes) {
                        return Ok(());
                    }
                    if is_nested_workspace {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        snap.malformed_manifests.push(format!(
                            "{crate_cargo_rel}: unexcluded nested [workspace] inside '{workspace_root}' (Cargo rejects multiple workspace roots unless excluded in [workspace].exclude)"
                        ));
                        return Ok(());
                    }
                    if has_wrong_workspace_for_member {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        snap.malformed_manifests.push(format!(
                            "{crate_cargo_rel}: [package].workspace points to a different workspace than '{workspace_root}'"
                        ));
                        return Ok(());
                    }
                    rel_in_ws
                } else if opts_into_this_workspace && !is_nested_workspace {
                    relative_path_between(workspace_root, norm_dir)
                } else {
                    return Ok(());
                };

                if discovered_members.len() >= MAX_IMPLICIT_MEMBERS {
                    snap.malformed_manifests.push(format!(
                        "{ws_cargo_rel}: implicit workspace member discovery exceeded cap ({MAX_IMPLICIT_MEMBERS}) at '{promote_key}'"
                    ));
                    return Ok(());
                }
                visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Member);
                if let Some(LocalCrateObserved { package, edges, .. }) =
                    snap.path_dep_crates.remove(norm_dir)
                {
                    if has_observed_package_fields(&package) {
                        snap.crate_packages.insert(promote_key.clone(), package);
                    }
                    snap.crate_dep_edges.insert(promote_key.clone(), edges);
                    discovered_members.insert(promote_key.clone());
                    worklist.push_back((PathWorkItem::WorkspaceMember(promote_key), next_depth));
                }
                return Ok(());
            }
            None => {}
        }

        let table = match self.read_file(&crate_cargo_rel)? {
            Some(raw) => match raw.parse::<toml::Table>() {
                Ok(table) => table,
                Err(err) => {
                    visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                    snap.malformed_manifests
                        .push(format!("{crate_cargo_rel}: {err}"));
                    return Ok(());
                }
            },
            None => {
                visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                snap.malformed_manifests.push(format!(
                    "{crate_cargo_rel}: local path-dependency Cargo.toml not found"
                ));
                return Ok(());
            }
        };

        let is_nested_workspace = table.contains_key("workspace");
        let (package, edges, pkg_ws_invalid) = parse_crate_package_and_edges_checked(&table);

        if pkg_ws_invalid {
            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
            snap.malformed_manifests.push(format!(
                "{crate_cargo_rel}: [package].workspace must be a TOML string"
            ));
            return Ok(());
        }
        if is_nested_workspace && package.workspace.is_some() {
            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
            snap.malformed_manifests.push(format!(
                "{crate_cargo_rel}: cannot configure both [workspace] and [package].workspace"
            ));
            return Ok(());
        }

        let mut opts_into_this_workspace = false;
        let mut has_wrong_workspace_for_member = false;
        if let Some(raw_ws) = package.workspace.as_deref() {
            match normalize_rel_join(norm_dir, raw_ws) {
                None => {
                    visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                    snap.malformed_manifests.push(format!(
                        "{crate_cargo_rel}: [package].workspace '{raw_ws}' escapes repository root"
                    ));
                    return Ok(());
                }
                Some(target_ws) if target_ws == norm_ws_root => {
                    opts_into_this_workspace = true;
                }
                Some(target_ws) => {
                    match self.load_workspace_manifest_cached(&target_ws, ext_ws_cache)? {
                        ExternalWorkspaceCacheEntry::Workspace { .. } => {
                            has_wrong_workspace_for_member = true;
                        }
                        ExternalWorkspaceCacheEntry::Missing => {
                            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                            snap.malformed_manifests.push(format!(
                                "{crate_cargo_rel}: [package].workspace '{raw_ws}' points to missing workspace manifest"
                            ));
                            return Ok(());
                        }
                        ExternalWorkspaceCacheEntry::NotWorkspace => {
                            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                            snap.malformed_manifests.push(format!(
                                "{crate_cargo_rel}: [package].workspace '{raw_ws}' points to manifest without [workspace]"
                            ));
                            return Ok(());
                        }
                        ExternalWorkspaceCacheEntry::Invalid(err) => {
                            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                            snap.malformed_manifests.push(format!(
                                "{crate_cargo_rel}: [package].workspace '{raw_ws}' is invalid: {err}"
                            ));
                            return Ok(());
                        }
                    }
                }
            }
        }

        if parent_is_ws_member {
            if let Some(rel_in_ws) = relative_to_workspace(workspace_root, norm_dir) {
                if rel_in_ws == "." {
                    visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Member);
                    return Ok(());
                }
                if !is_excluded_path(&rel_in_ws, excludes) {
                    if is_nested_workspace {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        snap.malformed_manifests.push(format!(
                            "{crate_cargo_rel}: unexcluded nested [workspace] inside '{workspace_root}' (Cargo rejects multiple workspace roots unless excluded in [workspace].exclude)"
                        ));
                        return Ok(());
                    }
                    if has_wrong_workspace_for_member {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        snap.malformed_manifests.push(format!(
                            "{crate_cargo_rel}: [package].workspace '{:?}' does not match enclosing workspace '{workspace_root}'",
                            package.workspace
                        ));
                        return Ok(());
                    }
                    if discovered_members.len() >= MAX_IMPLICIT_MEMBERS {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        snap.malformed_manifests.push(format!(
                            "{ws_cargo_rel}: implicit workspace member discovery exceeded cap ({MAX_IMPLICIT_MEMBERS}) at '{rel_in_ws}'"
                        ));
                        return Ok(());
                    }
                    visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Member);
                    if has_observed_package_fields(&package) {
                        snap.crate_packages.insert(rel_in_ws.clone(), package);
                    }
                    snap.crate_dep_edges.insert(rel_in_ws.clone(), edges);
                    discovered_members.insert(rel_in_ws.clone());
                    worklist.push_back((PathWorkItem::WorkspaceMember(rel_in_ws), next_depth));
                    return Ok(());
                }
            } else if opts_into_this_workspace && !is_nested_workspace {
                // Explicit `[package].workspace` opt-in from an outside crate reached via a real
                // workspace member: Cargo includes it as a workspace member!
                let member_key = relative_path_between(workspace_root, norm_dir);
                if discovered_members.len() >= MAX_IMPLICIT_MEMBERS {
                    visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                    snap.malformed_manifests.push(format!(
                        "{ws_cargo_rel}: implicit workspace member discovery exceeded cap ({MAX_IMPLICIT_MEMBERS}) at '{member_key}'"
                    ));
                    return Ok(());
                }
                visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Member);
                if has_observed_package_fields(&package) {
                    snap.crate_packages.insert(member_key.clone(), package);
                }
                snap.crate_dep_edges.insert(member_key.clone(), edges);
                discovered_members.insert(member_key.clone());
                worklist.push_back((PathWorkItem::WorkspaceMember(member_key), next_depth));
                return Ok(());
            }
        }

        // External, excluded, nested-workspace, or transitively non-member crate: retain in
        // `path_dep_crates` for cycle & external workspace inheritance checks without promoting
        // to workspace membership yet (eligible crates may still be promoted if later reached
        // from a Member).
        if snap.path_dep_crates.len() >= MAX_IMPLICIT_MEMBERS {
            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
            snap.malformed_manifests.push(format!(
                "{ws_cargo_rel}: local path-dependency crate discovery exceeded cap ({MAX_IMPLICIT_MEMBERS}) at '{norm_dir}'"
            ));
            return Ok(());
        }
        visited_repo_dirs.insert(
            norm_dir.to_string(),
            PathVisitState::NonMember {
                is_nested_workspace,
                opts_into_this_workspace,
                has_wrong_workspace_for_member,
            },
        );
        snap.path_dep_crates.insert(
            norm_dir.to_string(),
            LocalCrateObserved {
                package,
                edges,
                inherited_path_targets: BTreeMap::new(),
            },
        );
        worklist.push_back((
            PathWorkItem::ExternalPathCrate(norm_dir.to_string()),
            next_depth,
        ));

        Ok(())
    }
}

impl WorkspaceStore for FsWorkspaceStore {
    fn read_file(&self, rel_path: &str) -> Result<Option<String>> {
        let dir = Dir::open(&self.repo_root)?;
        read_dir_string_optional(&dir, rel_path)
    }

    fn read_lock(&self) -> Result<BlocksLock> {
        let Some(raw) = self.read_file(LOCK_REL_PATH)? else {
            return Ok(BlocksLock::new());
        };
        let parsed: RawBlocksLock = toml::from_str(&raw)
            .map_err(|e| HachiError::InvalidManifest(format!("{LOCK_REL_PATH}: {e}")))?;
        parsed.into_domain()
    }

    fn render_lock(&self, lock: &BlocksLock) -> Result<String> {
        let raw = RawBlocksLock::from_domain(lock);
        let rendered = toml::to_string_pretty(&raw)
            .map_err(|e| HachiError::InvalidManifest(format!("lock serialization failed: {e}")))?;
        Ok(format!(
            "# Auto-generated by Hachi building-block catalog. Commit to version control.\n{rendered}"
        ))
    }

    fn scan_local_owners(&self, target: Option<&str>) -> Result<WorkspaceLocalView> {
        let mut view = WorkspaceLocalView::default();
        self.push_canonical_kernel_owner(&mut view)?;
        for (target_id, ws_root) in Self::known_rust_workspaces(target) {
            self.scan_workspace_root(target_id, ws_root, &mut view);
        }
        Ok(view)
    }

    fn scan_local_owners_in_workspace(
        &self,
        target: &str,
        workspace_root: &str,
    ) -> Result<WorkspaceLocalView> {
        let mut view = WorkspaceLocalView::default();
        self.push_canonical_kernel_owner(&mut view)?;
        self.scan_workspace_root(target, workspace_root, &mut view);
        Ok(view)
    }

    fn patch_cargo_workspace_non_destructive(
        &self,
        cargo_toml: &str,
        members: &[String],
        workspace_deps: &[WorkspaceDepSpec],
    ) -> Result<String> {
        let mut doc = cargo_toml
            .parse::<toml_edit::DocumentMut>()
            .map_err(|e| HachiError::InvalidManifest(format!("Cargo.toml parse error: {e}")))?;

        if !doc.contains_key("workspace") {
            doc["workspace"] = toml_edit::Item::Table(toml_edit::Table::new());
        }
        let ws_is_inline = doc["workspace"].is_inline_table();
        let ws_table = doc["workspace"]
            .as_table_like_mut()
            .ok_or_else(|| HachiError::InvalidManifest("[workspace] is not a TOML table".into()))?;
        if !ws_table.contains_key("members") {
            ws_table.insert("members", toml_edit::value(toml_edit::Array::new()));
        }
        let members_arr = ws_table
            .get_mut("members")
            .and_then(|item| item.as_array_mut())
            .ok_or_else(|| {
                HachiError::InvalidManifest("[workspace].members is not a TOML array".into())
            })?;
        for member in members {
            let exists = members_arr
                .iter()
                .any(|v| v.as_str() == Some(member.as_str()));
            if !exists {
                members_arr.push(member.as_str());
            }
        }

        if !ws_table.contains_key("dependencies") {
            if ws_is_inline {
                ws_table.insert(
                    "dependencies",
                    toml_edit::value(toml_edit::InlineTable::new()),
                );
            } else {
                ws_table.insert(
                    "dependencies",
                    toml_edit::Item::Table(toml_edit::Table::new()),
                );
            }
        }
        let deps_item = ws_table.get_mut("dependencies").ok_or_else(|| {
            HachiError::InvalidManifest("[workspace.dependencies] is missing".into())
        })?;
        let deps_is_inline = deps_item.is_inline_table();
        let deps_table = deps_item.as_table_like_mut().ok_or_else(|| {
            HachiError::InvalidManifest("[workspace.dependencies] is not a TOML table".into())
        })?;

        for spec in workspace_deps {
            match spec {
                WorkspaceDepSpec::LocalPath { name, rel_path } => {
                    if let Some(existing) = deps_table.get(name.as_str()) {
                        let already_exact = existing.as_table_like().is_some_and(|tbl| {
                            tbl.len() == 1
                                && tbl.get("path").and_then(|v| v.as_str())
                                    == Some(rel_path.as_str())
                        });
                        if already_exact {
                            continue;
                        }
                        return Err(HachiError::InvalidManifest(format!(
                            "[workspace.dependencies].{name} already exists with non-canonical definition; refusing to overwrite or rebind local crate path '{rel_path}'"
                        )));
                    }
                    let mut inline = toml_edit::InlineTable::new();
                    inline.insert("path", toml_edit::Value::from(rel_path.as_str()));
                    deps_table.insert(name.as_str(), toml_edit::value(inline));
                }
                WorkspaceDepSpec::ExternalPinned {
                    name,
                    version,
                    git,
                    rev,
                    default_features,
                } => {
                    // Non-destructive upsert: if an existing table or inline table ALREADY
                    // matches the desired spec, leave it completely untouched (preserving
                    // standard `[workspace.dependencies.<pkg>]` table style, comments, and
                    // nested tables such as `.audit`). Even when updating fields, mutate an
                    // existing `Item::Table` or `InlineTable` in place instead of replacing
                    // a standard table with an inline table.
                    if let Some(existing) = deps_table.get(name.as_str())
                        && let Some(tbl) = existing.as_table_like()
                        && table_like_matches_external_pinned(
                            tbl,
                            version.as_deref(),
                            git.as_deref(),
                            rev.as_deref(),
                            *default_features,
                        )
                    {
                        continue;
                    }
                    if let Some(existing) = deps_table.get_mut(name.as_str())
                        && let Some(tbl) = existing.as_table_like_mut()
                    {
                        update_table_like_external_pinned(
                            tbl,
                            version.as_deref(),
                            git.as_deref(),
                            rev.as_deref(),
                            *default_features,
                        );
                        continue;
                    }
                    let mut inline = toml_edit::InlineTable::new();
                    update_table_like_external_pinned(
                        &mut inline,
                        version.as_deref(),
                        git.as_deref(),
                        rev.as_deref(),
                        *default_features,
                    );
                    deps_table.insert(name.as_str(), toml_edit::value(inline));
                }
            }
        }
        if deps_is_inline && let Some(inline_deps) = deps_item.as_inline_table_mut() {
            inline_deps.fmt();
        }
        if ws_is_inline && let Some(inline_ws) = doc["workspace"].as_inline_table_mut() {
            inline_ws.fmt();
        }

        Ok(doc.to_string())
    }

    fn render_canonical_crate_cargo_toml(
        &self,
        package_name: &str,
        lib_name: &str,
        ws_package: &WorkspacePackageFields,
        fallback_msrv: &str,
        edges: &[CrateDepEdgeSpec],
    ) -> Result<String> {
        let mut base = format!("[package]\nname = \"{package_name}\"\n");
        if ws_package.has_version {
            base.push_str("version.workspace = true\n");
        } else {
            base.push_str("version = \"0.1.0\"\n");
        }
        if ws_package.has_edition {
            base.push_str("edition.workspace = true\n");
        } else {
            base.push_str("edition = \"2024\"\n");
        }
        if ws_package.has_rust_version {
            base.push_str("rust-version.workspace = true\n");
        } else if !fallback_msrv.is_empty() {
            base.push_str(&format!("rust-version = \"{fallback_msrv}\"\n"));
        }
        if ws_package.has_license {
            base.push_str("license.workspace = true\n");
        }
        base.push_str(&format!(
            "publish = false\n\n[lib]\nname = \"{lib_name}\"\n"
        ));
        let mut doc = base.parse::<toml_edit::DocumentMut>().map_err(|e| {
            HachiError::InvalidManifest(format!("crate Cargo.toml parse error: {e}"))
        })?;

        let mut normal_edges = Vec::new();
        let mut target_edges: BTreeMap<String, Vec<&CrateDepEdgeSpec>> = BTreeMap::new();
        for edge in edges {
            if let Some(cfg) = &edge.target_cfg {
                target_edges.entry(cfg.clone()).or_default().push(edge);
            } else {
                normal_edges.push(edge);
            }
        }

        if !normal_edges.is_empty() {
            if !doc.contains_key("dependencies") {
                doc["dependencies"] = toml_edit::Item::Table(toml_edit::Table::new());
            }
            let deps = doc["dependencies"].as_table_mut().ok_or_else(|| {
                HachiError::InvalidManifest("[dependencies] is not a TOML table".into())
            })?;
            for edge in normal_edges {
                upsert_crate_dep_edge(deps, edge);
            }
        }

        for (cfg, cfg_edges) in target_edges {
            if !doc.contains_key("target") {
                doc["target"] = toml_edit::Item::Table(toml_edit::Table::new());
            }
            let target_tbl = doc["target"].as_table_mut().ok_or_else(|| {
                HachiError::InvalidManifest("[target] is not a TOML table".into())
            })?;
            if !target_tbl.contains_key(cfg.as_str()) {
                target_tbl[cfg.as_str()] = toml_edit::Item::Table(toml_edit::Table::new());
            }
            let cfg_tbl = target_tbl[cfg.as_str()].as_table_mut().ok_or_else(|| {
                HachiError::InvalidManifest(format!("[target.'{cfg}'] is not a TOML table"))
            })?;
            if !cfg_tbl.contains_key("dependencies") {
                cfg_tbl["dependencies"] = toml_edit::Item::Table(toml_edit::Table::new());
            }
            let deps = cfg_tbl["dependencies"].as_table_mut().ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "[target.'{cfg}'.dependencies] is not a TOML table"
                ))
            })?;
            for edge in cfg_edges {
                upsert_crate_dep_edge(deps, edge);
            }
        }

        Ok(doc.to_string())
    }

    fn patch_dependency_owners_non_destructive(
        &self,
        owners_toml: Option<&str>,
        entries: &[OwnerEntrySpec],
    ) -> Result<String> {
        let base = owners_toml
            .unwrap_or("# Workspace single-owner dependency registry (Hachi S-65)\n[owners]\n");
        let mut doc = base.parse::<toml_edit::DocumentMut>().map_err(|e| {
            HachiError::InvalidManifest(format!("dependency-owners.toml parse error: {e}"))
        })?;
        if !doc.contains_key("owners") {
            doc["owners"] = toml_edit::Item::Table(toml_edit::Table::new());
        }
        let owners_table = doc["owners"].as_table_mut().ok_or_else(|| {
            HachiError::InvalidManifest("[owners] in dependency-owners.toml is not a table".into())
        })?;

        for entry in entries {
            // Merge non-destructively: preserve ANY existing user keys/comments inside `[owners.<key>]`!
            if !owners_table.contains_key(entry.owner_key.as_str()) {
                owners_table[entry.owner_key.as_str()] =
                    toml_edit::Item::Table(toml_edit::Table::new());
            }
            let tbl = owners_table[entry.owner_key.as_str()]
                .as_table_mut()
                .ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "[owners.{}] is not a TOML table",
                        entry.owner_key
                    ))
                })?;

            // Fail closed rather than silently overwriting malformed non-string/non-array fields.
            for field in ["crate_path", "package", "block_id", "mode", "notice_sha256"] {
                if let Some(existing) = tbl.get(field)
                    && existing.as_str().is_none()
                {
                    return Err(HachiError::InvalidManifest(format!(
                        "[owners.{}].{field} in dependency-owners.toml must be a TOML string",
                        entry.owner_key
                    )));
                }
            }
            if let Some(existing_ext) = tbl.get("owns_external") {
                let Some(arr) = existing_ext.as_array() else {
                    return Err(HachiError::InvalidManifest(format!(
                        "[owners.{}].owns_external in dependency-owners.toml must be a TOML array of strings",
                        entry.owner_key
                    )));
                };
                if arr.iter().any(|x| x.as_str().is_none()) {
                    return Err(HachiError::InvalidManifest(format!(
                        "[owners.{}].owns_external in dependency-owners.toml contains a non-string entry",
                        entry.owner_key
                    )));
                }
            }

            if tbl.get("crate_path").and_then(|v| v.as_str()) != Some(entry.crate_path.as_str()) {
                tbl["crate_path"] = toml_edit::value(entry.crate_path.as_str());
            }
            if tbl.get("package").and_then(|v| v.as_str()) != Some(entry.package_name.as_str()) {
                tbl["package"] = toml_edit::value(entry.package_name.as_str());
            }
            if tbl.get("block_id").and_then(|v| v.as_str()) != Some(entry.block_id.as_str()) {
                tbl["block_id"] = toml_edit::value(entry.block_id.as_str());
            }
            if tbl.get("mode").and_then(|v| v.as_str()) != Some(entry.mode.as_str()) {
                tbl["mode"] = toml_edit::value(entry.mode.as_str());
            }
            if let Some(notice) = &entry.notice_sha256
                && tbl.get("notice_sha256").and_then(|v| v.as_str()) != Some(notice.as_str())
            {
                tbl["notice_sha256"] = toml_edit::value(notice.as_str());
            }

            // Union owns_external without dropping any previously listed external crate owned here.
            let mut merged_ext: BTreeSet<String> = tbl
                .get("owns_external")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            merged_ext.extend(entry.owns_external.iter().cloned());
            let mut ext_arr = toml_edit::Array::new();
            for item in merged_ext {
                ext_arr.push(item.as_str());
            }
            tbl["owns_external"] = toml_edit::value(ext_arr);
        }

        Ok(doc.to_string())
    }

    fn inspect_workspace_wiring(&self, workspace_root: &str) -> Result<WorkspaceWiringSnapshot> {
        let norm_ws = normalize_workspace_root(workspace_root);
        let workspace_root = norm_ws.as_str();
        let mut snap = WorkspaceWiringSnapshot::default();
        let mut raw_members: Vec<String> = Vec::new();
        let mut raw_excludes: Vec<String> = Vec::new();
        let mut has_root_package = false;

        let ws_cargo_rel = join_workspace_rel_path(workspace_root, "Cargo.toml");
        if let Some(raw) = self.read_file(&ws_cargo_rel)? {
            match raw.parse::<toml::Table>() {
                Ok(table) => {
                    if let Some(ws) = table.get("workspace").and_then(toml::Value::as_table) {
                        if let Some(members_val) = ws.get("members") {
                            match members_val.as_array() {
                                Some(members) => {
                                    for v in members {
                                        if let Some(s) = v.as_str() {
                                            raw_members.push(s.to_string());
                                        } else {
                                            snap.malformed_manifests.push(format!(
                                                "{ws_cargo_rel}: [workspace].members contains non-string entry"
                                            ));
                                        }
                                    }
                                }
                                None => {
                                    snap.malformed_manifests.push(format!(
                                        "{ws_cargo_rel}: [workspace].members is not a TOML array"
                                    ));
                                }
                            }
                        }
                        if let Some(exclude_val) = ws.get("exclude") {
                            match exclude_val.as_array() {
                                Some(excludes) => {
                                    for v in excludes {
                                        if let Some(s) = v.as_str() {
                                            raw_excludes.push(s.to_string());
                                        } else {
                                            snap.malformed_manifests.push(format!(
                                                "{ws_cargo_rel}: [workspace].exclude contains non-string entry"
                                            ));
                                        }
                                    }
                                }
                                None => {
                                    snap.malformed_manifests.push(format!(
                                        "{ws_cargo_rel}: [workspace].exclude is not a TOML array"
                                    ));
                                }
                            }
                        }
                        if let Some(pkg) = ws.get("package").and_then(toml::Value::as_table) {
                            let (has_edition, edition, invalid_edition) = match pkg.get("edition") {
                                None => (false, None, false),
                                Some(toml::Value::String(s)) => (true, Some(s.clone()), false),
                                Some(_) => (true, None, true),
                            };
                            snap.workspace_package = WorkspacePackageFields {
                                has_version: pkg.contains_key("version"),
                                has_edition,
                                edition,
                                invalid_edition,
                                has_rust_version: pkg.contains_key("rust-version"),
                                rust_version: pkg
                                    .get("rust-version")
                                    .and_then(toml::Value::as_str)
                                    .map(str::to_string),
                                has_license: pkg.contains_key("license"),
                            };
                        }
                        if let Some(deps) = ws.get("dependencies").and_then(toml::Value::as_table) {
                            for (k, v) in deps {
                                snap.workspace_dep_keys
                                    .insert(k.clone(), parse_workspace_dep_observed(v));
                            }
                        }
                    }
                    if table.contains_key("package") {
                        has_root_package = true;
                        let (pkg, edges, pkg_ws_invalid) =
                            parse_crate_package_and_edges_checked(&table);
                        if pkg_ws_invalid {
                            snap.malformed_manifests.push(format!(
                                "{ws_cargo_rel}: [package].workspace must be a TOML string"
                            ));
                        }
                        if table.contains_key("workspace")
                            && (pkg.workspace.is_some() || pkg_ws_invalid)
                        {
                            snap.malformed_manifests.push(format!(
                                "{ws_cargo_rel}: cannot configure both [workspace] and [package].workspace"
                            ));
                        }
                        if has_observed_package_fields(&pkg) {
                            snap.crate_packages.insert(".".to_string(), pkg);
                        }
                        snap.crate_dep_edges.insert(".".to_string(), edges);
                    }
                }
                Err(err) => {
                    snap.malformed_manifests
                        .push(format!("{ws_cargo_rel}: {err}"));
                }
            }
        }

        // Parse & validate `[workspace].exclude` entries as literal normalized relative directory
        // paths (matching Cargo: never expanded as globs).
        let mut exclude_paths: Vec<String> = Vec::new();
        for pat in &raw_excludes {
            match normalize_workspace_exclude(pat) {
                Ok(norm) => {
                    snap.workspace_excludes.push(norm.clone());
                    exclude_paths.push(norm);
                }
                Err(err) => snap.malformed_manifests.push(format!(
                    "{ws_cargo_rel}: invalid [workspace].exclude entry '{pat}': {err}"
                )),
            }
        }

        // Expand literal AND glob `[workspace].members` deterministically while respecting
        // `[workspace].exclude` on glob matches (fail closed on malformed globs, missing members,
        // OR matched directories lacking a `Cargo.toml`).
        let mut discovered_members: BTreeSet<String> = BTreeSet::new();
        let mut member_globs: Vec<CargoGlob> = Vec::new();
        for entry in &raw_members {
            if contains_glob_meta(entry) {
                match CargoGlob::parse(entry) {
                    Ok(parsed) => {
                        snap.workspace_member_globs.push(entry.clone());
                        member_globs.push(parsed);
                    }
                    Err(err) => snap.malformed_manifests.push(format!(
                        "{ws_cargo_rel}: invalid [workspace].members glob '{entry}': {err}"
                    )),
                }
            } else {
                match normalize_workspace_member_literal(entry) {
                    Ok(norm) => {
                        if norm != "." {
                            discovered_members.insert(norm);
                        }
                    }
                    Err(err) => snap.malformed_manifests.push(format!(
                        "{ws_cargo_rel}: invalid [workspace].members entry '{entry}': {err}"
                    )),
                }
            }
        }

        if !member_globs.is_empty() {
            let ws_dir = if workspace_root == "." {
                self.repo_root.clone()
            } else {
                self.repo_root.join(workspace_root)
            };
            match expand_workspace_member_globs(&ws_dir, &member_globs, &exclude_paths) {
                Ok(expansion) => {
                    for (raw_pat, hits) in snap
                        .workspace_member_globs
                        .iter()
                        .zip(expansion.raw_hits.iter().copied())
                    {
                        snap.workspace_member_glob_raw_hits
                            .insert(raw_pat.clone(), hits);
                    }
                    discovered_members.extend(expansion.matched);
                    for missing_dir in expansion.missing_manifest_dirs {
                        snap.malformed_manifests.push(format!(
                            "{ws_cargo_rel}: [workspace].members glob matched directory '{missing_dir}' which has no Cargo.toml"
                        ));
                    }
                }
                Err(err) => snap.malformed_manifests.push(format!(
                    "{ws_cargo_rel}: failed to expand [workspace].members globs: {err}"
                )),
            }
        }

        // Parse every explicit and glob-expanded workspace member manifest and seed iterative
        // implicit local path-dependency workspace member discovery strictly from REAL members
        // (never promoting unused `[workspace.dependencies]` path entries). Track non-member vs
        // member visit states separately so crates reached first from external crates and later
        // from real members are promoted order-independently.
        let norm_ws_root = normalize_rel_join("", workspace_root).unwrap_or_default();
        let mut visited_repo_dirs: BTreeMap<String, PathVisitState> = BTreeMap::new();
        let mut ext_ws_cache: BTreeMap<String, ExternalWorkspaceCacheEntry> = BTreeMap::new();
        let mut worklist: VecDeque<(PathWorkItem, usize)> = VecDeque::new();
        visited_repo_dirs.insert(norm_ws_root.clone(), PathVisitState::Member);
        if has_root_package {
            worklist.push_back((PathWorkItem::WorkspaceMember(".".to_string()), 0));
        }

        let initial_members: Vec<String> = discovered_members.iter().cloned().collect();
        for member in initial_members {
            let member_norm_dir = normalize_rel_join(workspace_root, &member);
            if let Some(norm_dir) = &member_norm_dir {
                visited_repo_dirs.insert(norm_dir.clone(), PathVisitState::Member);
            }
            let crate_cargo_rel =
                join_workspace_rel_path(workspace_root, &format!("{member}/Cargo.toml"));
            match self.read_file(&crate_cargo_rel)? {
                Some(raw) => match raw.parse::<toml::Table>() {
                    Ok(table) => {
                        let (pkg, edges, pkg_ws_invalid) =
                            parse_crate_package_and_edges_checked(&table);
                        if table.contains_key("workspace") {
                            snap.malformed_manifests.push(format!(
                                "{crate_cargo_rel}: unexcluded nested [workspace] inside '{workspace_root}' (Cargo rejects multiple workspace roots in the same workspace)"
                            ));
                        }
                        if pkg_ws_invalid {
                            snap.malformed_manifests.push(format!(
                                "{crate_cargo_rel}: [package].workspace must be a TOML string"
                            ));
                        }
                        if let Some(raw_ws) = pkg.workspace.as_deref() {
                            let resolved_ws = member_norm_dir
                                .as_deref()
                                .and_then(|dir| normalize_rel_join(dir, raw_ws));
                            if resolved_ws.as_deref() != Some(norm_ws_root.as_str()) {
                                snap.malformed_manifests.push(format!(
                                    "{crate_cargo_rel}: [package].workspace '{raw_ws}' does not match workspace root '{workspace_root}'"
                                ));
                            }
                        }
                        if has_observed_package_fields(&pkg) {
                            snap.crate_packages.insert(member.clone(), pkg);
                        }
                        snap.crate_dep_edges.insert(member.clone(), edges);
                        worklist.push_back((PathWorkItem::WorkspaceMember(member), 0));
                    }
                    Err(err) => {
                        snap.malformed_manifests
                            .push(format!("{crate_cargo_rel}: {err}"));
                    }
                },
                None => {
                    snap.malformed_manifests.push(format!(
                        "{crate_cargo_rel}: workspace member Cargo.toml not found"
                    ));
                }
            }
        }

        // Transitively follow local `path = "..."` dependencies (direct OR inherited via
        // `workspace = true` from `[workspace.dependencies]`) across `[dependencies]`,
        // `[dev-dependencies]`, `[build-dependencies]`, and `[target.<cfg>.*]` of all real
        // workspace members using a bounded iterative queue. For external non-member crates,
        // skip `[dev-dependencies]` / `[target.*.dev-dependencies]` (matching Cargo), while
        // resolving both direct `path = "..."` and inherited `workspace = true` path dependencies
        // from each external crate's own enclosing workspace.
        while let Some((item, depth)) = worklist.pop_front() {
            if depth >= MAX_PATH_DEP_DEPTH {
                let label = match &item {
                    PathWorkItem::WorkspaceMember(m) => m.as_str(),
                    PathWorkItem::ExternalPathCrate(d) => d.as_str(),
                };
                snap.malformed_manifests.push(format!(
                    "{ws_cargo_rel}: local path-dependency member discovery exceeded depth limit ({MAX_PATH_DEP_DEPTH}) at '{label}'"
                ));
                break;
            }
            let mut candidate_dirs: Vec<String> = Vec::new();
            let parent_is_ws_member = match &item {
                PathWorkItem::WorkspaceMember(member) => {
                    let member_base =
                        normalize_rel_join(workspace_root, member).unwrap_or_default();
                    let member_cargo = if member == "." {
                        ws_cargo_rel.clone()
                    } else if member_base.is_empty() {
                        "Cargo.toml".to_string()
                    } else {
                        format!("{member_base}/Cargo.toml")
                    };
                    if let Some(edges) = snap.crate_dep_edges.get(member) {
                        for edge in edges {
                            if let Some(rel) = edge.path.as_deref() {
                                match normalize_rel_join(&member_base, rel) {
                                    Some(norm_dir) => candidate_dirs.push(norm_dir),
                                    None => snap.malformed_manifests.push(format!(
                                        "{member_cargo}: local path dependency '{rel}' escapes repository root"
                                    )),
                                }
                            } else if edge.workspace
                                && let Some(ws_dep) = snap.workspace_dep_keys.get(&edge.key)
                                && let Some(rel) = ws_dep.path.as_deref()
                            {
                                match normalize_rel_join(workspace_root, rel) {
                                    Some(norm_dir) => candidate_dirs.push(norm_dir),
                                    None => snap.malformed_manifests.push(format!(
                                        "{ws_cargo_rel}: [workspace.dependencies].{} path '{rel}' escapes repository root",
                                        edge.key
                                    )),
                                }
                            }
                        }
                    }
                    true
                }
                PathWorkItem::ExternalPathCrate(src_dir) => {
                    let has_self_workspace = match visited_repo_dirs.get(src_dir).copied() {
                        Some(PathVisitState::Member | PathVisitState::Failed) => continue,
                        Some(PathVisitState::NonMember {
                            is_nested_workspace,
                            ..
                        }) => is_nested_workspace,
                        None => false,
                    };
                    let src_cargo = if src_dir.is_empty() {
                        "Cargo.toml".to_string()
                    } else {
                        format!("{src_dir}/Cargo.toml")
                    };
                    let mut inherited_ws_keys: Vec<String> = Vec::new();
                    let mut pkg_workspace: Option<String> = None;
                    let mut needs_pkg_ws_inherit = false;
                    if let Some(local) = snap.path_dep_crates.get(src_dir) {
                        pkg_workspace = local.package.workspace.clone();
                        needs_pkg_ws_inherit = local.package.version_workspace
                            || local.package.edition_workspace
                            || local.package.rust_version_workspace
                            || local.package.license_workspace;
                        for edge in &local.edges {
                            // Cargo ignores dev-dependencies (including target-specific
                            // dev-dependencies) of external non-member path dependencies.
                            if edge.kind == CrateDepKind::Dev {
                                continue;
                            }
                            if let Some(rel) = edge.path.as_deref() {
                                match normalize_rel_join(src_dir, rel) {
                                    Some(norm_dir) => candidate_dirs.push(norm_dir),
                                    None => snap.malformed_manifests.push(format!(
                                        "{src_cargo}: local path dependency '{rel}' escapes repository root"
                                    )),
                                }
                            } else if edge.workspace {
                                inherited_ws_keys.push(edge.key.clone());
                            }
                        }
                    }
                    if !inherited_ws_keys.is_empty() || needs_pkg_ws_inherit {
                        match self.resolve_enclosing_external_workspace(
                            src_dir,
                            pkg_workspace.as_deref(),
                            has_self_workspace,
                            &mut ext_ws_cache,
                        )? {
                            Err(reason) => {
                                snap.malformed_manifests.push(format!(
                                    "{src_cargo}: workspace inheritance failed: {reason}"
                                ));
                            }
                            Ok(ext_ws_root) => {
                                let ext_ws_cargo = if ext_ws_root.is_empty() {
                                    "Cargo.toml".to_string()
                                } else {
                                    format!("{ext_ws_root}/Cargo.toml")
                                };
                                let mut resolved_inherited: BTreeMap<String, String> =
                                    BTreeMap::new();
                                if let Some(ExternalWorkspaceCacheEntry::Workspace {
                                    deps, ..
                                }) = ext_ws_cache.get(&ext_ws_root)
                                {
                                    for key in inherited_ws_keys {
                                        match deps.get(&key) {
                                            None => {
                                                snap.malformed_manifests.push(format!(
                                                    "{src_cargo}: inherited dependency '{key}' not found in enclosing workspace '{ext_ws_cargo}'"
                                                ));
                                            }
                                            Some(ws_dep) => {
                                                if let Some(rel) = ws_dep.path.as_deref() {
                                                    match normalize_rel_join(&ext_ws_root, rel) {
                                                        Some(norm_dir) => {
                                                            resolved_inherited
                                                                .insert(key, norm_dir.clone());
                                                            candidate_dirs.push(norm_dir);
                                                        }
                                                        None => {
                                                            snap.malformed_manifests.push(format!(
                                                                "{ext_ws_cargo}: [workspace.dependencies].{key} path '{rel}' escapes repository root"
                                                            ));
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                if !resolved_inherited.is_empty()
                                    && let Some(local) = snap.path_dep_crates.get_mut(src_dir)
                                {
                                    local.inherited_path_targets.extend(resolved_inherited);
                                }
                            }
                        }
                    }
                    false
                }
            };
            for norm_dir in candidate_dirs {
                self.visit_local_path_dep_target(
                    workspace_root,
                    &norm_ws_root,
                    &norm_dir,
                    depth + 1,
                    parent_is_ws_member,
                    &exclude_paths,
                    &mut discovered_members,
                    &mut visited_repo_dirs,
                    &mut ext_ws_cache,
                    &mut worklist,
                    &mut snap,
                )?;
            }
        }

        snap.workspace_members = discovered_members.into_iter().collect();

        // Parse `<workspace_root>/dependency-owners.toml` strictly relative to `workspace_root`,
        // separating managed `owns_external` from legacy `external` and failing closed on parse
        // errors or malformed non-string/non-array known fields.
        let owners_rel = join_workspace_rel_path(workspace_root, "dependency-owners.toml");
        if let Some(raw) = self.read_file(&owners_rel)? {
            match raw.parse::<toml::Table>() {
                Ok(table) => {
                    if let Some(owners_val) = table.get("owners") {
                        match owners_val.as_table() {
                            None => {
                                snap.malformed_manifests
                                    .push(format!("{owners_rel}: [owners] must be a TOML table"));
                            }
                            Some(owners) => {
                                for (k, v) in owners {
                                    let Some(tbl) = v.as_table() else {
                                        snap.malformed_manifests.push(format!(
                                            "{owners_rel}: [owners.{k}] must be a TOML table"
                                        ));
                                        continue;
                                    };
                                    let owns_external = parse_string_list_field(
                                        tbl,
                                        "owns_external",
                                        &owners_rel,
                                        k,
                                        &mut snap.malformed_manifests,
                                    );
                                    let has_legacy_external_key = tbl.contains_key("external");
                                    let legacy_external = parse_string_list_field(
                                        tbl,
                                        "external",
                                        &owners_rel,
                                        k,
                                        &mut snap.malformed_manifests,
                                    );
                                    let crate_path = parse_opt_string_field(
                                        tbl,
                                        "crate_path",
                                        &owners_rel,
                                        k,
                                        &mut snap.malformed_manifests,
                                    );
                                    let package = parse_opt_string_field(
                                        tbl,
                                        "package",
                                        &owners_rel,
                                        k,
                                        &mut snap.malformed_manifests,
                                    );
                                    let block_id = parse_opt_string_field(
                                        tbl,
                                        "block_id",
                                        &owners_rel,
                                        k,
                                        &mut snap.malformed_manifests,
                                    );
                                    let mode = parse_opt_string_field(
                                        tbl,
                                        "mode",
                                        &owners_rel,
                                        k,
                                        &mut snap.malformed_manifests,
                                    );
                                    let notice_sha256 = parse_opt_string_field(
                                        tbl,
                                        "notice_sha256",
                                        &owners_rel,
                                        k,
                                        &mut snap.malformed_manifests,
                                    );
                                    snap.owner_entries.insert(
                                        k.clone(),
                                        OwnerEntryObserved {
                                            crate_path,
                                            package,
                                            block_id,
                                            mode,
                                            notice_sha256,
                                            owns_external,
                                            legacy_external,
                                            has_legacy_external_key,
                                        },
                                    );
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    snap.malformed_manifests
                        .push(format!("{owners_rel}: {err}"));
                }
            }
        }

        Ok(snap)
    }

    fn inspect_canonical_kernel_manifest(&self) -> Result<Option<KernelManifestObserved>> {
        let rel = "contracts/crates/shared/kernel/domain/Cargo.toml";
        let Some(raw) = self.read_file(rel)? else {
            return Ok(None);
        };
        match raw.parse::<toml::Table>() {
            Ok(table) => {
                let (pkg, edges) = parse_crate_package_and_edges(&table);
                let lib_table = table.get("lib").and_then(toml::Value::as_table);
                let lib_name = lib_table
                    .and_then(|lib| lib.get("name"))
                    .and_then(toml::Value::as_str)
                    .map(str::to_string);
                let lib_path = lib_table
                    .and_then(|lib| lib.get("path"))
                    .and_then(toml::Value::as_str)
                    .map(str::to_string);
                let build_dep_labels: Vec<String> = edges
                    .iter()
                    .filter(|e| e.kind == CrateDepKind::Build)
                    .map(|e| match &e.target_cfg {
                        Some(cfg) => format!("target.'{cfg}'.{}:{}", e.kind.as_str(), e.key),
                        None => format!("{}:{}", e.kind.as_str(), e.key),
                    })
                    .collect();
                Ok(Some(KernelManifestObserved {
                    package_name: pkg.name,
                    lib_name,
                    lib_path,
                    has_build_deps: !build_dep_labels.is_empty(),
                    build_dep_labels,
                    parse_error: None,
                }))
            }
            Err(err) => Ok(Some(KernelManifestObserved {
                parse_error: Some(err.to_string()),
                ..Default::default()
            })),
        }
    }

    fn inspect_canonical_kernel_api(
        &self,
        root_file: &str,
    ) -> Result<std::result::Result<KernelCrateApi, String>> {
        let dir = Dir::open(&self.repo_root)?;
        extract_canonical_kernel_api(
            |rel, max_bytes| read_bounded_utf8_file(&dir, rel, max_bytes),
            root_file,
        )
    }
}

fn read_bounded_utf8_file(dir: &Dir, rel: &str, max_bytes: usize) -> Result<BoundedSourceRead> {
    use crate::catalog_fs::sanitize_relative_path;
    use std::io::Read;
    use std::path::Component;

    let clean = sanitize_relative_path(rel)?;
    let parts: Vec<&str> = clean
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    let Some((file_name, parents)) = parts.split_last() else {
        return Ok(BoundedSourceRead::Missing);
    };
    let Some(parent_dir) = dir.walk(parents)? else {
        return Ok(BoundedSourceRead::Missing);
    };
    let Some((file, len)) = parent_dir.open_file(file_name)? else {
        return Ok(BoundedSourceRead::Missing);
    };
    if len > max_bytes as u64 {
        return Ok(BoundedSourceRead::TooLarge(len));
    }
    // Pre-allocate `validated_len + 1` so `read_to_end` reads EOF into the spare slot without
    // doubling capacity (e.g. retaining 524,289 bytes rather than 1,048,576 for a 512 KiB file),
    // while `take(max_bytes + 1)` still detects concurrent growth beyond `max_bytes`.
    let initial_cap = usize::try_from(len)
        .unwrap_or(max_bytes)
        .min(max_bytes)
        .saturating_add(1);
    let mut buf = Vec::with_capacity(initial_cap);
    let cap_plus_one = (max_bytes as u64).saturating_add(1);
    file.take(cap_plus_one)
        .read_to_end(&mut buf)
        .map_err(|e| HachiError::io(rel.to_string(), e))?;
    if buf.len() > max_bytes {
        return Ok(BoundedSourceRead::TooLarge(buf.len() as u64));
    }
    match String::from_utf8(buf) {
        Ok(text) => Ok(BoundedSourceRead::Ok(text)),
        Err(_) => Ok(BoundedSourceRead::InvalidUtf8),
    }
}

fn normalize_rel_join(base: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in base.split('/').chain(rel.split('/')) {
        match seg {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn has_observed_package_fields(pkg: &CratePackageObserved) -> bool {
    pkg.name.is_some()
        || pkg.edition.is_some()
        || pkg.invalid_edition
        || pkg.rust_version.is_some()
        || pkg.workspace.is_some()
        || pkg.version_workspace
        || pkg.edition_workspace
        || pkg.rust_version_workspace
        || pkg.license_workspace
}

fn table_like_matches_external_pinned(
    tbl: &dyn toml_edit::TableLike,
    version: Option<&str>,
    git: Option<&str>,
    rev: Option<&str>,
    default_features: bool,
) -> bool {
    const FORBIDDEN_FOR_VERSION: &[&str] = &[
        "git",
        "rev",
        "branch",
        "tag",
        "path",
        "registry",
        "registry-index",
        "registry_index",
    ];
    const FORBIDDEN_FOR_GIT: &[&str] = &[
        "version",
        "branch",
        "tag",
        "path",
        "registry",
        "registry-index",
        "registry_index",
    ];
    let source_matches = if let Some(v) = version {
        tbl.get("version").and_then(|x| x.as_str()) == Some(v)
            && FORBIDDEN_FOR_VERSION.iter().all(|k| !tbl.contains_key(k))
    } else if let Some(g) = git {
        tbl.get("git").and_then(|x| x.as_str()) == Some(g)
            && rev.is_none_or(|r| tbl.get("rev").and_then(|x| x.as_str()) == Some(r))
            && FORBIDDEN_FOR_GIT.iter().all(|k| !tbl.contains_key(k))
    } else {
        false
    };
    if !source_matches {
        return false;
    }
    if !default_features {
        if tbl.contains_key("default_features") {
            return false;
        }
        if tbl.get("default-features").and_then(|x| x.as_bool()) != Some(false) {
            return false;
        }
    }
    true
}

fn set_str_field_preserving_decor(tbl: &mut dyn toml_edit::TableLike, key: &str, val: &str) {
    if tbl.get(key).and_then(|x| x.as_str()) == Some(val) {
        return;
    }
    if let Some(existing_item) = tbl.get_mut(key) {
        if let Some(existing_val) = existing_item.as_value_mut() {
            let decor = existing_val.decor().clone();
            let mut next = toml_edit::Value::from(val);
            *next.decor_mut() = decor;
            *existing_val = next;
        } else {
            *existing_item = toml_edit::value(val);
        }
    } else {
        tbl.insert(key, toml_edit::value(val));
    }
}

fn update_table_like_external_pinned(
    tbl: &mut dyn toml_edit::TableLike,
    version: Option<&str>,
    git: Option<&str>,
    rev: Option<&str>,
    default_features: bool,
) {
    if let Some(v) = version {
        set_str_field_preserving_decor(tbl, "version", v);
        for k in [
            "git",
            "rev",
            "branch",
            "tag",
            "path",
            "registry",
            "registry-index",
            "registry_index",
        ] {
            tbl.remove(k);
        }
    } else if let Some(g) = git {
        set_str_field_preserving_decor(tbl, "git", g);
        if let Some(r) = rev {
            set_str_field_preserving_decor(tbl, "rev", r);
        }
        for k in [
            "version",
            "branch",
            "tag",
            "path",
            "registry",
            "registry-index",
            "registry_index",
        ] {
            tbl.remove(k);
        }
    }
    // Keep `default-features = false` (removing any legacy underscore spelling so
    // both spellings are never emitted simultaneously).
    if !default_features {
        tbl.remove("default_features");
        if tbl.get("default-features").and_then(|x| x.as_bool()) != Some(false) {
            if let Some(existing_item) = tbl.get_mut("default-features") {
                if let Some(existing_val) = existing_item.as_value_mut() {
                    let decor = existing_val.decor().clone();
                    let mut next = toml_edit::Value::from(false);
                    *next.decor_mut() = decor;
                    *existing_val = next;
                } else {
                    *existing_item = toml_edit::value(false);
                }
            } else {
                tbl.insert("default-features", toml_edit::value(false));
            }
        }
    }
}

fn relative_to_workspace(workspace_root: &str, norm_dir: &str) -> Option<String> {
    let norm_ws = normalize_rel_join("", workspace_root)?;
    if norm_ws.is_empty() {
        return if norm_dir.is_empty() {
            Some(".".to_string())
        } else {
            Some(norm_dir.to_string())
        };
    }
    if norm_dir == norm_ws {
        Some(".".to_string())
    } else {
        norm_dir
            .strip_prefix(&format!("{norm_ws}/"))
            .map(str::to_string)
    }
}

/// Computes a clean relative path from `workspace_root` to any normalized repo-relative
/// directory `norm_dir` (including outside-workspace members such as `"../tools"`).
fn relative_path_between(workspace_root: &str, norm_dir: &str) -> String {
    let ws_norm = normalize_rel_join("", workspace_root).unwrap_or_default();
    let ws_segs: Vec<&str> = ws_norm.split('/').filter(|s| !s.is_empty()).collect();
    let dir_segs: Vec<&str> = norm_dir.split('/').filter(|s| !s.is_empty()).collect();
    let common = ws_segs
        .iter()
        .zip(dir_segs.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts: Vec<&str> = vec![".."; ws_segs.len() - common];
    parts.extend_from_slice(&dir_segs[common..]);
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

fn parse_opt_string_field(
    tbl: &toml::Table,
    field: &str,
    owners_rel: &str,
    owner_key: &str,
    malformed: &mut Vec<String>,
) -> Option<String> {
    match tbl.get(field) {
        None => None,
        Some(toml::Value::String(s)) => Some(s.clone()),
        Some(_) => {
            malformed.push(format!(
                "{owners_rel}: [owners.{owner_key}].{field} must be a TOML string"
            ));
            None
        }
    }
}

fn opt_str_field(tbl: &toml::Table, key: &str, invalid: &mut Vec<String>) -> Option<String> {
    match tbl.get(key) {
        None => None,
        Some(toml::Value::String(s)) => Some(s.clone()),
        Some(_) => {
            invalid.push(key.to_string());
            None
        }
    }
}

fn opt_str_alias_field(
    tbl: &toml::Table,
    primary: &str,
    alias: &str,
    invalid: &mut Vec<String>,
) -> Option<String> {
    let a = opt_str_field(tbl, primary, invalid);
    let b = opt_str_field(tbl, alias, invalid);
    if a.is_some() && b.is_some() {
        invalid.push(alias.to_string());
    }
    a.or(b)
}

fn opt_bool_alias_field(
    tbl: &toml::Table,
    primary: &str,
    alias: &str,
    invalid: &mut Vec<String>,
) -> Option<bool> {
    let parse_one = |k: &str, inv: &mut Vec<String>| match tbl.get(k) {
        None => None,
        Some(toml::Value::Boolean(b)) => Some(*b),
        Some(_) => {
            inv.push(k.to_string());
            None
        }
    };
    let a = parse_one(primary, invalid);
    let b = parse_one(alias, invalid);
    if a.is_some() && b.is_some() {
        invalid.push(alias.to_string());
    }
    a.or(b)
}

fn opt_str_array_field(tbl: &toml::Table, key: &str, invalid: &mut Vec<String>) -> Vec<String> {
    match tbl.get(key) {
        None => Vec::new(),
        Some(toml::Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push(s.to_string());
                } else {
                    invalid.push(key.to_string());
                }
            }
            out
        }
        Some(_) => {
            invalid.push(key.to_string());
            Vec::new()
        }
    }
}

fn parse_workspace_dep_observed(v: &toml::Value) -> WorkspaceDepObserved {
    match v {
        toml::Value::String(ver) => WorkspaceDepObserved {
            version: Some(ver.clone()),
            ..Default::default()
        },
        toml::Value::Table(tbl) => {
            let mut invalid_keys = Vec::new();
            let version = opt_str_field(tbl, "version", &mut invalid_keys);
            let git = opt_str_field(tbl, "git", &mut invalid_keys);
            let rev = opt_str_field(tbl, "rev", &mut invalid_keys);
            let branch = opt_str_field(tbl, "branch", &mut invalid_keys);
            let tag = opt_str_field(tbl, "tag", &mut invalid_keys);
            let path = opt_str_field(tbl, "path", &mut invalid_keys);
            let registry = opt_str_field(tbl, "registry", &mut invalid_keys);
            let registry_index =
                opt_str_alias_field(tbl, "registry-index", "registry_index", &mut invalid_keys);
            let package_alias = opt_str_field(tbl, "package", &mut invalid_keys);
            let default_features = opt_bool_alias_field(
                tbl,
                "default-features",
                "default_features",
                &mut invalid_keys,
            );
            let has_features_key = tbl.contains_key("features");
            let features = opt_str_array_field(tbl, "features", &mut invalid_keys);
            if tbl.contains_key("optional") {
                invalid_keys.push("optional".to_string());
            }
            if tbl.contains_key("workspace") {
                invalid_keys.push("workspace".to_string());
            }
            let mut extra_keys = Vec::new();
            for key in tbl.keys() {
                if !matches!(
                    key.as_str(),
                    "version"
                        | "git"
                        | "rev"
                        | "branch"
                        | "tag"
                        | "path"
                        | "registry"
                        | "registry-index"
                        | "registry_index"
                        | "package"
                        | "default-features"
                        | "default_features"
                        | "features"
                        | "optional"
                        | "workspace"
                ) {
                    extra_keys.push(key.clone());
                }
            }
            WorkspaceDepObserved {
                version,
                git,
                rev,
                branch,
                tag,
                path,
                registry,
                registry_index,
                package_alias,
                default_features,
                features,
                has_features_key,
                extra_keys,
                invalid_keys,
            }
        }
        _ => WorkspaceDepObserved {
            invalid_keys: vec!["<non-table-dependency>".to_string()],
            ..Default::default()
        },
    }
}

fn parse_string_list_field(
    tbl: &toml::Table,
    field: &str,
    owners_rel: &str,
    owner_key: &str,
    malformed: &mut Vec<String>,
) -> Vec<String> {
    match tbl.get(field) {
        None => Vec::new(),
        Some(toml::Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push(s.to_string());
                } else {
                    malformed.push(format!(
                        "{owners_rel}: [owners.{owner_key}].{field} contains non-string entry"
                    ));
                }
            }
            out
        }
        Some(_) => {
            malformed.push(format!(
                "{owners_rel}: [owners.{owner_key}].{field} must be a TOML array of strings"
            ));
            Vec::new()
        }
    }
}

fn normalize_workspace_member_literal(raw: &str) -> std::result::Result<String, String> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') {
        return Err("empty, NUL, or backslash path".into());
    }
    if raw.starts_with('/') {
        return Err("absolute path is not allowed".into());
    }
    let mut parts = Vec::new();
    for seg in raw.split('/') {
        match seg {
            "" | "." => continue,
            ".." => return Err("parent '..' traversal is not allowed".into()),
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        Ok(".".to_string())
    } else {
        Ok(parts.join("/"))
    }
}

/// Deterministically expands Cargo workspace member globs using a bounded iterative directory
/// walk (skipping ONLY `.git` and symlinks — NEVER silently skipping `target`! — counting raw
/// filesystem hits BEFORE `[workspace].exclude` or `Cargo.toml` filtering for Cargo parity,
/// pruning non-matching prefix subtrees via `CargoGlob::can_match_descendant`, enforcing strict
/// bounded walk limits fail-closed, and recording non-excluded matched directories lacking a
/// `Cargo.toml` so callers fail closed).
fn expand_workspace_member_globs(
    ws_dir: &Path,
    member_globs: &[CargoGlob],
    excludes: &[String],
) -> std::result::Result<GlobExpansion, String> {
    let mut raw_hits = vec![0usize; member_globs.len()];
    if !ws_dir.is_dir() {
        return Ok(GlobExpansion {
            matched: Vec::new(),
            missing_manifest_dirs: Vec::new(),
            raw_hits,
        });
    }
    let mut matched = BTreeSet::new();
    let mut missing_manifest_dirs = BTreeSet::new();
    let mut stack: Vec<(PathBuf, Vec<String>, usize, bool)> =
        vec![(ws_dir.to_path_buf(), Vec::new(), 0, false)];
    let mut visited_dirs = 0usize;
    let mut visited_entries = 0usize;

    while let Some((dir_path, rel_segs, depth, already_excluded)) = stack.pop() {
        if depth > MAX_GLOB_DEPTH {
            return Err(format!(
                "workspace glob traversal exceeded maximum depth ({MAX_GLOB_DEPTH})"
            ));
        }
        visited_dirs += 1;
        if visited_dirs > MAX_GLOB_WALK_DIRS {
            return Err(format!(
                "workspace glob traversal exceeded maximum visited directories ({MAX_GLOB_WALK_DIRS})"
            ));
        }
        let read_dir = fs::read_dir(&dir_path)
            .map_err(|e| format!("unable to read directory '{}': {e}", dir_path.display()))?;
        let mut entries: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
        for entry_res in read_dir {
            visited_entries += 1;
            if visited_entries > MAX_GLOB_ENTRIES {
                return Err(format!(
                    "workspace glob traversal exceeded maximum visited entries ({MAX_GLOB_ENTRIES})"
                ));
            }
            let entry = entry_res
                .map_err(|e| format!("failed reading entry under '{}': {e}", dir_path.display()))?;
            let file_type = entry.file_type().map_err(|e| {
                format!(
                    "failed inspecting file type for '{}': {e}",
                    entry.path().display()
                )
            })?;
            if file_type.is_symlink() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name == ".git" {
                continue;
            }
            entries.push((name, entry.path(), file_type));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        // Push in reverse sorted order so LIFO pops in deterministic ascending order.
        for (name, child_path, file_type) in entries.into_iter().rev() {
            let mut child_segs = rel_segs.clone();
            child_segs.push(name);
            let seg_refs: Vec<&str> = child_segs.iter().map(String::as_str).collect();

            // Count raw filesystem glob hits BEFORE applying `[workspace].exclude` or
            // filtering non-directories / missing `Cargo.toml` (matches Cargo behavior for
            // `extras/*` with excluded `extras/disabled` or file `extras/README.md`).
            let mut any_match = false;
            for (idx, g) in member_globs.iter().enumerate() {
                if g.matches_segments(&seg_refs) {
                    raw_hits[idx] += 1;
                    any_match = true;
                }
            }

            if !file_type.is_dir() {
                continue;
            }

            let child_rel = child_segs.join("/");
            let child_excluded = already_excluded || is_excluded_path(&child_rel, excludes);
            if !child_excluded {
                if any_match {
                    if child_path.join("Cargo.toml").is_file() {
                        matched.insert(child_rel);
                    } else {
                        missing_manifest_dirs.insert(child_rel);
                    }
                }
                if member_globs
                    .iter()
                    .any(|g| g.can_match_descendant(&seg_refs))
                {
                    stack.push((child_path, child_segs, depth + 1, false));
                }
            } else if member_globs
                .iter()
                .enumerate()
                .any(|(idx, g)| raw_hits[idx] == 0 && g.can_match_descendant(&seg_refs))
            {
                // Descend inside excluded subtrees ONLY while a glob still has zero raw hits and
                // can still match a descendant (e.g. `exclude = ["extras"]` + `members = ["extras/*"]`).
                stack.push((child_path, child_segs, depth + 1, true));
            }
        }
    }

    Ok(GlobExpansion {
        matched: matched.into_iter().collect(),
        missing_manifest_dirs: missing_manifest_dirs.into_iter().collect(),
        raw_hits,
    })
}

fn parse_crate_package_and_edges(
    table: &toml::Table,
) -> (CratePackageObserved, Vec<CrateDepObserved>) {
    let (pkg, edges, _) = parse_crate_package_and_edges_checked(table);
    (pkg, edges)
}

fn parse_crate_package_and_edges_checked(
    table: &toml::Table,
) -> (CratePackageObserved, Vec<CrateDepObserved>, bool) {
    let mut pkg_ws_invalid = false;
    let pkg_obs = if let Some(pkg) = table.get("package").and_then(toml::Value::as_table) {
        let inherits = |key: &str| {
            pkg.get(key)
                .and_then(toml::Value::as_table)
                .and_then(|t| t.get("workspace"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(false)
        };
        let edition_workspace = inherits("edition");
        let (edition, invalid_edition) = if edition_workspace {
            (None, false)
        } else {
            match pkg.get("edition") {
                None => (None, false),
                Some(toml::Value::String(s)) => (Some(s.clone()), false),
                Some(_) => (None, true),
            }
        };
        let workspace = match pkg.get("workspace") {
            None => None,
            Some(toml::Value::String(s)) => Some(s.clone()),
            Some(_) => {
                pkg_ws_invalid = true;
                None
            }
        };
        CratePackageObserved {
            name: pkg
                .get("name")
                .and_then(toml::Value::as_str)
                .map(str::to_string),
            edition,
            invalid_edition,
            rust_version: pkg
                .get("rust-version")
                .and_then(toml::Value::as_str)
                .map(str::to_string),
            workspace,
            version_workspace: inherits("version"),
            edition_workspace,
            rust_version_workspace: inherits("rust-version"),
            license_workspace: inherits("license"),
        }
    } else {
        CratePackageObserved::default()
    };

    let mut edges = Vec::new();
    collect_dep_sections(table, None, &mut edges);
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for (cfg, cfg_val) in targets {
            if let Some(tbl) = cfg_val.as_table() {
                collect_dep_sections(tbl, Some(cfg.clone()), &mut edges);
            }
        }
    }
    (pkg_obs, edges, pkg_ws_invalid)
}

fn collect_dep_sections(
    table: &toml::Table,
    target_cfg: Option<String>,
    out: &mut Vec<CrateDepObserved>,
) {
    let sections = [
        ("dependencies", CrateDepKind::Normal),
        ("build-dependencies", CrateDepKind::Build),
        ("build_dependencies", CrateDepKind::Build),
        ("dev-dependencies", CrateDepKind::Dev),
        ("dev_dependencies", CrateDepKind::Dev),
    ];
    for (section_key, kind) in sections {
        if let Some(deps) = table.get(section_key).and_then(toml::Value::as_table) {
            collect_observed_crate_edges(deps, kind, target_cfg.clone(), out);
        }
    }
}

fn collect_observed_crate_edges(
    deps: &toml::Table,
    kind: CrateDepKind,
    target_cfg: Option<String>,
    out: &mut Vec<CrateDepObserved>,
) {
    for (k, v) in deps {
        let obs = match v {
            toml::Value::String(ver) => CrateDepObserved {
                key: k.clone(),
                kind,
                version: Some(ver.clone()),
                target_cfg: target_cfg.clone(),
                ..Default::default()
            },
            toml::Value::Table(tbl) => {
                let mut invalid_keys = Vec::new();
                let workspace = match tbl.get("workspace") {
                    None => false,
                    Some(toml::Value::Boolean(b)) => *b,
                    Some(_) => {
                        invalid_keys.push("workspace".to_string());
                        false
                    }
                };
                let optional = match tbl.get("optional") {
                    None => None,
                    Some(toml::Value::Boolean(b)) => Some(*b),
                    Some(_) => {
                        invalid_keys.push("optional".to_string());
                        None
                    }
                };
                let version = opt_str_field(tbl, "version", &mut invalid_keys);
                let git = opt_str_field(tbl, "git", &mut invalid_keys);
                let rev = opt_str_field(tbl, "rev", &mut invalid_keys);
                let branch = opt_str_field(tbl, "branch", &mut invalid_keys);
                let tag = opt_str_field(tbl, "tag", &mut invalid_keys);
                let path = opt_str_field(tbl, "path", &mut invalid_keys);
                let registry = opt_str_field(tbl, "registry", &mut invalid_keys);
                let registry_index =
                    opt_str_alias_field(tbl, "registry-index", "registry_index", &mut invalid_keys);
                let package_alias = opt_str_field(tbl, "package", &mut invalid_keys);
                let default_features = opt_bool_alias_field(
                    tbl,
                    "default-features",
                    "default_features",
                    &mut invalid_keys,
                );
                let features = opt_str_array_field(tbl, "features", &mut invalid_keys);
                let mut extra_keys = Vec::new();
                for key in tbl.keys() {
                    if !matches!(
                        key.as_str(),
                        "workspace"
                            | "optional"
                            | "version"
                            | "git"
                            | "rev"
                            | "branch"
                            | "tag"
                            | "path"
                            | "registry"
                            | "registry-index"
                            | "registry_index"
                            | "package"
                            | "default-features"
                            | "default_features"
                            | "features"
                    ) {
                        extra_keys.push(key.clone());
                    }
                }
                CrateDepObserved {
                    key: k.clone(),
                    kind,
                    workspace,
                    optional,
                    version,
                    git,
                    rev,
                    branch,
                    tag,
                    path,
                    registry,
                    registry_index,
                    package_alias,
                    default_features,
                    features,
                    target_cfg: target_cfg.clone(),
                    extra_keys,
                    invalid_keys,
                }
            }
            _ => CrateDepObserved {
                key: k.clone(),
                kind,
                target_cfg: target_cfg.clone(),
                invalid_keys: vec!["<non-table-dependency>".to_string()],
                ..Default::default()
            },
        };
        out.push(obs);
    }
}

fn upsert_crate_dep_edge(deps: &mut toml_edit::Table, edge: &CrateDepEdgeSpec) {
    let mut existing_features: BTreeSet<String> = deps
        .get(edge.workspace_key.as_str())
        .and_then(|item| item.as_table_like())
        .and_then(|tbl| tbl.get("features"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    existing_features.extend(edge.features.iter().cloned());

    let mut inline = deps
        .get(edge.workspace_key.as_str())
        .and_then(|item| item.as_inline_table())
        .cloned()
        .unwrap_or_default();
    inline.insert("workspace", toml_edit::Value::from(true));
    if !existing_features.is_empty() {
        let mut arr = toml_edit::Array::new();
        for f in existing_features {
            arr.push(f.as_str());
        }
        inline.insert("features", toml_edit::Value::Array(arr));
    }
    deps[edge.workspace_key.as_str()] = toml_edit::value(inline);
}

fn inspect_crate_manifest(
    path: &std::path::Path,
    ws_aliases: &BTreeMap<String, String>,
) -> (Option<String>, Vec<String>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (None, vec![]);
    };
    let Ok(table) = raw.parse::<toml::Table>() else {
        return (None, vec![]);
    };
    let pkg_name = table
        .get("package")
        .and_then(toml::Value::as_table)
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_string);
    let mut externals = Vec::new();
    let mut collect_deps = |deps: &toml::Table| {
        for (k, v) in deps {
            let uses_workspace = v
                .as_table()
                .and_then(|t| t.get("workspace"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);
            let resolved = v
                .as_table()
                .and_then(|t| t.get("package"))
                .and_then(toml::Value::as_str)
                .map(str::to_string)
                .or_else(|| uses_workspace.then(|| ws_aliases.get(k).cloned()).flatten())
                .unwrap_or_else(|| k.clone())
                .replace('_', "-");
            let is_local_shared = resolved.starts_with("shared-")
                || v.as_table().is_some_and(|t| t.contains_key("path"));
            if !is_local_shared && resolved != "thiserror" {
                externals.push(resolved);
            }
        }
    };
    for section in [
        "dependencies",
        "build-dependencies",
        "build_dependencies",
        "dev-dependencies",
        "dev_dependencies",
    ] {
        if let Some(deps) = table.get(section).and_then(toml::Value::as_table) {
            collect_deps(deps);
        }
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for (_cfg, tbl) in targets {
            if let Some(target_tbl) = tbl.as_table() {
                for section in [
                    "dependencies",
                    "build-dependencies",
                    "build_dependencies",
                    "dev-dependencies",
                    "dev_dependencies",
                ] {
                    if let Some(deps) = target_tbl.get(section).and_then(toml::Value::as_table) {
                        collect_deps(deps);
                    }
                }
            }
        }
    }
    (pkg_name, externals)
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawBlocksLock {
    schema_version: u32,
    #[serde(default)]
    blocks: BTreeMap<String, RawLockedBlock>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawLockedBlock {
    id: String,
    version: String,
    target: String,
    workspace_root: String,
    slot: String,
    capability: String,
    mode: String,
    #[serde(default)]
    used_kernel_port: bool,
    license: String,
    msrv: String,
    source_kind: String,
    repo: String,
    #[serde(default)]
    tag: String,
    #[serde(default)]
    rev: String,
    #[serde(default)]
    distribution_tree_sha256: String,
    #[serde(default)]
    templates_tree_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    notice_sha256: Option<String>,
    update_policy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_source_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_git_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reference_default_features: Option<bool>,
    #[serde(default)]
    reference_features: Vec<String>,
    #[serde(default)]
    target_gated_features: BTreeMap<String, String>,
    #[serde(default)]
    installed_members: Vec<String>,
    #[serde(default)]
    owner_key: String,
    #[serde(default)]
    owner_crate_path: String,
    #[serde(default)]
    owner_package: String,
    #[serde(default)]
    files: Vec<RawLockedFile>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
struct RawLockedFile {
    path: String,
    base_sha256: String,
}

impl RawBlocksLock {
    fn from_domain(lock: &BlocksLock) -> Self {
        let mut blocks = BTreeMap::new();
        for (k, v) in &lock.blocks {
            blocks.insert(
                k.clone(),
                RawLockedBlock {
                    id: v.id.clone(),
                    version: v.version.clone(),
                    target: v.target.clone(),
                    workspace_root: v.workspace_root.clone(),
                    slot: v.slot.clone(),
                    capability: v.capability.clone(),
                    mode: v.mode.as_str().to_string(),
                    used_kernel_port: v.used_kernel_port,
                    license: v.license.clone(),
                    msrv: v.msrv.clone(),
                    source_kind: v.source_kind.as_str().to_string(),
                    repo: v.repo.clone(),
                    tag: v.tag.clone(),
                    rev: v.rev.clone(),
                    distribution_tree_sha256: v.distribution_tree_sha256.clone(),
                    templates_tree_sha256: v.templates_tree_sha256.clone(),
                    notice_sha256: v.notice_sha256.clone(),
                    update_policy: v.update_policy.as_str().to_string(),
                    reference_package: v.reference_package.clone(),
                    reference_version: v.reference_version.clone(),
                    reference_source_kind: v.reference_source_kind.clone(),
                    reference_git_url: v.reference_git_url.clone(),
                    reference_default_features: v.reference_default_features,
                    reference_features: v.reference_features.clone(),
                    target_gated_features: v.target_gated_features.clone(),
                    installed_members: v.installed_members.clone(),
                    owner_key: v.owner_key.clone(),
                    owner_crate_path: v.owner_crate_path.clone(),
                    owner_package: v.owner_package.clone(),
                    files: v
                        .files
                        .iter()
                        .map(|f| RawLockedFile {
                            path: f.path.clone(),
                            base_sha256: f.base_sha256.clone(),
                        })
                        .collect(),
                },
            );
        }
        Self {
            schema_version: lock.schema_version,
            blocks,
        }
    }

    fn into_domain(self) -> Result<BlocksLock> {
        if self.schema_version != 1 {
            return Err(HachiError::InvalidManifest(format!(
                "unsupported blocks.lock.toml schema_version {} (expected 1)",
                self.schema_version
            )));
        }
        let mut blocks = BTreeMap::new();
        for (k, v) in self.blocks {
            let expected_key = BlocksLock::key(&v.target, &v.id);
            if k != expected_key {
                return Err(HachiError::InvalidManifest(format!(
                    "blocks.lock.toml key '{k}' does not match expected '{expected_key}' for id='{}' target='{}'",
                    v.id, v.target
                )));
            }
            let mode = InstallMode::parse(&v.mode).ok_or_else(|| {
                HachiError::InvalidManifest(format!("invalid locked mode '{}'", v.mode))
            })?;
            let source_kind = CatalogSourceKind::parse(&v.source_kind).ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "invalid locked source_kind '{}'",
                    v.source_kind
                ))
            })?;
            let update_policy = UpdatePolicy::parse(&v.update_policy).ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "invalid locked update_policy '{}'",
                    v.update_policy
                ))
            })?;
            blocks.insert(
                k,
                LockedBlock {
                    id: v.id,
                    version: v.version,
                    target: v.target,
                    workspace_root: v.workspace_root,
                    slot: v.slot,
                    capability: v.capability,
                    mode,
                    used_kernel_port: v.used_kernel_port,
                    license: v.license,
                    msrv: v.msrv,
                    source_kind,
                    repo: v.repo,
                    tag: v.tag,
                    rev: v.rev,
                    distribution_tree_sha256: v.distribution_tree_sha256,
                    templates_tree_sha256: v.templates_tree_sha256,
                    notice_sha256: v.notice_sha256,
                    update_policy,
                    reference_package: v.reference_package,
                    reference_version: v.reference_version,
                    reference_source_kind: v.reference_source_kind,
                    reference_git_url: v.reference_git_url,
                    reference_default_features: v.reference_default_features,
                    reference_features: v.reference_features,
                    target_gated_features: v.target_gated_features,
                    installed_members: v.installed_members,
                    owner_key: v.owner_key,
                    owner_crate_path: v.owner_crate_path,
                    owner_package: v.owner_package,
                    files: v
                        .files
                        .into_iter()
                        .map(|f| LockedFile {
                            path: f.path,
                            base_sha256: f.base_sha256,
                        })
                        .collect(),
                },
            );
        }
        Ok(BlocksLock {
            schema_version: self.schema_version,
            blocks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_bounded_utf8_file_preallocates_len_plus_one_without_doubling_capacity() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir_path = std::env::temp_dir().join(format!(
            "hachi-bounded-read-cap-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir_path).unwrap();

        let exact_cap = 512 * 1024;
        let exact_path = dir_path.join("exact.rs");
        std::fs::write(&exact_path, vec![b'a'; exact_cap]).unwrap();

        let over_path = dir_path.join("over.rs");
        std::fs::write(&over_path, vec![b'a'; exact_cap + 1]).unwrap();

        let dir = Dir::open(&dir_path).unwrap();
        let exact = read_bounded_utf8_file(&dir, "exact.rs", exact_cap).unwrap();
        match exact {
            BoundedSourceRead::Ok(text) => {
                assert_eq!(text.len(), exact_cap);
                assert_eq!(
                    text.capacity(),
                    exact_cap + 1,
                    "read_to_end must retain validated_len + 1 capacity rather than doubling to 1 MiB"
                );
            }
            other => panic!("expected Ok, got {other:?}"),
        }

        let over = read_bounded_utf8_file(&dir, "over.rs", exact_cap).unwrap();
        assert_eq!(over, BoundedSourceRead::TooLarge((exact_cap + 1) as u64));

        let _ = std::fs::remove_dir_all(&dir_path);
    }

    #[test]
    fn cargo_glob_matches_star_question_char_class_and_doublestar_and_rejects_malformed() {
        let g1 = CargoGlob::parse("crates/*/application").unwrap();
        assert!(g1.matches_segments(&["crates", "demo", "application"]));
        assert!(!g1.matches_segments(&["crates", "a", "b", "application"]));

        let g2 = CargoGlob::parse("crates/**/app?_[a-c][!0-9]").unwrap();
        assert!(g2.matches_segments(&["crates", "app1_bx"]));
        assert!(g2.matches_segments(&["crates", "x", "y", "appz_ca"]));
        assert!(!g2.matches_segments(&["crates", "app1_b5"]));
        assert!(!g2.matches_segments(&["crates", "app1_dx"]));

        assert!(CargoGlob::parse("crates/[unclosed").is_err());
        assert!(CargoGlob::parse("crates/{a,b}").is_err());
        assert!(CargoGlob::parse("../outside/*").is_err());
        assert!(CargoGlob::parse("/abs/path").is_err());
    }

    #[test]
    fn inspect_crate_manifest_only_applies_workspace_alias_when_workspace_true() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir_path = std::env::temp_dir().join(format!(
            "hachi-ws-alias-unit-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir_path).unwrap();
        let manifest = dir_path.join("Cargo.toml");
        std::fs::write(
            &manifest,
            "[package]\nname = \"shared-log-infrastructure\"\nversion = \"0.1.0\"\n\n[dependencies]\nlog = \"0.4\"\nws_log = { workspace = true }\n",
        )
        .unwrap();

        let mut ws_aliases = BTreeMap::new();
        ws_aliases.insert("log".to_string(), "tracing".to_string());
        ws_aliases.insert("ws_log".to_string(), "tracing".to_string());

        let (_, externals) = inspect_crate_manifest(&manifest, &ws_aliases);
        assert!(
            externals.iter().any(|e| e == "log"),
            "direct `log = \"0.4\"` MUST resolve to `log`, not workspace alias `tracing`: {externals:?}"
        );
        assert!(
            externals.iter().any(|e| e == "tracing"),
            "`ws_log = {{ workspace = true }}` MUST resolve via workspace alias to `tracing`: {externals:?}"
        );

        let _ = std::fs::remove_dir_all(&dir_path);
    }

    #[test]
    fn scan_local_owners_in_workspace_isolates_custom_workspace_root_from_default_sdk() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo = std::env::temp_dir().join(format!(
            "hachi-custom-ws-root-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(repo.join("sdk/crates/shared/logging/infrastructure")).unwrap();
        std::fs::write(
            repo.join("sdk/dependency-owners.toml"),
            "[owners.shared-logging-infrastructure]\nexternal = [\"tracing\"]\n",
        )
        .unwrap();
        std::fs::write(
            repo.join("sdk/crates/shared/logging/infrastructure/Cargo.toml"),
            "[package]\nname = \"shared-logging-infrastructure\"\nversion = \"0.1.0\"\n\n[dependencies]\ntracing = \"0.1\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(repo.join("custom_sdk")).unwrap();
        std::fs::write(
            repo.join("custom_sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n",
        )
        .unwrap();

        let store = FsWorkspaceStore::new(&repo);
        let view = store
            .scan_local_owners_in_workspace("rust-sdk", "custom_sdk")
            .unwrap();
        assert!(
            view.owners.is_empty(),
            "custom_sdk scan MUST NOT read unrelated sdk/ owners: {:?}",
            view.owners
        );

        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn glob_expansion_prunes_deep_unrelated_prefix_and_reports_missing_manifest_dirs() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let ws = std::env::temp_dir().join(format!(
            "hachi-glob-prune-unit-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(ws.join("crates/app/application")).unwrap();
        std::fs::write(
            ws.join("crates/app/application/Cargo.toml"),
            "[package]\nname = \"app-application\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(ws.join("crates/broken/application")).unwrap();

        // Create 35-level-deep unrelated `docs/d1/d2/.../d35` (exceeds MAX_GLOB_DEPTH = 32).
        let mut deep_docs = ws.join("docs");
        for i in 1..=35 {
            deep_docs = deep_docs.join(format!("d{i}"));
        }
        std::fs::create_dir_all(&deep_docs).unwrap();

        let globs = vec![CargoGlob::parse("crates/*/application").unwrap()];
        let exp = expand_workspace_member_globs(&ws, &globs, &[]).unwrap();
        assert_eq!(exp.matched, vec!["crates/app/application".to_string()]);
        assert_eq!(
            exp.missing_manifest_dirs,
            vec!["crates/broken/application".to_string()]
        );

        // Matching subtree exceeding MAX_GLOB_DEPTH MUST still fail closed!
        let mut deep_crates = ws.join("crates");
        for i in 1..=35 {
            deep_crates = deep_crates.join(format!("d{i}"));
        }
        std::fs::create_dir_all(&deep_crates).unwrap();
        let deep_globs = vec![CargoGlob::parse("crates/**").unwrap()];
        let err = expand_workspace_member_globs(&ws, &deep_globs, &[]).unwrap_err();
        assert!(err.contains("maximum depth"), "{err}");

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn workspace_dep_parser_and_patcher_handle_legacy_default_features_optional_and_local_rebind() {
        // 1. Legacy `default_features = false` normalizes cleanly without emitting duplicate keys.
        let store = FsWorkspaceStore::new(std::env::temp_dir());
        let cargo_in = "[workspace]\nmembers = []\n\n[workspace.dependencies]\nhachi-observability = { git = \"https://example.invalid/repo.git\", rev = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\", default_features = false }\n";
        let patched = store
            .patch_cargo_workspace_non_destructive(
                cargo_in,
                &[],
                &[WorkspaceDepSpec::ExternalPinned {
                    name: "hachi-observability".into(),
                    version: None,
                    git: Some("https://example.invalid/repo.git".into()),
                    rev: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
                    default_features: false,
                }],
            )
            .unwrap();
        assert!(patched.contains("default-features = false"), "{patched}");
        assert!(
            !patched.contains("default_features"),
            "legacy underscore key must be removed: {patched}"
        );

        // 2. Parser rejects `optional = true`, `optional = false`, and simultaneous both spellings.
        for (label, raw_toml) in [
            ("optional-true", "version = \"0.1.0\"\noptional = true\n"),
            ("optional-false", "path = \"crates/a\"\noptional = false\n"),
            (
                "both-default-features",
                "version = \"0.1.0\"\ndefault-features = false\ndefault_features = false\n",
            ),
        ] {
            let tbl: toml::Table = raw_toml.parse().unwrap();
            let obs = parse_workspace_dep_observed(&toml::Value::Table(tbl));
            assert!(
                !obs.invalid_keys.is_empty(),
                "{label} must record invalid_keys: {obs:?}"
            );
        }

        // 3. LocalPath patcher refuses to rebind an existing non-canonical path or version entry.
        let rebind_in = "[workspace]\nmembers = []\n\n[workspace.dependencies]\nshared-observability-domain = { path = \"extra/old\" }\n";
        assert!(
            store
                .patch_cargo_workspace_non_destructive(
                    rebind_in,
                    &[],
                    &[WorkspaceDepSpec::LocalPath {
                        name: "shared-observability-domain".into(),
                        rel_path: "crates/shared/observability/domain".into(),
                    }],
                )
                .is_err()
        );

        // 4. Parser records `has_features_key = true` on empty `features = []` and captures extra keys.
        let empty_feat_tbl: toml::Table =
            "path = \"crates/shared/observability/domain\"\nfeatures = []\n"
                .parse()
                .unwrap();
        let obs_feat = parse_workspace_dep_observed(&toml::Value::Table(empty_feat_tbl));
        assert!(obs_feat.has_features_key);
        assert!(obs_feat.features.is_empty());

        let extra_key_tbl: toml::Table =
            "path = \"crates/shared/observability/domain\"\npublic = true\n"
                .parse()
                .unwrap();
        let obs_extra = parse_workspace_dep_observed(&toml::Value::Table(extra_key_tbl));
        assert_eq!(obs_extra.extra_keys, vec!["public".to_string()]);
    }

    #[test]
    fn glob_skips_target_only_at_root_and_discovers_nested_crates_target_application() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let ws = std::env::temp_dir().join(format!(
            "hachi-nested-target-unit-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(ws.join("target/debug")).unwrap();
        std::fs::create_dir_all(ws.join("crates/target/application")).unwrap();
        std::fs::write(
            ws.join("crates/target/application/Cargo.toml"),
            "[package]\nname = \"target-app\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();

        let globs = vec![CargoGlob::parse("crates/*/application").unwrap()];
        let exp = expand_workspace_member_globs(&ws, &globs, &[]).unwrap();
        assert_eq!(exp.matched, vec!["crates/target/application".to_string()]);
        assert!(exp.missing_manifest_dirs.is_empty());

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn implicit_member_promotion_is_order_independent_and_tolerates_external_non_member_dev_deps() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for (label, ext_key, local_key) in [
            ("ext-first", "a-ext", "z-local"),
            ("local-first", "z-ext", "a-local"),
        ] {
            let repo = std::env::temp_dir().join(format!(
                "hachi-promote-{label}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(repo.join("sdk/crates/app")).unwrap();
            std::fs::create_dir_all(repo.join("sdk/crates/z-local")).unwrap();
            std::fs::create_dir_all(repo.join("sdk/hidden")).unwrap();
            std::fs::create_dir_all(repo.join("vendor/a-ext")).unwrap();

            std::fs::write(
                repo.join("sdk/Cargo.toml"),
                "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n",
            )
            .unwrap();
            std::fs::write(
                repo.join("sdk/crates/app/Cargo.toml"),
                format!(
                    "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\n{ext_key} = {{ path = \"../../../vendor/a-ext\" }}\n{local_key} = {{ path = \"../z-local\" }}\n"
                ),
            )
            .unwrap();
            std::fs::write(
                repo.join("vendor/a-ext/Cargo.toml"),
                "[package]\nname = \"a-ext\"\nversion = \"0.1.0\"\n\n[dependencies]\nhidden = { path = \"../../sdk/hidden\" }\n\n[dev-dependencies]\ntest-data = { path = \"../test-data\" }\n\n[target.\"cfg(unix)\".dev-dependencies]\nunix-data = { path = \"../unix-data\" }\n",
            )
            .unwrap();
            std::fs::write(
                repo.join("sdk/crates/z-local/Cargo.toml"),
                "[package]\nname = \"z-local\"\nversion = \"0.1.0\"\n\n[dependencies]\nhidden = { path = \"../../hidden\" }\n",
            )
            .unwrap();
            std::fs::write(
                repo.join("sdk/hidden/Cargo.toml"),
                "[package]\nname = \"hidden\"\nversion = \"0.1.0\"\n\n[dependencies]\ntracing = \"0.1\"\n",
            )
            .unwrap();

            let store = FsWorkspaceStore::new(&repo);
            let snap = store.inspect_workspace_wiring("sdk").unwrap();
            assert!(
                snap.malformed_manifests.is_empty(),
                "{label}: external non-member missing dev-deps must be ignored: {:?}",
                snap.malformed_manifests
            );
            assert!(
                snap.workspace_members.iter().any(|m| m == "hidden"),
                "{label}: sdk/hidden MUST be promoted to workspace_members: {:?}",
                snap.workspace_members
            );
            assert!(
                snap.crate_dep_edges
                    .get("hidden")
                    .is_some_and(|edges| edges.iter().any(|e| e.key == "tracing")),
                "{label}: promoted sdk/hidden must expose tracing edge in crate_dep_edges"
            );
            assert!(
                !snap.path_dep_crates.contains_key("sdk/hidden"),
                "{label}: promoted sdk/hidden must move out of path_dep_crates"
            );

            let _ = std::fs::remove_dir_all(&repo);
        }
    }

    #[test]
    fn patch_cargo_workspace_supports_inline_dependencies_empty_and_non_empty() {
        let store = FsWorkspaceStore::new(std::env::temp_dir());
        for (label, input, expect_preserved) in [
            (
                "empty-inline",
                "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\ndependencies = {}\n",
                None,
            ),
            (
                "non-empty-inline",
                "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\ndependencies = { serde = \"1\" }\n",
                Some("serde"),
            ),
        ] {
            let patched = store
                .patch_cargo_workspace_non_destructive(
                    input,
                    &["crates/shared/observability/domain".into()],
                    &[
                        WorkspaceDepSpec::LocalPath {
                            name: "shared-observability-domain".into(),
                            rel_path: "crates/shared/observability/domain".into(),
                        },
                        WorkspaceDepSpec::ExternalPinned {
                            name: "hachi-observability".into(),
                            version: None,
                            git: Some("https://example.invalid/repo.git".into()),
                            rev: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
                            default_features: false,
                        },
                    ],
                )
                .unwrap();
            let parsed: toml::Table = patched
                .parse()
                .unwrap_or_else(|e| panic!("{label}: invalid TOML emitted:\n{patched}\nerr: {e}"));
            let ws_deps = parsed["workspace"]["dependencies"].as_table().unwrap();
            assert_eq!(
                ws_deps["shared-observability-domain"]["path"].as_str(),
                Some("crates/shared/observability/domain"),
                "{label}: {patched}"
            );
            assert_eq!(
                ws_deps["hachi-observability"]["default-features"].as_bool(),
                Some(false),
                "{label}: {patched}"
            );
            if let Some(key) = expect_preserved {
                assert_eq!(ws_deps[key].as_str(), Some("1"), "{label}: {patched}");
            }
        }
    }

    #[test]
    fn glob_discovers_root_target_application_prunes_target_debug_and_counts_raw_hits() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let ws = std::env::temp_dir().join(format!(
            "hachi-glob-target-raw-hits-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(ws.join("app/application")).unwrap();
        std::fs::write(
            ws.join("app/application/Cargo.toml"),
            "[package]\nname = \"app-application\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(ws.join("target/application")).unwrap();
        std::fs::write(
            ws.join("target/application/Cargo.toml"),
            "[package]\nname = \"target-application\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        // Create 35-level deep tree under `target/debug` (exceeds MAX_GLOB_DEPTH = 32);
        // `*/application` MUST prune `target/debug` without descending while still discovering
        // `target/application`!
        let mut deep_debug = ws.join("target/debug");
        for i in 1..=35 {
            deep_debug = deep_debug.join(format!("d{i}"));
        }
        std::fs::create_dir_all(&deep_debug).unwrap();

        // Also seed `extras/disabled` (excluded) and `notes/README.md` (file only) and empty `empty/`.
        std::fs::create_dir_all(ws.join("extras/disabled")).unwrap();
        std::fs::create_dir_all(ws.join("notes")).unwrap();
        std::fs::write(ws.join("notes/README.md"), "docs\n").unwrap();
        std::fs::create_dir_all(ws.join("empty")).unwrap();

        let globs = vec![
            CargoGlob::parse("*/application").unwrap(),
            CargoGlob::parse("extras/*").unwrap(),
            CargoGlob::parse("notes/*").unwrap(),
            CargoGlob::parse("empty/*").unwrap(),
        ];
        let excludes = vec!["extras/disabled".to_string()];
        let exp = expand_workspace_member_globs(&ws, &globs, &excludes).unwrap();
        assert_eq!(
            exp.matched,
            vec![
                "app/application".to_string(),
                "target/application".to_string()
            ]
        );
        assert!(exp.missing_manifest_dirs.is_empty());
        assert_eq!(
            exp.raw_hits,
            vec![2, 1, 1, 0],
            "raw_hits must count matches BEFORE exclude and file filtering"
        );

        // Unbounded `**` MUST fail closed when hitting MAX_GLOB_DEPTH inside `target/debug`
        // rather than silently skipping `target`.
        let unbounded = vec![CargoGlob::parse("**").unwrap()];
        let err = expand_workspace_member_globs(&ws, &unbounded, &[]).unwrap_err();
        assert!(err.contains("maximum depth"), "{err}");

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn patch_cargo_workspace_preserves_standard_dep_table_comments_and_nested_tables() {
        let store = FsWorkspaceStore::new(std::env::temp_dir());
        let standard_table = r#"[workspace]
resolver = "3"
members = ["crates/app"]

[workspace.dependencies.hachi-observability]
git = "https://example.invalid/repo.git"
rev = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
# keep this comment above default-features
default-features = false

[workspace.dependencies.hachi-observability.audit]
ticket = "preserve-me"
"#;

        // 1. Reapplying the exact same spec leaves the standard table byte-for-byte untouched!
        let unchanged = store
            .patch_cargo_workspace_non_destructive(
                standard_table,
                &[],
                &[WorkspaceDepSpec::ExternalPinned {
                    name: "hachi-observability".into(),
                    version: None,
                    git: Some("https://example.invalid/repo.git".into()),
                    rev: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
                    default_features: false,
                }],
            )
            .unwrap();
        assert_eq!(
            unchanged, standard_table,
            "matching standard [workspace.dependencies.<pkg>] table must be untouched"
        );

        // 2. Updating git URL mutates the standard table IN PLACE without converting to inline
        //    and preserves comments + nested `.audit` subtable!
        let migrated = store
            .patch_cargo_workspace_non_destructive(
                standard_table,
                &[],
                &[WorkspaceDepSpec::ExternalPinned {
                    name: "hachi-observability".into(),
                    version: None,
                    git: Some("file:///mirror/hachi-observability".into()),
                    rev: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
                    default_features: false,
                }],
            )
            .unwrap();
        assert!(
            migrated.contains("[workspace.dependencies.hachi-observability]\n"),
            "must remain a standard table:\n{migrated}"
        );
        assert!(
            migrated.contains("git = \"file:///mirror/hachi-observability\""),
            "must update git URL in place:\n{migrated}"
        );
        assert!(
            migrated.contains("# keep this comment above default-features"),
            "comment must be preserved:\n{migrated}"
        );
        assert!(
            migrated.contains("[workspace.dependencies.hachi-observability.audit]")
                && migrated.contains("ticket = \"preserve-me\""),
            "nested audit subtable must be preserved:\n{migrated}"
        );
    }

    #[test]
    fn external_opt_in_workspace_member_discovers_and_promotes_order_independently() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for (label, ext_key, local_key, opt_in) in [
            ("opt-in-ext-first", "a-ext", "z-local", true),
            ("opt-in-local-first", "z-ext", "a-local", true),
            ("no-opt-in", "a-ext", "z-local", false),
        ] {
            let repo = std::env::temp_dir().join(format!(
                "hachi-optin-member-{label}-{}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(repo.join("sdk/crates/app")).unwrap();
            std::fs::create_dir_all(repo.join("sdk/crates/z-local")).unwrap();
            std::fs::create_dir_all(repo.join("vendor/ext")).unwrap();
            std::fs::create_dir_all(repo.join("tools")).unwrap();

            std::fs::write(
                repo.join("sdk/Cargo.toml"),
                "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n",
            )
            .unwrap();
            std::fs::write(
                repo.join("sdk/crates/app/Cargo.toml"),
                format!(
                    "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\n{ext_key} = {{ path = \"../../../vendor/ext\" }}\n{local_key} = {{ path = \"../z-local\" }}\n"
                ),
            )
            .unwrap();
            std::fs::write(
                repo.join("vendor/ext/Cargo.toml"),
                "[package]\nname = \"ext\"\nversion = \"0.1.0\"\n\n[dependencies]\ntools = { path = \"../../tools\" }\n",
            )
            .unwrap();
            std::fs::write(
                repo.join("sdk/crates/z-local/Cargo.toml"),
                "[package]\nname = \"z-local\"\nversion = \"0.1.0\"\n\n[dev-dependencies]\ntools = { path = \"../../../tools\" }\n",
            )
            .unwrap();
            let ws_line = if opt_in {
                "workspace = \"../sdk\"\n"
            } else {
                ""
            };
            std::fs::write(
                repo.join("tools/Cargo.toml"),
                format!(
                    "[package]\nname = \"tools\"\nversion = \"0.1.0\"\n{ws_line}\n[dependencies]\ntracing = \"0.1\"\n"
                ),
            )
            .unwrap();

            let store = FsWorkspaceStore::new(&repo);
            let snap = store.inspect_workspace_wiring("sdk").unwrap();
            assert!(
                snap.malformed_manifests.is_empty(),
                "{label}: unexpected malformed_manifests: {:?}",
                snap.malformed_manifests
            );
            if opt_in {
                assert!(
                    snap.workspace_members.iter().any(|m| m == "../tools"),
                    "{label}: outside opt-in crate MUST be discovered as member '../tools': {:?}",
                    snap.workspace_members
                );
                assert!(
                    snap.crate_dep_edges
                        .get("../tools")
                        .is_some_and(|edges| edges.iter().any(|e| e.key == "tracing")),
                    "{label}: promoted ../tools must expose tracing edge"
                );
                assert!(
                    !snap.path_dep_crates.contains_key("tools"),
                    "{label}: promoted tools must leave path_dep_crates"
                );
            } else {
                assert!(
                    !snap.workspace_members.iter().any(|m| m == "../tools"),
                    "{label}: outside crate without workspace='../sdk' MUST remain non-member: {:?}",
                    snap.workspace_members
                );
                assert!(
                    snap.path_dep_crates.contains_key("tools"),
                    "{label}: outside non-member tools must remain in path_dep_crates"
                );
            }

            let _ = std::fs::remove_dir_all(&repo);
        }
    }

    #[test]
    fn owners_registry_rejects_non_string_known_fields_and_captures_notice_sha256() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo = std::env::temp_dir().join(format!(
            "hachi-owners-nonstring-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(repo.join("sdk")).unwrap();
        std::fs::write(
            repo.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n",
        )
        .unwrap();
        std::fs::write(
            repo.join("sdk/dependency-owners.toml"),
            "[owners.observability-infrastructure]\ncrate_path = \"crates/shared/observability/infrastructure\"\npackage = \"shared-observability-infrastructure\"\nblock_id = 123\nmode = true\nnotice_sha256 = []\nowns_external = [\"hachi-observability\"]\n",
        )
        .unwrap();

        let store = FsWorkspaceStore::new(&repo);
        let snap = store.inspect_workspace_wiring("sdk").unwrap();
        assert!(
            snap.malformed_manifests
                .iter()
                .any(|m| m.contains("block_id")),
            "non-string block_id must fail closed: {:?}",
            snap.malformed_manifests
        );
        assert!(
            snap.malformed_manifests.iter().any(|m| m.contains("mode")),
            "non-string mode must fail closed: {:?}",
            snap.malformed_manifests
        );
        assert!(
            snap.malformed_manifests
                .iter()
                .any(|m| m.contains("notice_sha256")),
            "non-string notice_sha256 must fail closed: {:?}",
            snap.malformed_manifests
        );

        let _ = std::fs::remove_dir_all(&repo);
    }
}
