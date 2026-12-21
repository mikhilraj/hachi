//! Read-only consumer workspace scanner, non-destructive `toml_edit` patchers, and wiring inspector.

use crate::catalog_fs::read_dir_string_optional;
use crate::kernel_syntax::{BoundedSourceRead, extract_canonical_kernel_api};
use blocks_application::glob::{
    CargoGlob, contains_glob_meta, is_excluded_path_with_literals, normalize_workspace_exclude,
    path_starts_with_rel,
};
use blocks_application::install::LOCK_REL_PATH;
use blocks_application::ports::{
    AncestorWorkspaceObserved, CARGO_INHERITABLE_PACKAGE_FIELDS, CrateDepEdgeSpec, CrateDepKind,
    CrateDepObserved, CratePackageObserved, KernelCrateApi, KernelManifestObserved,
    LocalCrateObserved, OwnerEntryObserved, OwnerEntrySpec, PhysicalPathKey, WorkspaceDepObserved,
    WorkspaceDepSpec, WorkspacePackageFields, WorkspaceStore, WorkspaceWiringSnapshot,
};
use blocks_domain::model::{
    BlocksLock, CatalogSourceKind, InstallMode, LocalOwner, LockedBlock, LockedFile, UpdatePolicy,
    WorkspaceLocalView, join_workspace_rel_path, managed_crate_paths_overlap_normalized,
    normalize_repo_rel_path, normalize_workspace_root,
};
use shared_digest_infrastructure::sha256_hex;
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::Dir;
use shared_serialization_infrastructure::{serde, toml, toml_edit};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

const MAX_GLOB_DEPTH: usize = 32;
const MAX_GLOB_WALK_DIRS: usize = 4_096;
const MAX_GLOB_ENTRIES: usize = 16_384;
const MAX_IMPLICIT_MEMBERS: usize = 4_096;
const MAX_TOTAL_MANIFEST_VISITS: usize = 4_096;
const MAX_PATH_DEP_DEPTH: usize = 64;
const MAX_WORKSPACE_DIAGNOSTICS: usize = 64;
const MAX_WORKSPACE_DIAGNOSTIC_BYTES: usize = 16 * 1024;
const MAX_SINGLE_WORKSPACE_DIAG_BYTES: usize = 512;
const WORKSPACE_DIAG_NOTICE_RESERVE: usize = 96;
const WORKSPACE_DIAG_BODY_BUDGET: usize =
    MAX_WORKSPACE_DIAGNOSTIC_BYTES - WORKSPACE_DIAG_NOTICE_RESERVE;

fn truncate_diag_utf8(msg: &str, max_bytes: usize) -> Cow<'_, str> {
    if msg.len() <= max_bytes {
        return Cow::Borrowed(msg);
    }
    if max_bytes <= 3 {
        let mut end = max_bytes;
        while end > 0 && !msg.is_char_boundary(end) {
            end -= 1;
        }
        return Cow::Borrowed(&msg[..end]);
    }
    let mut end = max_bytes - 3;
    while end > 0 && !msg.is_char_boundary(end) {
        end -= 1;
    }
    Cow::Owned(format!("{}...", &msg[..end]))
}

/// Deduplicated, count- and byte-bounded collector for malformed workspace diagnostics.
///
/// Retains at most `MAX_WORKSPACE_DIAGNOSTICS` unique diagnostics within `16 KiB` total,
/// recording an exact `"additional malformed workspace diagnostics omitted: N"` summary
/// whenever duplicates or over-cap diagnostics are omitted.
#[derive(Debug, Default)]
struct MalformedDiagnostics {
    items: Vec<String>,
    seen: BTreeSet<String>,
    used_bytes: usize,
    omitted: usize,
}

impl MalformedDiagnostics {
    fn push_str(&mut self, raw: &str) {
        let bounded = truncate_diag_utf8(raw, MAX_SINGLE_WORKSPACE_DIAG_BYTES);
        if self.seen.contains(bounded.as_ref()) {
            self.omitted = self.omitted.saturating_add(1);
            return;
        }
        if self.items.len() >= MAX_WORKSPACE_DIAGNOSTICS
            || self.used_bytes.saturating_add(bounded.len()) > WORKSPACE_DIAG_BODY_BUDGET
        {
            self.omitted = self.omitted.saturating_add(1);
            return;
        }
        let owned = bounded.into_owned();
        self.used_bytes = self.used_bytes.saturating_add(owned.len());
        self.seen.insert(owned.clone());
        self.items.push(owned);
    }

    fn push(&mut self, msg: String) {
        self.push_str(&msg);
    }

    /// Always records a high-priority hard-stop notice (e.g. global visit cap exceeded),
    /// evicting the last normal diagnostic if the list or byte budget is already full while
    /// keeping the omitted count exact and aggregate size strictly within budget.
    fn push_priority(&mut self, msg: String) {
        let bounded = truncate_diag_utf8(&msg, MAX_SINGLE_WORKSPACE_DIAG_BYTES);
        if self.seen.contains(bounded.as_ref()) {
            self.omitted = self.omitted.saturating_add(1);
            return;
        }
        let owned = bounded.into_owned();
        while !self.items.is_empty()
            && (self.items.len() >= MAX_WORKSPACE_DIAGNOSTICS
                || self.used_bytes.saturating_add(owned.len()) > WORKSPACE_DIAG_BODY_BUDGET)
        {
            if let Some(evicted) = self.items.pop() {
                self.used_bytes = self.used_bytes.saturating_sub(evicted.len());
                self.seen.remove(&evicted);
                self.omitted = self.omitted.saturating_add(1);
            }
        }
        self.used_bytes = self.used_bytes.saturating_add(owned.len());
        self.seen.insert(owned.clone());
        self.items.push(owned);
    }

    fn extend<I: IntoIterator<Item = String>>(&mut self, iter: I) {
        for msg in iter {
            self.push(msg);
        }
    }

    fn is_empty(&self) -> bool {
        self.items.is_empty() && self.omitted == 0
    }

    fn into_vec(mut self) -> Vec<String> {
        if self.omitted > 0 {
            self.items.push(format!(
                "additional malformed workspace diagnostics omitted: {}",
                self.omitted
            ));
        }
        self.items
    }
}

#[derive(Debug)]
struct VisitBudget {
    attempted: usize,
    cap: usize,
    cap_reported: bool,
}

impl VisitBudget {
    fn new(cap: usize) -> Self {
        Self {
            attempted: 0,
            cap,
            cap_reported: false,
        }
    }

    fn try_claim(&mut self, ws_cargo_rel: &str, malformed: &mut MalformedDiagnostics) -> bool {
        if self.attempted >= self.cap {
            if !self.cap_reported {
                self.cap_reported = true;
                let path_preview = truncate_diag_utf8(ws_cargo_rel, 256);
                malformed.push_priority(format!(
                    "workspace manifest visit limit ({}) exceeded while inspecting '{path_preview}'",
                    self.cap
                ));
            }
            return false;
        }
        self.attempted += 1;
        true
    }
}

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
    symlink_conflicts: Vec<String>,
    raw_hits: Vec<usize>,
}

#[derive(Debug)]
struct DefaultMembersGlobExpansion {
    matched_dir_first_glob: BTreeMap<String, usize>,
    matched_dirs_overflow: usize,
    symlink_conflicts: Vec<String>,
    raw_hits: Vec<usize>,
}

const MAX_ANCESTOR_UNPARSED_PATTERNS: usize = 16;
const MAX_ANCESTOR_PATTERN_TOKEN_BYTES: usize = 128;
const MAX_SYMLINK_HOPS: usize = 32;
const MAX_AUTO_TARGET_SCAN_ENTRIES: usize = 1_024;

struct ExternalWorkspaceData {
    excludes: Vec<String>,
    literal_members: Vec<String>,
    member_globs: Vec<CargoGlob>,
    member_glob_raws: Vec<String>,
    default_member_literals: Vec<String>,
    default_member_globs: Vec<CargoGlob>,
    default_member_glob_raws: Vec<String>,
    unparsed_member_patterns: Vec<String>,
    unparsed_member_patterns_omitted: usize,
    unparsed_default_member_patterns: Vec<String>,
    unparsed_default_member_patterns_omitted: usize,
    workspace_package: WorkspacePackageFields,
    has_workspace_lints: bool,
    deps: BTreeMap<String, WorkspaceDepObserved>,
}

enum ExternalWorkspaceCacheEntry {
    Missing,
    NotWorkspace,
    Invalid(String),
    Workspace(Box<ExternalWorkspaceData>),
}

enum PackageSection<'a> {
    None,
    Valid(&'a toml::Table),
    DuplicateBoth,
    NotTable(&'static str),
}

fn manifest_package_section(table: &toml::Table) -> PackageSection<'_> {
    let has_pkg = table.contains_key("package");
    let has_proj = table.contains_key("project");
    if has_pkg && has_proj {
        return PackageSection::DuplicateBoth;
    }
    if let Some(v) = table.get("package") {
        return match v.as_table() {
            Some(t) => PackageSection::Valid(t),
            None => PackageSection::NotTable("package"),
        };
    }
    if let Some(v) = table.get("project") {
        return match v.as_table() {
            Some(t) => PackageSection::Valid(t),
            None => PackageSection::NotTable("project"),
        };
    }
    PackageSection::None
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
        // Read workspace dependency aliases and path keys without blindly trusting a
        // `shared-kernel-domain` key. Supports both `[workspace.dependencies]` tables and
        // inline `[workspace] dependencies = {}`.
        let ws_cargo_path = ws_dir.join("Cargo.toml");
        let mut ws_aliases: BTreeMap<String, String> = BTreeMap::new();
        let mut ws_path_keys: BTreeSet<String> = BTreeSet::new();
        if let Ok(raw) = fs::read_to_string(&ws_cargo_path)
            && let Ok(doc) = raw.parse::<toml_edit::DocumentMut>()
            && let Some(deps) = doc
                .get("workspace")
                .and_then(|w| w.get("dependencies"))
                .and_then(|d| d.as_table_like())
        {
            for (key, item) in deps.iter() {
                if let Some(tbl) = item.as_table_like() {
                    if let Some(pkg) = tbl.get("package").and_then(|v| v.as_str()) {
                        ws_aliases.insert(key.to_string(), pkg.to_string());
                    }
                    if tbl.contains_key("path") {
                        ws_path_keys.insert(key.to_string());
                    }
                }
            }
        }

        // Read declared owners strictly from `<ws_root>/dependency-owners.toml` if present
        // using the shared owner-entry parser (supporting managed `[owners.<key>]` tables,
        // legacy table `external` fields, and legacy string-array `key = ["crate"]` entries).
        let mut recorded_external: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let owners_path = ws_dir.join("dependency-owners.toml");
        if let Ok(raw) = fs::read_to_string(&owners_path)
            && let Ok(table) = raw.parse::<toml::Table>()
        {
            let mut ignored_malformed = MalformedDiagnostics::default();
            let parsed_owners =
                parse_owners_table(&table, "dependency-owners.toml", &mut ignored_malformed);
            for (k, entry) in parsed_owners {
                let cpath = entry.crate_path.unwrap_or_else(|| {
                    // Support SDK rulebook key form `shared-<cap>-<layer>` when `crate_path` is omitted.
                    k.strip_prefix("shared-")
                        .and_then(|rest| rest.rsplit_once('-'))
                        .map(|(cap, layer)| format!("crates/shared/{cap}/{layer}"))
                        .unwrap_or_default()
                });
                let mut exts: BTreeSet<String> = BTreeSet::new();
                for item in entry
                    .owns_external
                    .iter()
                    .chain(entry.legacy_external.iter())
                {
                    exts.insert(item.replace('_', "-"));
                }
                if !cpath.is_empty() {
                    recorded_external.entry(cpath).or_default().extend(exts);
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
                let (pkg_name, crate_ext) =
                    inspect_crate_manifest(&manifest_path, &ws_aliases, &ws_path_keys);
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

    #[allow(clippy::too_many_arguments)]
    fn load_workspace_manifest_cached<'a>(
        &self,
        ws_norm_dir: &str,
        ws_cargo_rel: &str,
        visit_budget: &mut VisitBudget,
        malformed: &mut MalformedDiagnostics,
        inspected_digests: &mut BTreeMap<String, String>,
        cache: &'a mut BTreeMap<String, ExternalWorkspaceCacheEntry>,
    ) -> Result<&'a ExternalWorkspaceCacheEntry> {
        if !cache.contains_key(ws_norm_dir) {
            if !visit_budget.try_claim(ws_cargo_rel, malformed) {
                let raw_path = format!("{ws_norm_dir}/Cargo.toml");
                let path_preview = truncate_diag_utf8(&raw_path, 256);
                cache.insert(
                    ws_norm_dir.to_string(),
                    ExternalWorkspaceCacheEntry::Invalid(format!(
                        "workspace manifest visit limit ({}) exceeded while inspecting '{path_preview}'",
                        visit_budget.cap
                    )),
                );
                return Ok(cache.get(ws_norm_dir).expect("inserted above"));
            }
            let cargo_rel = if ws_norm_dir.is_empty() {
                "Cargo.toml".to_string()
            } else {
                format!("{ws_norm_dir}/Cargo.toml")
            };
            let entry = match self.read_file(&cargo_rel)? {
                None => ExternalWorkspaceCacheEntry::Missing,
                Some(raw) => {
                    inspected_digests.insert(
                        normalize_repo_rel_path(&cargo_rel),
                        sha256_hex(raw.as_bytes()),
                    );
                    match raw.parse::<toml::Table>() {
                        Err(err) => {
                            ExternalWorkspaceCacheEntry::Invalid(format!("{cargo_rel}: {err}"))
                        }
                        Ok(table) => match table.get("workspace") {
                            None => ExternalWorkspaceCacheEntry::NotWorkspace,
                            Some(ws_val) => match ws_val.as_table() {
                                None => ExternalWorkspaceCacheEntry::Invalid(format!(
                                    "{cargo_rel}: [workspace] is not a TOML table"
                                )),
                                Some(ws) => {
                                    let mut excludes = Vec::new();
                                    if let Some(arr) =
                                        ws.get("exclude").and_then(toml::Value::as_array)
                                    {
                                        for item in arr {
                                            if let Some(s) = item.as_str()
                                                && let Ok(norm) = normalize_workspace_exclude(s)
                                            {
                                                excludes.push(norm);
                                            }
                                        }
                                    }
                                    let mut literal_members = Vec::new();
                                    let mut member_globs = Vec::new();
                                    let mut member_glob_raws = Vec::new();
                                    let mut unparsed_member_patterns = Vec::new();
                                    let mut unparsed_member_seen: BTreeSet<String> =
                                        BTreeSet::new();
                                    let mut unparsed_member_patterns_omitted = 0usize;
                                    let mut push_unparsed_member = |raw: &str| {
                                        let tok = truncate_diag_utf8(
                                            raw,
                                            MAX_ANCESTOR_PATTERN_TOKEN_BYTES,
                                        )
                                        .into_owned();
                                        if !unparsed_member_seen.insert(tok.clone()) {
                                            unparsed_member_patterns_omitted =
                                                unparsed_member_patterns_omitted.saturating_add(1);
                                            return;
                                        }
                                        if unparsed_member_patterns.len()
                                            < MAX_ANCESTOR_UNPARSED_PATTERNS
                                        {
                                            unparsed_member_patterns.push(tok);
                                        } else {
                                            unparsed_member_patterns_omitted =
                                                unparsed_member_patterns_omitted.saturating_add(1);
                                        }
                                    };
                                    if let Some(members_val) = ws.get("members") {
                                        match members_val.as_array() {
                                            Some(arr) => {
                                                for item in arr {
                                                    match item.as_str() {
                                                        Some(s) => {
                                                            if contains_glob_meta(s) {
                                                                match CargoGlob::parse(s) {
                                                                    Ok(parsed) => {
                                                                        member_globs.push(parsed);
                                                                        member_glob_raws
                                                                            .push(s.to_string());
                                                                    }
                                                                    Err(_) => {
                                                                        push_unparsed_member(s);
                                                                    }
                                                                }
                                                            } else {
                                                                match normalize_workspace_member_literal(
                                                                s,
                                                            ) {
                                                                Ok(norm) => {
                                                                    literal_members.push(norm);
                                                                }
                                                                Err(_) => {
                                                                    push_unparsed_member(s);
                                                                }
                                                            }
                                                            }
                                                        }
                                                        None => {
                                                            push_unparsed_member("<non-string>");
                                                        }
                                                    }
                                                }
                                            }
                                            None => {
                                                push_unparsed_member("<non-array members>");
                                            }
                                        }
                                    }
                                    let mut default_member_literals = Vec::new();
                                    let mut default_member_globs = Vec::new();
                                    let mut default_member_glob_raws = Vec::new();
                                    let mut unparsed_default_member_patterns = Vec::new();
                                    let mut unparsed_default_seen: BTreeSet<String> =
                                        BTreeSet::new();
                                    let mut unparsed_default_member_patterns_omitted = 0usize;
                                    let mut push_unparsed_default = |raw: &str| {
                                        let tok = truncate_diag_utf8(
                                            raw,
                                            MAX_ANCESTOR_PATTERN_TOKEN_BYTES,
                                        )
                                        .into_owned();
                                        if !unparsed_default_seen.insert(tok.clone()) {
                                            unparsed_default_member_patterns_omitted =
                                                unparsed_default_member_patterns_omitted
                                                    .saturating_add(1);
                                            return;
                                        }
                                        if unparsed_default_member_patterns.len()
                                            < MAX_ANCESTOR_UNPARSED_PATTERNS
                                        {
                                            unparsed_default_member_patterns.push(tok);
                                        } else {
                                            unparsed_default_member_patterns_omitted =
                                                unparsed_default_member_patterns_omitted
                                                    .saturating_add(1);
                                        }
                                    };
                                    if let Some(def_val) = ws.get("default-members") {
                                        match def_val.as_array() {
                                            Some(arr) => {
                                                for item in arr {
                                                    match item.as_str() {
                                                        Some(s) => {
                                                            if contains_glob_meta(s) {
                                                                match CargoGlob::parse(s) {
                                                                    Ok(parsed) => {
                                                                        default_member_globs
                                                                            .push(parsed);
                                                                        default_member_glob_raws
                                                                            .push(s.to_string());
                                                                    }
                                                                    Err(_) => {
                                                                        push_unparsed_default(s);
                                                                    }
                                                                }
                                                            } else {
                                                                match normalize_workspace_member_literal(
                                                                s,
                                                            ) {
                                                                Ok(norm) => {
                                                                    default_member_literals
                                                                        .push(norm);
                                                                }
                                                                Err(_) => {
                                                                    push_unparsed_default(s);
                                                                }
                                                            }
                                                            }
                                                        }
                                                        None => {
                                                            push_unparsed_default("<non-string>");
                                                        }
                                                    }
                                                }
                                            }
                                            None => {
                                                push_unparsed_default(
                                                    "<non-array default-members>",
                                                );
                                            }
                                        }
                                    }
                                    let workspace_package = ws
                                        .get("package")
                                        .and_then(toml::Value::as_table)
                                        .map(parse_workspace_package_fields)
                                        .unwrap_or_default();
                                    let has_workspace_lints =
                                        ws.get("lints").is_some_and(toml::Value::is_table);
                                    let mut deps = BTreeMap::new();
                                    if let Some(ws_deps) =
                                        ws.get("dependencies").and_then(toml::Value::as_table)
                                    {
                                        for (k, v) in ws_deps {
                                            deps.insert(k.clone(), parse_workspace_dep_observed(v));
                                        }
                                    }
                                    ExternalWorkspaceCacheEntry::Workspace(Box::new(
                                        ExternalWorkspaceData {
                                            excludes,
                                            literal_members,
                                            member_globs,
                                            member_glob_raws,
                                            default_member_literals,
                                            default_member_globs,
                                            default_member_glob_raws,
                                            unparsed_member_patterns,
                                            unparsed_member_patterns_omitted,
                                            unparsed_default_member_patterns,
                                            unparsed_default_member_patterns_omitted,
                                            workspace_package,
                                            has_workspace_lints,
                                            deps,
                                        },
                                    ))
                                }
                            },
                        },
                    }
                }
            };
            cache.insert(ws_norm_dir.to_string(), entry);
        }
        Ok(cache.get(ws_norm_dir).expect("inserted above"))
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_enclosing_external_workspace(
        &self,
        src_dir: &str,
        pkg_workspace: Option<&str>,
        has_self_workspace: bool,
        ws_cargo_rel: &str,
        visit_budget: &mut VisitBudget,
        malformed: &mut MalformedDiagnostics,
        inspected_digests: &mut BTreeMap<String, String>,
        cache: &mut BTreeMap<String, ExternalWorkspaceCacheEntry>,
    ) -> Result<std::result::Result<String, String>> {
        if has_self_workspace {
            match self.load_workspace_manifest_cached(
                src_dir,
                ws_cargo_rel,
                visit_budget,
                malformed,
                inspected_digests,
                cache,
            )? {
                ExternalWorkspaceCacheEntry::Workspace(_) => {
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
            return match self.load_workspace_manifest_cached(
                &target,
                ws_cargo_rel,
                visit_budget,
                malformed,
                inspected_digests,
                cache,
            )? {
                ExternalWorkspaceCacheEntry::Workspace(_) => Ok(Ok(target)),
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
        // enclosing workspace root (exact Cargo workspace discovery semantics, including
        // literal-member-overrides-exclude precedence).
        let mut cursor = src_dir;
        loop {
            let parent = match cursor.rsplit_once('/') {
                Some((p, _)) => p,
                None if !cursor.is_empty() => "",
                None => break,
            };
            match self.load_workspace_manifest_cached(
                parent,
                ws_cargo_rel,
                visit_budget,
                malformed,
                inspected_digests,
                cache,
            )? {
                ExternalWorkspaceCacheEntry::Missing
                | ExternalWorkspaceCacheEntry::NotWorkspace => {}
                ExternalWorkspaceCacheEntry::Invalid(err) => return Ok(Err(err.clone())),
                ExternalWorkspaceCacheEntry::Workspace(ws_data) => {
                    let parent_ws_root = if parent.is_empty() { "." } else { parent };
                    if let Some(rel_in_parent) = relative_to_workspace(parent_ws_root, src_dir)
                        && rel_in_parent != "."
                        && is_excluded_path_with_literals(
                            &rel_in_parent,
                            &ws_data.excludes,
                            &ws_data.literal_members,
                        )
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
        has_root_package: bool,
        norm_dir: &str,
        next_depth: usize,
        parent_is_ws_member: bool,
        excludes: &[String],
        literal_members: &[String],
        planned_norm_dirs: &BTreeSet<String>,
        visit_budget: &mut VisitBudget,
        discovered_members: &mut BTreeSet<String>,
        visited_repo_dirs: &mut BTreeMap<String, PathVisitState>,
        ext_ws_cache: &mut BTreeMap<String, ExternalWorkspaceCacheEntry>,
        worklist: &mut VecDeque<(PathWorkItem, usize)>,
        diag: &mut MalformedDiagnostics,
        snap: &mut WorkspaceWiringSnapshot,
    ) -> Result<()> {
        let ws_cargo_rel = join_workspace_rel_path(workspace_root, "Cargo.toml");
        let crate_cargo_rel = if norm_dir.is_empty() {
            "Cargo.toml".to_string()
        } else {
            format!("{norm_dir}/Cargo.toml")
        };

        if norm_dir == norm_ws_root {
            if !has_root_package {
                if visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed)
                    != Some(PathVisitState::Failed)
                {
                    diag.push(format!(
                        "{ws_cargo_rel}: local path dependency points to virtual workspace root '{ws_cargo_rel}' instead of a package manifest"
                    ));
                }
            } else {
                visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Member);
            }
            return Ok(());
        }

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
                    if rel_in_ws == "."
                        || is_excluded_path_with_literals(&rel_in_ws, excludes, literal_members)
                    {
                        return Ok(());
                    }
                    if is_nested_workspace {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        diag.push(format!(
                            "{crate_cargo_rel}: unexcluded nested [workspace] inside '{workspace_root}' (Cargo rejects multiple workspace roots unless excluded in [workspace].exclude)"
                        ));
                        return Ok(());
                    }
                    if has_wrong_workspace_for_member {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        diag.push(format!(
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
                    diag.push(format!(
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

        if !visit_budget.try_claim(&ws_cargo_rel, diag) {
            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
            return Ok(());
        }

        let table = match self.read_file(&crate_cargo_rel)? {
            Some(raw) => {
                snap.inspected_manifest_digests.insert(
                    normalize_repo_rel_path(&crate_cargo_rel),
                    sha256_hex(raw.as_bytes()),
                );
                match raw.parse::<toml::Table>() {
                    Ok(table) => table,
                    Err(err) => {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        diag.push(format!("{crate_cargo_rel}: {err}"));
                        return Ok(());
                    }
                }
            }
            None => {
                if planned_norm_dirs.contains(norm_dir) {
                    visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Member);
                    return Ok(());
                }
                visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                diag.push(format!(
                    "{crate_cargo_rel}: local path-dependency Cargo.toml not found"
                ));
                return Ok(());
            }
        };

        let is_nested_workspace = table.contains_key("workspace");
        let (has_package, mut package, edges, pkg_errors) =
            parse_crate_package_and_edges_checked(&table, &crate_cargo_rel);
        if has_package {
            let crate_dir = if norm_dir.is_empty() {
                self.repo_root.clone()
            } else {
                self.repo_root.join(norm_dir)
            };
            attach_crate_cargo_target_status(&crate_dir, &table, &mut package);
        }

        if !pkg_errors.is_empty() {
            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
            diag.extend(pkg_errors);
            return Ok(());
        }
        if !has_package {
            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
            if is_nested_workspace {
                diag.push(format!(
                    "{crate_cargo_rel}: local path dependency points to virtual workspace manifest instead of a package manifest"
                ));
            } else {
                diag.push(format!(
                    "{crate_cargo_rel}: local path-dependency manifest is missing [package] or [project]"
                ));
            }
            return Ok(());
        }
        if is_nested_workspace && package.workspace.is_some() {
            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
            diag.push(format!(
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
                    diag.push(format!(
                        "{crate_cargo_rel}: [package].workspace '{raw_ws}' escapes repository root"
                    ));
                    return Ok(());
                }
                Some(target_ws) if target_ws == norm_ws_root => {
                    opts_into_this_workspace = true;
                }
                Some(target_ws) => {
                    match self.load_workspace_manifest_cached(
                        &target_ws,
                        &ws_cargo_rel,
                        visit_budget,
                        diag,
                        &mut snap.inspected_manifest_digests,
                        ext_ws_cache,
                    )? {
                        ExternalWorkspaceCacheEntry::Workspace(_) => {
                            has_wrong_workspace_for_member = true;
                        }
                        ExternalWorkspaceCacheEntry::Missing => {
                            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                            diag.push(format!(
                                "{crate_cargo_rel}: [package].workspace '{raw_ws}' points to missing workspace manifest"
                            ));
                            return Ok(());
                        }
                        ExternalWorkspaceCacheEntry::NotWorkspace => {
                            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                            diag.push(format!(
                                "{crate_cargo_rel}: [package].workspace '{raw_ws}' points to manifest without [workspace]"
                            ));
                            return Ok(());
                        }
                        ExternalWorkspaceCacheEntry::Invalid(err) => {
                            visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                            diag.push(format!(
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
                if !is_excluded_path_with_literals(&rel_in_ws, excludes, literal_members) {
                    if is_nested_workspace {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        diag.push(format!(
                            "{crate_cargo_rel}: unexcluded nested [workspace] inside '{workspace_root}' (Cargo rejects multiple workspace roots unless excluded in [workspace].exclude)"
                        ));
                        return Ok(());
                    }
                    if has_wrong_workspace_for_member {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        diag.push(format!(
                            "{crate_cargo_rel}: [package].workspace '{:?}' does not match enclosing workspace '{workspace_root}'",
                            package.workspace
                        ));
                        return Ok(());
                    }
                    if discovered_members.len() >= MAX_IMPLICIT_MEMBERS {
                        visited_repo_dirs.insert(norm_dir.to_string(), PathVisitState::Failed);
                        diag.push(format!(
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
                    diag.push(format!(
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
            diag.push(format!(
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
                enclosing_workspace_root: None,
                enclosing_workspace_package: None,
                enclosing_has_workspace_lints: false,
                enclosing_workspace_deps: BTreeMap::new(),
                enclosing_workspace_error: None,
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

    fn read_lock_with_raw(&self) -> Result<(BlocksLock, Option<String>)> {
        let Some(raw) = self.read_file(LOCK_REL_PATH)? else {
            return Ok((BlocksLock::new(), None));
        };
        let parsed: RawBlocksLock = toml::from_str(&raw)
            .map_err(|e| HachiError::InvalidManifest(format!("{LOCK_REL_PATH}: {e}")))?;
        Ok((parsed.into_domain()?, Some(raw)))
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

        // Validate the entire existing `[owners]` table through the exact same parser used by
        // workspace inspection so legacy string-array entries (`key = ["crate"]`) remain valid
        // untouched while malformed arrays/scalars fail closed identically everywhere.
        let parsed_table = base.parse::<toml::Table>().map_err(|e| {
            HachiError::InvalidManifest(format!("dependency-owners.toml parse error: {e}"))
        })?;
        let mut malformed = MalformedDiagnostics::default();
        let existing_owners =
            parse_owners_table(&parsed_table, "dependency-owners.toml", &mut malformed);
        if !malformed.is_empty() {
            return Err(HachiError::InvalidManifest(malformed.into_vec().join("; ")));
        }

        let mut doc = base.parse::<toml_edit::DocumentMut>().map_err(|e| {
            HachiError::InvalidManifest(format!("dependency-owners.toml parse error: {e}"))
        })?;
        if !doc.contains_key("owners") {
            doc["owners"] = toml_edit::Item::Table(toml_edit::Table::new());
        }
        let owners_table = doc["owners"].as_table_like_mut().ok_or_else(|| {
            HachiError::InvalidManifest("[owners] in dependency-owners.toml is not a table".into())
        })?;

        for entry in entries {
            // Never overwrite or convert an existing legacy string-array owner entry into a table.
            if existing_owners
                .get(entry.owner_key.as_str())
                .is_some_and(|obs| obs.is_legacy_array)
            {
                return Err(HachiError::InvalidManifest(format!(
                    "[owners.{}] is a legacy string-array entry; refusing to overwrite or convert it into a table",
                    entry.owner_key
                )));
            }

            // Merge non-destructively: preserve ANY existing user keys/comments inside `[owners.<key>]`!
            if !owners_table.contains_key(entry.owner_key.as_str()) {
                owners_table.insert(
                    entry.owner_key.as_str(),
                    toml_edit::Item::Table(toml_edit::Table::new()),
                );
            }
            let tbl = owners_table
                .get_mut(entry.owner_key.as_str())
                .and_then(|item| item.as_table_like_mut())
                .ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "[owners.{}] is not a TOML table",
                        entry.owner_key
                    ))
                })?;

            set_str_field_preserving_decor(tbl, "crate_path", &entry.crate_path);
            set_str_field_preserving_decor(tbl, "package", &entry.package_name);
            set_str_field_preserving_decor(tbl, "block_id", &entry.block_id);
            set_str_field_preserving_decor(tbl, "mode", &entry.mode);
            if let Some(notice) = &entry.notice_sha256 {
                set_str_field_preserving_decor(tbl, "notice_sha256", notice);
            } else {
                tbl.remove("notice_sha256");
            }

            // Preserve multiline `owns_external` comments verbatim whenever existing entries
            // already contain every required external crate without duplicates!
            let desired_sorted: BTreeSet<&str> =
                entry.owns_external.iter().map(String::as_str).collect();
            let existing_state = tbl
                .get("owns_external")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    let mut seen = BTreeSet::new();
                    let mut has_dups = false;
                    for item in arr.iter() {
                        if let Some(s) = item.as_str()
                            && !seen.insert(s.to_string())
                        {
                            has_dups = true;
                        }
                    }
                    let missing: Vec<&str> = desired_sorted
                        .iter()
                        .copied()
                        .filter(|d| !seen.contains(*d))
                        .collect();
                    (seen, has_dups, missing)
                });

            match existing_state {
                Some((_, false, missing)) if missing.is_empty() => {
                    // Existing `owns_external` already matches: leave untouched so per-item
                    // and trailing comments in multiline arrays survive verbatim.
                }
                Some((_, false, missing)) => {
                    if let Some(arr) = tbl.get_mut("owns_external").and_then(|v| v.as_array_mut()) {
                        for item in missing {
                            arr.push(item);
                        }
                    }
                }
                Some((mut seen, true, _)) => {
                    for d in desired_sorted {
                        seen.insert(d.to_string());
                    }
                    let mut ext_arr = toml_edit::Array::new();
                    for item in seen {
                        ext_arr.push(item.as_str());
                    }
                    tbl.insert("owns_external", toml_edit::value(ext_arr));
                }
                None => {
                    let mut ext_arr = toml_edit::Array::new();
                    for item in desired_sorted {
                        ext_arr.push(item);
                    }
                    tbl.insert("owns_external", toml_edit::value(ext_arr));
                }
            }
        }

        Ok(doc.to_string())
    }

    fn inspect_workspace_wiring(&self, workspace_root: &str) -> Result<WorkspaceWiringSnapshot> {
        self.inspect_workspace_wiring_with_planned_members(workspace_root, &[])
    }

    fn inspect_workspace_wiring_with_planned_members(
        &self,
        workspace_root: &str,
        planned_literal_members: &[String],
    ) -> Result<WorkspaceWiringSnapshot> {
        let norm_ws = normalize_workspace_root(workspace_root);
        let workspace_root = norm_ws.as_str();
        let mut snap = WorkspaceWiringSnapshot::default();
        let mut diag = MalformedDiagnostics::default();
        let mut raw_members: Vec<String> = Vec::new();
        let mut raw_default_members: Vec<String> = Vec::new();
        let mut raw_excludes: Vec<String> = Vec::new();
        let mut ws_cargo_exists = false;
        let mut ws_has_workspace = false;
        let mut has_root_package = false;
        let mut visit_budget = VisitBudget::new(MAX_TOTAL_MANIFEST_VISITS);

        let ws_cargo_rel = join_workspace_rel_path(workspace_root, "Cargo.toml");
        if visit_budget.try_claim(&ws_cargo_rel, &mut diag)
            && let Some(raw) = self.read_file(&ws_cargo_rel)?
        {
            ws_cargo_exists = true;
            snap.inspected_manifest_digests.insert(
                normalize_repo_rel_path(&ws_cargo_rel),
                sha256_hex(raw.as_bytes()),
            );
            snap.raw_workspace_cargo = Some(raw.clone());
            match raw.parse::<toml::Table>() {
                Ok(table) => {
                    if let Some(ws_val) = table.get("workspace") {
                        ws_has_workspace = true;
                        match ws_val.as_table() {
                            None => {
                                diag.push(format!(
                                    "{ws_cargo_rel}: [workspace] is not a TOML table"
                                ));
                            }
                            Some(ws) => {
                                if let Some(members_val) = ws.get("members") {
                                    match members_val.as_array() {
                                        Some(members) => {
                                            let non_str_msg = format!(
                                                "{ws_cargo_rel}: [workspace].members contains non-string entry"
                                            );
                                            for v in members {
                                                if let Some(s) = v.as_str() {
                                                    raw_members.push(s.to_string());
                                                } else {
                                                    diag.push_str(&non_str_msg);
                                                }
                                            }
                                        }
                                        None => {
                                            diag.push(format!(
                                                "{ws_cargo_rel}: [workspace].members is not a TOML array"
                                            ));
                                        }
                                    }
                                }
                                if let Some(default_members_val) = ws.get("default-members") {
                                    match default_members_val.as_array() {
                                        Some(default_members) => {
                                            let non_str_msg = format!(
                                                "{ws_cargo_rel}: [workspace].default-members contains non-string entry"
                                            );
                                            for v in default_members {
                                                if let Some(s) = v.as_str() {
                                                    raw_default_members.push(s.to_string());
                                                } else {
                                                    diag.push_str(&non_str_msg);
                                                }
                                            }
                                        }
                                        None => {
                                            diag.push(format!(
                                                "{ws_cargo_rel}: [workspace].default-members is not a TOML array"
                                            ));
                                        }
                                    }
                                }
                                if let Some(exclude_val) = ws.get("exclude") {
                                    match exclude_val.as_array() {
                                        Some(excludes) => {
                                            let non_str_msg = format!(
                                                "{ws_cargo_rel}: [workspace].exclude contains non-string entry"
                                            );
                                            for v in excludes {
                                                if let Some(s) = v.as_str() {
                                                    raw_excludes.push(s.to_string());
                                                } else {
                                                    diag.push_str(&non_str_msg);
                                                }
                                            }
                                        }
                                        None => {
                                            diag.push(format!(
                                                "{ws_cargo_rel}: [workspace].exclude is not a TOML array"
                                            ));
                                        }
                                    }
                                }
                                if let Some(pkg_val) = ws.get("package") {
                                    match pkg_val.as_table() {
                                        Some(pkg) => {
                                            snap.workspace_package =
                                                parse_workspace_package_fields(pkg);
                                        }
                                        None => {
                                            diag.push(format!(
                                                "{ws_cargo_rel}: [workspace.package] is not a TOML table"
                                            ));
                                        }
                                    }
                                }
                                if let Some(lints_val) = ws.get("lints") {
                                    if lints_val.is_table() {
                                        snap.has_workspace_lints = true;
                                    } else {
                                        diag.push(format!(
                                            "{ws_cargo_rel}: [workspace.lints] is not a TOML table"
                                        ));
                                    }
                                }
                                if let Some(deps) =
                                    ws.get("dependencies").and_then(toml::Value::as_table)
                                {
                                    for (k, v) in deps {
                                        snap.workspace_dep_keys
                                            .insert(k.clone(), parse_workspace_dep_observed(v));
                                    }
                                }
                            }
                        }
                    }

                    let (root_has_pkg, mut pkg, edges, pkg_errors) =
                        parse_crate_package_and_edges_checked(&table, &ws_cargo_rel);
                    diag.extend(pkg_errors);
                    if root_has_pkg {
                        has_root_package = true;
                        let root_dir = if workspace_root == "." {
                            self.repo_root.clone()
                        } else {
                            self.repo_root.join(workspace_root)
                        };
                        attach_crate_cargo_target_status(&root_dir, &table, &mut pkg);
                        let root_pkg_workspace = pkg.workspace.clone();
                        let root_inherits_workspace_pkg = !pkg.inherited_package_fields.is_empty()
                            || pkg.version_workspace
                            || pkg.edition_workspace
                            || pkg.rust_version_workspace
                            || pkg.license_workspace
                            || pkg.lints_workspace;
                        if ws_has_workspace && root_pkg_workspace.is_some() {
                            diag.push(format!(
                                "{ws_cargo_rel}: cannot configure both [workspace] and [package].workspace"
                            ));
                        } else if !ws_has_workspace
                            && let Some(raw_ws) = root_pkg_workspace.as_deref()
                        {
                            diag.push(format!(
                                "{ws_cargo_rel}: [package].workspace '{raw_ws}' binds this package to an enclosing workspace; refusing to convert it into a nested [workspace]"
                            ));
                        }
                        if !ws_has_workspace && root_inherits_workspace_pkg {
                            diag.push(format!(
                                "{ws_cargo_rel}: package inherits [workspace.package] fields while lacking a local [workspace] definition"
                            ));
                        }
                        if has_observed_package_fields(&pkg) {
                            snap.crate_packages.insert(".".to_string(), pkg);
                        }
                        snap.crate_dep_edges.insert(".".to_string(), edges);
                    }
                }
                Err(err) => {
                    diag.push(format!("{ws_cargo_rel}: {err}"));
                }
            }
        }

        let norm_ws_root = normalize_rel_join("", workspace_root).unwrap_or_default();
        let mut ext_ws_cache: BTreeMap<String, ExternalWorkspaceCacheEntry> = BTreeMap::new();

        // Check enclosing ancestor `Cargo.toml` manifests inside the repository root:
        // - If an ancestor `[workspace]` includes `workspace_root` (explicitly or via an
        //   unexcluded glob), adding or retaining a nested `[workspace]` breaks parent
        //   `cargo metadata` (`multiple workspace roots`) -> fail closed ALWAYS.
        // - If `workspace_root/Cargo.toml` lacks `[workspace]` and is NOT excluded by its
        //   nearest enclosing ancestor `[workspace]`, adding `[workspace]` would detach or
        //   break the enclosing parent workspace -> fail closed before writes!
        // - Record every enclosing ancestor `[workspace]` so callers can test planned and
        //   managed child directories/crates against ancestor `members` & `default-members`.
        if ws_cargo_exists && !norm_ws_root.is_empty() {
            let child_ws_phys = resolve_physical_path_key_under(&self.repo_root, workspace_root);
            let mut cursor = norm_ws_root.as_str();
            let mut found_nearest_enclosing_ws = false;
            loop {
                let parent = match cursor.rsplit_once('/') {
                    Some((p, _)) => p,
                    None if !cursor.is_empty() => "",
                    None => break,
                };
                match self.load_workspace_manifest_cached(
                    parent,
                    &ws_cargo_rel,
                    &mut visit_budget,
                    &mut diag,
                    &mut snap.inspected_manifest_digests,
                    &mut ext_ws_cache,
                )? {
                    ExternalWorkspaceCacheEntry::Missing
                    | ExternalWorkspaceCacheEntry::NotWorkspace => {}
                    ExternalWorkspaceCacheEntry::Invalid(err) => {
                        if !ws_has_workspace && !found_nearest_enclosing_ws {
                            diag.push(format!(
                                "{ws_cargo_rel}: enclosing ancestor workspace manifest is invalid: {err}"
                            ));
                            break;
                        }
                    }
                    ExternalWorkspaceCacheEntry::Workspace(ws_data) => {
                        let ExternalWorkspaceData {
                            excludes,
                            literal_members,
                            member_globs,
                            member_glob_raws,
                            default_member_literals,
                            default_member_globs,
                            default_member_glob_raws,
                            unparsed_member_patterns,
                            unparsed_member_patterns_omitted,
                            unparsed_default_member_patterns,
                            unparsed_default_member_patterns_omitted,
                            ..
                        } = ws_data.as_ref();
                        let anc_ws_root = if parent.is_empty() { "." } else { parent };
                        let anc_dir = if parent.is_empty() {
                            self.repo_root.clone()
                        } else {
                            self.repo_root.join(parent)
                        };
                        if let Some(rel_in_anc) = relative_to_workspace(anc_ws_root, &norm_ws_root)
                            && rel_in_anc != "."
                        {
                            let excluded_by_anc = is_excluded_path_with_literals(
                                &rel_in_anc,
                                excludes,
                                literal_members,
                            );
                            let explicitly_in_anc =
                                literal_members.iter().any(|m| m == &rel_in_anc);
                            let matched_by_anc_glob = !excluded_by_anc && {
                                let segs: Vec<&str> = rel_in_anc.split('/').collect();
                                member_globs.iter().any(|g| g.matches_entry(&segs, true))
                            };
                            if explicitly_in_anc || matched_by_anc_glob {
                                diag.push(format!(
                                    "{ws_cargo_rel}: workspace root '{workspace_root}' is a member of enclosing parent workspace '{anc_ws_root}' (Cargo rejects multiple workspace roots in the same workspace)"
                                ));
                            } else if !ws_has_workspace
                                && !found_nearest_enclosing_ws
                                && !excluded_by_anc
                            {
                                let anc_cargo = join_workspace_rel_path(anc_ws_root, "Cargo.toml");
                                diag.push(format!(
                                    "{ws_cargo_rel}: package '{workspace_root}' belongs to enclosing parent workspace '{anc_ws_root}' (not excluded in '{anc_cargo}'); refusing to create a conflicting nested [workspace]"
                                ));
                            }
                            let symlink_alias_conflicts = detect_ancestor_symlink_aliases(
                                &anc_dir,
                                workspace_root,
                                &child_ws_phys,
                                excluded_by_anc,
                                excludes,
                                literal_members,
                                member_globs,
                                default_member_literals,
                                default_member_globs,
                                &ws_cargo_rel,
                                &mut visit_budget,
                                &mut diag,
                            );
                            snap.ancestor_workspaces.push(AncestorWorkspaceObserved {
                                ancestor_root: anc_ws_root.to_string(),
                                child_rel_in_ancestor: rel_in_anc,
                                excludes: excludes.clone(),
                                literal_members: literal_members.clone(),
                                member_globs: member_glob_raws.clone(),
                                default_member_literals: default_member_literals.clone(),
                                default_member_globs: default_member_glob_raws.clone(),
                                unparsed_member_patterns: unparsed_member_patterns.clone(),
                                unparsed_member_patterns_omitted: *unparsed_member_patterns_omitted,
                                unparsed_default_member_patterns: unparsed_default_member_patterns
                                    .clone(),
                                unparsed_default_member_patterns_omitted:
                                    *unparsed_default_member_patterns_omitted,
                                symlink_alias_conflicts,
                            });
                        }
                        found_nearest_enclosing_ws = true;
                    }
                }
                if parent.is_empty() {
                    break;
                }
                cursor = parent;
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
                Err(err) => diag.push(format!(
                    "{ws_cargo_rel}: invalid [workspace].exclude entry '{pat}': {err}"
                )),
            }
        }

        // Expand literal AND glob `[workspace].members` deterministically while respecting
        // Cargo's exact literal-member-overrides-exclude precedence (fail closed on malformed
        // globs, missing members, matching symlinks, OR matched directories lacking `Cargo.toml`).
        let mut discovered_members: BTreeSet<String> = BTreeSet::new();
        let mut literal_members: Vec<String> = Vec::new();
        let mut member_globs: Vec<CargoGlob> = Vec::new();
        for entry in &raw_members {
            if contains_glob_meta(entry) {
                match CargoGlob::parse(entry) {
                    Ok(parsed) => {
                        snap.workspace_member_globs.push(entry.clone());
                        member_globs.push(parsed);
                    }
                    Err(err) => diag.push(format!(
                        "{ws_cargo_rel}: invalid [workspace].members glob '{entry}': {err}"
                    )),
                }
            } else {
                match normalize_workspace_member_literal(entry) {
                    Ok(norm) => {
                        literal_members.push(norm.clone());
                        if norm != "." {
                            discovered_members.insert(norm);
                        }
                    }
                    Err(err) => diag.push(format!(
                        "{ws_cargo_rel}: invalid [workspace].members entry '{entry}': {err}"
                    )),
                }
            }
        }

        // Overlay planned new literal members (when re-expanding subtrees un-excluded by install
        // preflight) while tracking which members are planned so missing `Cargo.toml` on the
        // planned member itself does not trigger a false error before writes.
        let mut planned_set: BTreeSet<String> = BTreeSet::new();
        let mut planned_norm_dirs: BTreeSet<String> = BTreeSet::new();
        for planned in planned_literal_members {
            if let Ok(norm) = normalize_workspace_member_literal(planned) {
                if !literal_members.iter().any(|m| m == &norm) {
                    literal_members.push(norm.clone());
                }
                if norm != "." {
                    planned_set.insert(norm.clone());
                    if let Some(norm_dir) = normalize_rel_join(workspace_root, &norm) {
                        planned_norm_dirs.insert(norm_dir);
                    }
                }
            }
        }
        snap.workspace_literal_members = literal_members.clone();

        // Parse & validate `[workspace].default-members` entries (literals & globs).
        let mut default_member_globs: Vec<CargoGlob> = Vec::new();
        for entry in &raw_default_members {
            if contains_glob_meta(entry) {
                match CargoGlob::parse(entry) {
                    Ok(parsed) => {
                        snap.workspace_default_member_globs.push(entry.clone());
                        default_member_globs.push(parsed);
                    }
                    Err(err) => diag.push(format!(
                        "{ws_cargo_rel}: invalid [workspace].default-members glob '{entry}': {err}"
                    )),
                }
            } else {
                match normalize_workspace_member_literal(entry) {
                    Ok(norm) => {
                        snap.workspace_default_member_literals.push(norm);
                    }
                    Err(err) => diag.push(format!(
                        "{ws_cargo_rel}: invalid [workspace].default-members entry '{entry}': {err}"
                    )),
                }
            }
        }

        let ws_dir = if workspace_root == "." {
            self.repo_root.clone()
        } else {
            self.repo_root.join(workspace_root)
        };

        // Explicitly refuse symlinks along any literal `[workspace].members` or
        // `[workspace].default-members` path fail-closed (Cargo enumerates symlinked members).
        if ws_dir.is_dir() {
            for lit in &literal_members {
                if lit != "."
                    && let Some(sym) = first_symlink_component_in_dir(&ws_dir, lit, true)
                {
                    diag.push(format!(
                        "{ws_cargo_rel}: unsupported symlink '{sym}' at [workspace].members entry '{lit}' (Cargo follows symlinks in workspace members, which Hachi refuses fail-closed)"
                    ));
                }
            }
            for lit in &snap.workspace_default_member_literals {
                if lit != "." {
                    if let Some(sym) = first_symlink_component_in_dir(&ws_dir, lit, true) {
                        diag.push(format!(
                            "{ws_cargo_rel}: unsupported symlink '{sym}' at [workspace].default-members entry '{lit}' (Cargo follows symlinks in default-members, which Hachi refuses fail-closed)"
                        ));
                    } else if let Ok(meta) = fs::symlink_metadata(ws_dir.join(lit)) {
                        snap.workspace_default_member_existing_literals
                            .insert(lit.clone(), meta.is_dir());
                    }
                }
            }
        }

        if !member_globs.is_empty() {
            match expand_workspace_member_globs(
                &ws_dir,
                &member_globs,
                &exclude_paths,
                &literal_members,
                &planned_set,
            ) {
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
                        diag.push(format!(
                            "{ws_cargo_rel}: [workspace].members glob matched directory '{missing_dir}' which has no Cargo.toml"
                        ));
                    }
                    for sym_path in expansion.symlink_conflicts {
                        diag.push(format!(
                            "{ws_cargo_rel}: unsupported symlink '{sym_path}' matching [workspace].members glob (Cargo follows symlinks in member globs, which Hachi refuses fail-closed)"
                        ));
                    }
                }
                Err(err) => diag.push(format!(
                    "{ws_cargo_rel}: failed to expand [workspace].members globs: {err}"
                )),
            }
        }

        if !default_member_globs.is_empty() {
            match expand_workspace_default_member_globs(
                &ws_dir,
                &default_member_globs,
                &member_globs,
                &exclude_paths,
                &literal_members,
            ) {
                Ok(expansion) => {
                    for (raw_pat, hits) in snap
                        .workspace_default_member_globs
                        .iter()
                        .zip(expansion.raw_hits.iter().copied())
                    {
                        snap.workspace_default_member_glob_raw_hits
                            .insert(raw_pat.clone(), hits);
                    }
                    for (dir_rel, glob_idx) in expansion.matched_dir_first_glob {
                        if let Some(raw_pat) = snap.workspace_default_member_globs.get(glob_idx) {
                            snap.workspace_default_member_matched_dirs
                                .insert(dir_rel, raw_pat.clone());
                        }
                    }
                    snap.workspace_default_member_matched_dirs_overflow =
                        expansion.matched_dirs_overflow;
                    for sym_path in expansion.symlink_conflicts {
                        diag.push(format!(
                            "{ws_cargo_rel}: unsupported symlink '{sym_path}' matching [workspace].default-members glob (Cargo follows symlinks in default-members globs, which Hachi refuses fail-closed)"
                        ));
                    }
                }
                Err(err) => diag.push(format!(
                    "{ws_cargo_rel}: failed to expand [workspace].default-members globs: {err}"
                )),
            }
        }

        // Parse every explicit and glob-expanded workspace member manifest and seed iterative
        // implicit local path-dependency workspace member discovery strictly from REAL members
        // (never promoting unused `[workspace.dependencies]` path entries). Track non-member vs
        // member visit states separately so crates reached first from external crates and later
        // from real members are promoted order-independently.
        let mut visited_repo_dirs: BTreeMap<String, PathVisitState> = BTreeMap::new();
        let mut worklist: VecDeque<(PathWorkItem, usize)> = VecDeque::new();
        if has_root_package {
            visited_repo_dirs.insert(norm_ws_root.clone(), PathVisitState::Member);
            worklist.push_back((PathWorkItem::WorkspaceMember(".".to_string()), 0));
        }

        let initial_members: Vec<String> = discovered_members.iter().cloned().collect();
        for member in initial_members {
            if !visit_budget.try_claim(&ws_cargo_rel, &mut diag) {
                break;
            }
            let member_norm_dir = normalize_rel_join(workspace_root, &member);
            if let Some(norm_dir) = &member_norm_dir {
                visited_repo_dirs.insert(norm_dir.clone(), PathVisitState::Member);
            }
            // Skip reading symlinked member manifests (already recorded in `diag` above;
            // `read_file` would otherwise return a raw `PathEscape` error).
            if first_symlink_component_in_dir(&ws_dir, &member, true).is_some() {
                continue;
            }
            let crate_cargo_rel =
                join_workspace_rel_path(workspace_root, &format!("{member}/Cargo.toml"));
            match self.read_file(&crate_cargo_rel)? {
                Some(raw) => {
                    snap.inspected_manifest_digests.insert(
                        normalize_repo_rel_path(&crate_cargo_rel),
                        sha256_hex(raw.as_bytes()),
                    );
                    match raw.parse::<toml::Table>() {
                        Ok(table) => {
                            let (member_has_pkg, mut pkg, edges, pkg_errors) =
                                parse_crate_package_and_edges_checked(&table, &crate_cargo_rel);
                            diag.extend(pkg_errors);
                            if member_has_pkg {
                                let member_dir = ws_dir.join(&member);
                                attach_crate_cargo_target_status(&member_dir, &table, &mut pkg);
                            }
                            if table.contains_key("workspace") {
                                diag.push(format!(
                                "{crate_cargo_rel}: unexcluded nested [workspace] inside '{workspace_root}' (Cargo rejects multiple workspace roots in the same workspace)"
                            ));
                            } else if !member_has_pkg {
                                diag.push(format!(
                                "{crate_cargo_rel}: workspace member manifest is missing [package] or [project]"
                            ));
                            }
                            if let Some(raw_ws) = pkg.workspace.as_deref() {
                                let resolved_ws = member_norm_dir
                                    .as_deref()
                                    .and_then(|dir| normalize_rel_join(dir, raw_ws));
                                if resolved_ws.as_deref() != Some(norm_ws_root.as_str()) {
                                    diag.push(format!(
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
                            diag.push(format!("{crate_cargo_rel}: {err}"));
                        }
                    }
                }
                None => {
                    if !planned_set.contains(&member) {
                        diag.push(format!(
                            "{crate_cargo_rel}: workspace member Cargo.toml not found"
                        ));
                    }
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
            if visit_budget.cap_reported {
                break;
            }
            if depth >= MAX_PATH_DEP_DEPTH {
                let label = match &item {
                    PathWorkItem::WorkspaceMember(m) => m.as_str(),
                    PathWorkItem::ExternalPathCrate(d) => d.as_str(),
                };
                diag.push(format!(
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
                            // Cargo ignores member-level `path` when `workspace = true` is set,
                            // resolving solely from `[workspace.dependencies.<key>]`.
                            if edge.workspace {
                                if let Some(ws_dep) = snap.workspace_dep_keys.get(&edge.key)
                                    && let Some(rel) = ws_dep.path.as_deref()
                                {
                                    match normalize_rel_join(workspace_root, rel) {
                                        Some(norm_dir) => candidate_dirs.push(norm_dir),
                                        None => diag.push(format!(
                                            "{ws_cargo_rel}: [workspace.dependencies].{} path '{rel}' escapes repository root",
                                            edge.key
                                        )),
                                    }
                                }
                            } else if let Some(rel) = edge.path.as_deref() {
                                match normalize_rel_join(&member_base, rel) {
                                    Some(norm_dir) => candidate_dirs.push(norm_dir),
                                    None => diag.push(format!(
                                        "{member_cargo}: local path dependency '{rel}' escapes repository root"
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
                    let mut all_inherited_ws_keys: BTreeSet<String> = BTreeSet::new();
                    let mut inherited_non_dev_ws_keys: Vec<String> = Vec::new();
                    let mut pkg_workspace: Option<String> = None;
                    let mut needs_pkg_ws_inherit = false;
                    if let Some(local) = snap.path_dep_crates.get(src_dir) {
                        pkg_workspace = local.package.workspace.clone();
                        needs_pkg_ws_inherit = !local.package.inherited_package_fields.is_empty()
                            || local.package.version_workspace
                            || local.package.edition_workspace
                            || local.package.rust_version_workspace
                            || local.package.license_workspace
                            || local.package.lints_workspace;
                        for edge in &local.edges {
                            // Cargo resolves `workspace = true` inheritance on ALL sections
                            // (including dev-dependencies) when parsing an external crate's
                            // manifest, while skipping dev-dependencies for transitive path
                            // crate traversal.
                            if edge.workspace {
                                all_inherited_ws_keys.insert(edge.key.clone());
                                if edge.kind != CrateDepKind::Dev {
                                    inherited_non_dev_ws_keys.push(edge.key.clone());
                                }
                            } else if edge.kind != CrateDepKind::Dev
                                && let Some(rel) = edge.path.as_deref()
                            {
                                match normalize_rel_join(src_dir, rel) {
                                    Some(norm_dir) => candidate_dirs.push(norm_dir),
                                    None => diag.push(format!(
                                        "{src_cargo}: local path dependency '{rel}' escapes repository root"
                                    )),
                                }
                            }
                        }
                    }
                    if !all_inherited_ws_keys.is_empty() || needs_pkg_ws_inherit {
                        match self.resolve_enclosing_external_workspace(
                            src_dir,
                            pkg_workspace.as_deref(),
                            has_self_workspace,
                            &ws_cargo_rel,
                            &mut visit_budget,
                            &mut diag,
                            &mut snap.inspected_manifest_digests,
                            &mut ext_ws_cache,
                        )? {
                            Err(reason) => {
                                diag.push(format!(
                                    "{src_cargo}: workspace inheritance failed: {reason}"
                                ));
                                if let Some(local) = snap.path_dep_crates.get_mut(src_dir) {
                                    local.enclosing_workspace_error = Some(reason);
                                }
                            }
                            Ok(ext_ws_root) => {
                                let ext_ws_cargo = if ext_ws_root.is_empty() {
                                    "Cargo.toml".to_string()
                                } else {
                                    format!("{ext_ws_root}/Cargo.toml")
                                };
                                let mut resolved_inherited: BTreeMap<String, String> =
                                    BTreeMap::new();
                                let mut enclosing_pkg: Option<WorkspacePackageFields> = None;
                                let mut enclosing_lints = false;
                                let mut enclosing_deps: BTreeMap<String, WorkspaceDepObserved> =
                                    BTreeMap::new();
                                if let Some(ExternalWorkspaceCacheEntry::Workspace(ws_data)) =
                                    ext_ws_cache.get(&ext_ws_root)
                                {
                                    enclosing_pkg = Some(ws_data.workspace_package.clone());
                                    enclosing_lints = ws_data.has_workspace_lints;
                                    let deps = &ws_data.deps;
                                    for key in &all_inherited_ws_keys {
                                        if let Some(ws_dep) = deps.get(key) {
                                            enclosing_deps.insert(key.clone(), ws_dep.clone());
                                        }
                                    }
                                    for key in inherited_non_dev_ws_keys {
                                        if let Some(ws_dep) = deps.get(&key)
                                            && let Some(rel) = ws_dep.path.as_deref()
                                        {
                                            match normalize_rel_join(&ext_ws_root, rel) {
                                                Some(norm_dir) => {
                                                    resolved_inherited
                                                        .insert(key, norm_dir.clone());
                                                    candidate_dirs.push(norm_dir);
                                                }
                                                None => {
                                                    diag.push(format!(
                                                        "{ext_ws_cargo}: [workspace.dependencies].{key} path '{rel}' escapes repository root"
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(local) = snap.path_dep_crates.get_mut(src_dir) {
                                    local.enclosing_workspace_root =
                                        Some(if ext_ws_root.is_empty() {
                                            ".".to_string()
                                        } else {
                                            ext_ws_root
                                        });
                                    local.enclosing_workspace_package = enclosing_pkg;
                                    local.enclosing_has_workspace_lints = enclosing_lints;
                                    local.enclosing_workspace_deps = enclosing_deps;
                                    local.inherited_path_targets.extend(resolved_inherited);
                                }
                            }
                        }
                    }
                    false
                }
            };
            for norm_dir in candidate_dirs {
                if visit_budget.cap_reported {
                    break;
                }
                self.visit_local_path_dep_target(
                    workspace_root,
                    &norm_ws_root,
                    has_root_package,
                    &norm_dir,
                    depth + 1,
                    parent_is_ws_member,
                    &exclude_paths,
                    &literal_members,
                    &planned_norm_dirs,
                    &mut visit_budget,
                    &mut discovered_members,
                    &mut visited_repo_dirs,
                    &mut ext_ws_cache,
                    &mut worklist,
                    &mut diag,
                    &mut snap,
                )?;
            }
        }

        snap.workspace_members = discovered_members.into_iter().collect();

        // Parse `<workspace_root>/dependency-owners.toml` strictly relative to `workspace_root`
        // via the shared owner-entry parser (accepting both managed `[owners.<key>]` tables and
        // valid legacy string-array entries, while failing closed on parse errors or malformed
        // arrays/scalars/fields).
        let owners_rel = join_workspace_rel_path(workspace_root, "dependency-owners.toml");
        if let Some(raw) = self.read_file(&owners_rel)? {
            snap.inspected_manifest_digests.insert(
                normalize_repo_rel_path(&owners_rel),
                sha256_hex(raw.as_bytes()),
            );
            snap.raw_owners_toml = Some(raw.clone());
            match raw.parse::<toml::Table>() {
                Ok(table) => {
                    snap.owner_entries = parse_owners_table(&table, &owners_rel, &mut diag);
                }
                Err(err) => {
                    diag.push(format!("{owners_rel}: {err}"));
                }
            }
        }

        snap.malformed_manifests = diag.into_vec();
        Ok(snap)
    }

    fn resolve_physical_path_key(&self, repo_rel_path: &str) -> Result<PhysicalPathKey> {
        Ok(resolve_physical_path_key_under(
            &self.repo_root,
            repo_rel_path,
        ))
    }

    fn inspect_canonical_kernel_manifest(&self) -> Result<Option<KernelManifestObserved>> {
        let rel = "contracts/crates/shared/kernel/domain/Cargo.toml";
        let Some(raw) = self.read_file(rel)? else {
            return Ok(None);
        };
        match raw.parse::<toml::Table>() {
            Ok(table) => {
                let (has_pkg, pkg, edges, pkg_errors) =
                    parse_crate_package_and_edges_checked(&table, rel);
                if !pkg_errors.is_empty() {
                    return Ok(Some(KernelManifestObserved {
                        parse_error: Some(pkg_errors.join("; ")),
                        ..Default::default()
                    }));
                }
                if !has_pkg {
                    return Ok(Some(KernelManifestObserved {
                        parse_error: Some(format!("{rel}: missing [package] or [project] table")),
                        ..Default::default()
                    }));
                }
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
        || pkg.invalid_rust_version
        || pkg.workspace.is_some()
        || pkg.version_workspace
        || pkg.edition_workspace
        || pkg.rust_version_workspace
        || pkg.license_workspace
        || !pkg.inherited_package_fields.is_empty()
        || !pkg.invalid_workspace_fields.is_empty()
        || pkg.lints_workspace
        || pkg.uses_deprecated_project_section
        || !pkg.deprecated_2024_dep_tables.is_empty()
        || !pkg.deprecated_2024_target_fields.is_empty()
        || !pkg.invalid_target_declarations.is_empty()
        || pkg.missing_cargo_target
        || !pkg.missing_explicit_targets.is_empty()
}

fn parse_workspace_package_fields(pkg: &toml::Table) -> WorkspacePackageFields {
    let (has_edition, edition, invalid_edition) = match pkg.get("edition") {
        None => (false, None, false),
        Some(toml::Value::String(s)) => (true, Some(s.clone()), false),
        Some(_) => (true, None, true),
    };
    let (has_rust_version, rust_version, invalid_rust_version) = match pkg.get("rust-version") {
        None => (false, None, false),
        Some(toml::Value::String(s)) => (true, Some(s.clone()), false),
        Some(_) => (true, None, true),
    };
    WorkspacePackageFields {
        has_version: pkg.contains_key("version"),
        has_edition,
        edition,
        invalid_edition,
        has_rust_version,
        rust_version,
        invalid_rust_version,
        has_license: pkg.contains_key("license"),
        defined_fields: pkg.keys().cloned().collect(),
    }
}

fn dir_has_auto_rs_target(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.take(MAX_AUTO_TARGET_SCAN_ENTRIES).flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if name.ends_with(".rs") && path.is_file() {
            return true;
        }
        if path.is_dir() && path.join("main.rs").is_file() {
            return true;
        }
    }
    false
}

/// Checks explicit and auto-discovered Cargo targets on disk (honoring `autolib`, `autobins`,
/// `autoexamples`, `autotests`, and `autobenches`) to match Cargo's exact target validation.
fn attach_crate_cargo_target_status(
    crate_dir: &Path,
    table: &toml::Table,
    pkg_obs: &mut CratePackageObserved,
) {
    let pkg_tbl = match manifest_package_section(table) {
        PackageSection::Valid(p) => p,
        _ => return,
    };
    let autolib = pkg_tbl
        .get("autolib")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    let autobins = pkg_tbl
        .get("autobins")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    let autoexamples = pkg_tbl
        .get("autoexamples")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    let autotests = pkg_tbl
        .get("autotests")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    let autobenches = pkg_tbl
        .get("autobenches")
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);

    let mut has_any_target = false;
    let mut missing_explicit = Vec::new();

    if let Some(lib_tbl) = table.get("lib").and_then(toml::Value::as_table) {
        if lib_tbl.get("path").and_then(toml::Value::as_str).is_some()
            || crate_dir.join("src/lib.rs").is_file()
        {
            has_any_target = true;
        } else {
            missing_explicit.push(
                "can't find library at `src/lib.rs` (add `src/lib.rs` or specify `[lib].path`)"
                    .to_string(),
            );
        }
    }

    if let Some(bins) = table.get("bin").and_then(toml::Value::as_array) {
        for bin_tbl in bins.iter().filter_map(toml::Value::as_table) {
            if bin_tbl.get("path").and_then(toml::Value::as_str).is_some() {
                has_any_target = true;
            } else if let Some(name) = bin_tbl.get("name").and_then(toml::Value::as_str) {
                let found = (pkg_obs.name.as_deref() == Some(name)
                    && crate_dir.join("src/main.rs").is_file())
                    || crate_dir.join(format!("src/bin/{name}.rs")).is_file()
                    || crate_dir.join(format!("src/bin/{name}/main.rs")).is_file();
                if found {
                    has_any_target = true;
                } else {
                    missing_explicit.push(format!(
                        "can't find `{name}` bin at `src/bin/{name}.rs` or `src/bin/{name}/main.rs`"
                    ));
                }
            }
        }
    }

    for (section, subdir) in [
        ("example", "examples"),
        ("test", "tests"),
        ("bench", "benches"),
    ] {
        if let Some(items) = table.get(section).and_then(toml::Value::as_array) {
            for item_tbl in items.iter().filter_map(toml::Value::as_table) {
                if item_tbl.get("path").and_then(toml::Value::as_str).is_some() {
                    has_any_target = true;
                } else if let Some(name) = item_tbl.get("name").and_then(toml::Value::as_str)
                    && (crate_dir.join(format!("{subdir}/{name}.rs")).is_file()
                        || crate_dir.join(format!("{subdir}/{name}/main.rs")).is_file())
                {
                    has_any_target = true;
                }
            }
        }
    }

    if !has_any_target && autolib && crate_dir.join("src/lib.rs").is_file() {
        has_any_target = true;
    }
    if !has_any_target
        && autobins
        && (crate_dir.join("src/main.rs").is_file()
            || dir_has_auto_rs_target(&crate_dir.join("src/bin")))
    {
        has_any_target = true;
    }
    if !has_any_target && autoexamples && dir_has_auto_rs_target(&crate_dir.join("examples")) {
        has_any_target = true;
    }
    if !has_any_target && autotests && dir_has_auto_rs_target(&crate_dir.join("tests")) {
        has_any_target = true;
    }
    if !has_any_target && autobenches && dir_has_auto_rs_target(&crate_dir.join("benches")) {
        has_any_target = true;
    }

    pkg_obs.missing_explicit_targets = missing_explicit;
    pkg_obs.missing_cargo_target = !has_any_target;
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
    if tbl.contains_key("default_features") {
        return false;
    }
    if !default_features {
        if tbl.get("default-features").and_then(|x| x.as_bool()) != Some(false) {
            return false;
        }
    } else if let Some(existing_df) = tbl.get("default-features")
        && existing_df.as_bool() != Some(true)
    {
        return false;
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
    // Keep `default-features` synchronized with the manifest in BOTH directions
    // (removing any legacy underscore spelling so both spellings are never emitted).
    tbl.remove("default_features");
    if !default_features {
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
    } else if tbl.get("default-features").and_then(|x| x.as_bool()) != Some(true) {
        tbl.remove("default-features");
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
    malformed: &mut MalformedDiagnostics,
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
            let uses_underscore_default_features = tbl.contains_key("default_features");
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
                uses_underscore_default_features,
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
    malformed: &mut MalformedDiagnostics,
) -> Vec<String> {
    match tbl.get(field) {
        None => Vec::new(),
        Some(toml::Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            let mut non_str_msg: Option<String> = None;
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push(s.to_string());
                } else {
                    let msg = non_str_msg.get_or_insert_with(|| {
                        format!(
                            "{owners_rel}: [owners.{owner_key}].{field} contains non-string entry"
                        )
                    });
                    malformed.push_str(msg);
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

/// Shared owner-entry parser used identically by `scan_workspace_root`,
/// `inspect_workspace_wiring`, and `patch_dependency_owners_non_destructive`:
/// - TOML array entries (`key = ["crate-a", "crate-b"]`) are valid iff EVERY item is a string,
///   populating `is_legacy_array = true` and `owns_external`.
/// - TOML table entries (`[owners.<key>]`) enforce strict string types for metadata fields and
///   string-array types for `owns_external` / `external`.
/// - Any malformed array item or scalar value fails closed via `malformed`.
fn parse_owners_table(
    table: &toml::Table,
    owners_rel: &str,
    malformed: &mut MalformedDiagnostics,
) -> BTreeMap<String, OwnerEntryObserved> {
    let mut parsed = BTreeMap::new();
    let Some(owners_val) = table.get("owners") else {
        return parsed;
    };
    let Some(owners) = owners_val.as_table() else {
        malformed.push(format!("{owners_rel}: [owners] must be a TOML table"));
        return parsed;
    };

    for (k, v) in owners {
        match v {
            toml::Value::Array(arr) => {
                let mut owns_external = Vec::with_capacity(arr.len());
                let mut array_valid = true;
                let mut non_str_msg: Option<String> = None;
                for item in arr {
                    if let Some(s) = item.as_str() {
                        owns_external.push(s.to_string());
                    } else {
                        array_valid = false;
                        let msg = non_str_msg.get_or_insert_with(|| {
                            format!("{owners_rel}: [owners.{k}] array contains non-string entry")
                        });
                        malformed.push_str(msg);
                    }
                }
                if array_valid {
                    parsed.insert(
                        k.clone(),
                        OwnerEntryObserved {
                            is_legacy_array: true,
                            owns_external,
                            ..Default::default()
                        },
                    );
                }
            }
            toml::Value::Table(tbl) => {
                let owns_external =
                    parse_string_list_field(tbl, "owns_external", owners_rel, k, malformed);
                let has_legacy_external_key = tbl.contains_key("external");
                let legacy_external =
                    parse_string_list_field(tbl, "external", owners_rel, k, malformed);
                let crate_path =
                    parse_opt_string_field(tbl, "crate_path", owners_rel, k, malformed);
                let package = parse_opt_string_field(tbl, "package", owners_rel, k, malformed);
                let block_id = parse_opt_string_field(tbl, "block_id", owners_rel, k, malformed);
                let mode = parse_opt_string_field(tbl, "mode", owners_rel, k, malformed);
                let notice_sha256 =
                    parse_opt_string_field(tbl, "notice_sha256", owners_rel, k, malformed);
                parsed.insert(
                    k.clone(),
                    OwnerEntryObserved {
                        is_legacy_array: false,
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
            _ => {
                malformed.push(format!(
                    "{owners_rel}: [owners.{k}] must be a TOML table or array of strings"
                ));
            }
        }
    }

    parsed
}

/// Resolves a repo-relative path to a symlink-resolved, mount-case-aware `PhysicalPathKey`
/// by canonicalizing its deepest existing ancestor, checking Unix `(dev, ino)` identity when
/// present, and case-folding when the underlying filesystem mount is case-insensitive.
fn resolve_physical_path_key_under(repo_root: &Path, repo_rel_path: &str) -> PhysicalPathKey {
    let norm = normalize_repo_rel_path(repo_rel_path);
    let target = if norm == "." {
        repo_root.to_path_buf()
    } else {
        repo_root.join(&norm)
    };

    let mut cur = target.as_path();
    let mut tail_rev: Vec<String> = Vec::new();
    let canon_anc = loop {
        match fs::canonicalize(cur) {
            Ok(canon) => break canon,
            Err(_) => {
                let Some(parent) = cur.parent() else {
                    break cur.to_path_buf();
                };
                if parent == cur {
                    break cur.to_path_buf();
                }
                if let Some(name) = cur.file_name() {
                    tail_rev.push(name.to_string_lossy().into_owned());
                }
                cur = parent;
            }
        }
    };

    let file_id = if tail_rev.is_empty() {
        unix_file_id(&canon_anc)
    } else {
        None
    };

    let case_insensitive = is_case_insensitive_mount(&canon_anc);
    let mut joined = canon_anc;
    for seg in tail_rev.into_iter().rev() {
        joined.push(seg);
    }

    let mut canonical_path = joined.to_string_lossy().replace('\\', "/");
    while canonical_path.len() > 1 && canonical_path.ends_with('/') {
        canonical_path.pop();
    }
    if case_insensitive {
        canonical_path = canonical_path.to_lowercase();
    }

    PhysicalPathKey {
        canonical_path,
        file_id,
    }
}

#[cfg(unix)]
fn unix_file_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn unix_file_id(_path: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn is_case_insensitive_mount(canon_path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    fn toggle_first_ascii_alpha(s: &str) -> Option<String> {
        let mut out = String::with_capacity(s.len());
        let mut toggled = false;
        for ch in s.chars() {
            if !toggled && ch.is_ascii_alphabetic() {
                if ch.is_ascii_lowercase() {
                    out.push(ch.to_ascii_uppercase());
                } else {
                    out.push(ch.to_ascii_lowercase());
                }
                toggled = true;
            } else {
                out.push(ch);
            }
        }
        toggled.then_some(out)
    }

    fn probe_same_inode_with_toggled_case(path: &Path) -> Option<bool> {
        let name = path.file_name()?.to_str()?;
        let toggled = toggle_first_ascii_alpha(name)?;
        let orig = fs::symlink_metadata(path).ok()?;
        let alt = path.with_file_name(toggled);
        match fs::symlink_metadata(&alt) {
            Ok(alt_meta) => Some(orig.dev() == alt_meta.dev() && orig.ino() == alt_meta.ino()),
            Err(_) => Some(false),
        }
    }

    let Ok(base_meta) = fs::symlink_metadata(canon_path) else {
        return false;
    };
    let base_dev = base_meta.dev();

    // 1. Try toggling case on `canon_path` itself first (fast O(1) path).
    if let Some(result) = probe_same_inode_with_toggled_case(canon_path) {
        return result;
    }

    // 2. If `canon_path` is a directory whose name has no ASCII letters (e.g. `123`), probe
    //    the first child entry with an ASCII letter on the same device.
    if base_meta.is_dir()
        && let Ok(entries) = fs::read_dir(canon_path)
    {
        for entry in entries.take(32).flatten() {
            let p = entry.path();
            if fs::symlink_metadata(&p)
                .ok()
                .is_some_and(|m| m.dev() == base_dev)
                && let Some(result) = probe_same_inode_with_toggled_case(&p)
            {
                return result;
            }
        }
    }

    // 3. Walk ancestors on the exact same device until we find an ASCII-alphabetic component.
    let mut cur = canon_path.parent();
    while let Some(anc) = cur {
        let Ok(m) = fs::symlink_metadata(anc) else {
            break;
        };
        if m.dev() != base_dev {
            break;
        }
        if let Some(result) = probe_same_inode_with_toggled_case(anc) {
            return result;
        }
        cur = anc.parent();
    }
    false
}

#[cfg(not(unix))]
fn is_case_insensitive_mount(_canon_path: &Path) -> bool {
    cfg!(windows)
}

/// Checks every path prefix component of `rel_path` (and optionally `<rel_path>/Cargo.toml`)
/// under `ws_dir`, returning the first relative path component that is a filesystem symlink.
fn first_symlink_component_in_dir(
    ws_dir: &Path,
    rel_path: &str,
    check_cargo_toml: bool,
) -> Option<String> {
    let mut cur = ws_dir.to_path_buf();
    let mut prefix = String::new();
    for seg in rel_path.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        cur.push(seg);
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => return Some(prefix),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    if check_cargo_toml {
        let manifest = cur.join("Cargo.toml");
        if fs::symlink_metadata(&manifest)
            .ok()
            .is_some_and(|m| m.file_type().is_symlink())
        {
            return Some(if prefix.is_empty() {
                "Cargo.toml".to_string()
            } else {
                format!("{prefix}/Cargo.toml")
            });
        }
    }
    None
}

/// Deterministically expands Cargo workspace member globs using a bounded iterative directory
/// walk (skipping `.git` — NEVER silently skipping `target` or matching symlinks! — counting raw
/// filesystem hits BEFORE `[workspace].exclude` or `Cargo.toml` filtering using exact Cargo
/// directory-only rules for trailing `/` and `**`, honoring Cargo's literal-member-overrides-
/// exclude precedence, pruning non-matching prefix subtrees via `CargoGlob::can_match_descendant`,
/// explicitly recording non-excluded symlinks that match or prefix any glob fail-closed,
/// enforcing strict bounded walk limits fail-closed, and recording non-excluded matched
/// directories lacking a `Cargo.toml` unless listed in `planned_set`).
fn expand_workspace_member_globs(
    ws_dir: &Path,
    member_globs: &[CargoGlob],
    excludes: &[String],
    literal_members: &[String],
    planned_set: &BTreeSet<String>,
) -> std::result::Result<GlobExpansion, String> {
    let mut raw_hits = vec![0usize; member_globs.len()];
    if !ws_dir.is_dir() {
        return Ok(GlobExpansion {
            matched: Vec::new(),
            missing_manifest_dirs: Vec::new(),
            symlink_conflicts: Vec::new(),
            raw_hits,
        });
    }
    let mut matched = BTreeSet::new();
    let mut missing_manifest_dirs = BTreeSet::new();
    let mut symlink_conflicts = BTreeSet::new();
    let mut stack: Vec<(PathBuf, Vec<String>, usize)> = vec![(ws_dir.to_path_buf(), Vec::new(), 0)];
    let mut visited_dirs = 0usize;
    let mut visited_entries = 0usize;

    while let Some((dir_path, rel_segs, depth)) = stack.pop() {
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
            let child_rel = child_segs.join("/");
            let child_excluded =
                is_excluded_path_with_literals(&child_rel, excludes, literal_members);

            if file_type.is_symlink() {
                if !child_excluded
                    && member_globs.iter().any(|g| {
                        g.matches_entry(&seg_refs, true) || g.can_match_descendant(&seg_refs)
                    })
                {
                    symlink_conflicts.insert(child_rel);
                }
                continue;
            }

            let is_dir = file_type.is_dir();

            // Count raw filesystem glob hits BEFORE applying `[workspace].exclude` or
            // filtering missing `Cargo.toml`, honoring Cargo's exact directory-only rules for
            // trailing `/` and trailing `**` (`extras/*` matches `extras/README.md`, whereas
            // `extras/*/` and `extras/**` require directories!).
            let mut any_match = false;
            for (idx, g) in member_globs.iter().enumerate() {
                if g.matches_entry(&seg_refs, is_dir) {
                    raw_hits[idx] += 1;
                    any_match = true;
                }
            }

            if !is_dir {
                continue;
            }

            if !child_excluded {
                if any_match {
                    let manifest_path = child_path.join("Cargo.toml");
                    if fs::symlink_metadata(&manifest_path)
                        .ok()
                        .is_some_and(|m| m.file_type().is_symlink())
                    {
                        symlink_conflicts.insert(format!("{child_rel}/Cargo.toml"));
                    } else if manifest_path.is_file() {
                        matched.insert(child_rel);
                    } else if !planned_set.contains(&child_rel) {
                        missing_manifest_dirs.insert(child_rel);
                    }
                }
                if member_globs
                    .iter()
                    .any(|g| g.can_match_descendant(&seg_refs))
                {
                    stack.push((child_path, child_segs, depth + 1));
                }
            } else {
                // Descend into an excluded directory when EITHER:
                // (a) a literal member lives underneath it (un-excluding that descendant subtree)
                //     and some glob can match a descendant, OR
                // (b) a glob still has zero raw hits and can match a descendant.
                let has_literal_descendant = literal_members
                    .iter()
                    .any(|lit| lit != &child_rel && path_starts_with_rel(lit, &child_rel));
                let can_match_any_descendant = member_globs
                    .iter()
                    .any(|g| g.can_match_descendant(&seg_refs));
                let needs_raw_hit = member_globs
                    .iter()
                    .enumerate()
                    .any(|(idx, g)| raw_hits[idx] == 0 && g.can_match_descendant(&seg_refs));
                if (has_literal_descendant && can_match_any_descendant) || needs_raw_hit {
                    stack.push((child_path, child_segs, depth + 1));
                }
            }
        }
    }

    Ok(GlobExpansion {
        matched: matched.into_iter().collect(),
        missing_manifest_dirs: missing_manifest_dirs.into_iter().collect(),
        symlink_conflicts: symlink_conflicts.into_iter().collect(),
        raw_hits,
    })
}

#[derive(Debug, Eq, PartialEq)]
enum SymlinkResolution {
    Resolved(String),
    LoopOrLimit,
    Unreadable,
}

fn format_canonical_mount_path(path: &Path) -> String {
    let mut cur = path;
    let mut tail_rev: Vec<String> = Vec::new();
    let canon_anc = loop {
        match fs::canonicalize(cur) {
            Ok(canon) => break canon,
            Err(_) => {
                let Some(parent) = cur.parent() else {
                    break cur.to_path_buf();
                };
                if parent == cur {
                    break cur.to_path_buf();
                }
                if let Some(name) = cur.file_name() {
                    tail_rev.push(name.to_string_lossy().into_owned());
                }
                cur = parent;
            }
        }
    };
    let case_insensitive = is_case_insensitive_mount(&canon_anc);
    let mut joined = canon_anc;
    for seg in tail_rev.into_iter().rev() {
        joined.push(seg);
    }
    let mut s = joined.to_string_lossy().replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if case_insensitive {
        s = s.to_lowercase();
    }
    s
}

/// Resolves a filesystem symlink to its canonical, mount-case-aware target path string.
///
/// Works BOTH when the symlink target already exists (via `fs::canonicalize`) AND across
/// multi-hop symlink chains targeting not-yet-created paths (e.g. `packages/ptr -> ../bridge
/// -> sdk/crates/shared`) by resolving symlink hops component-by-component up to
/// `MAX_SYMLINK_HOPS`.
fn resolve_symlink_target_canonical_path(symlink_path: &Path) -> SymlinkResolution {
    if let Ok(canon) = fs::canonicalize(symlink_path) {
        return SymlinkResolution::Resolved(format_canonical_mount_path(&canon));
    }

    let abs_start = if symlink_path.is_absolute() {
        symlink_path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(symlink_path)
    } else {
        symlink_path.to_path_buf()
    };

    let mut pending: VecDeque<std::ffi::OsString> = VecDeque::new();
    let mut resolved = PathBuf::new();
    for comp in abs_start.components() {
        match comp {
            std::path::Component::Prefix(p) => pending.push_back(p.as_os_str().to_os_string()),
            std::path::Component::RootDir => pending.push_back(std::ffi::OsString::from("/")),
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => pending.push_back(std::ffi::OsString::from("..")),
            std::path::Component::Normal(seg) => pending.push_back(seg.to_os_string()),
        }
    }

    let mut hops = 0usize;
    while let Some(part) = pending.pop_front() {
        if part == "/" {
            resolved.clear();
            resolved.push(Path::new("/"));
            continue;
        }
        if part == "." {
            continue;
        }
        if part == ".." {
            resolved.pop();
            continue;
        }
        resolved.push(&part);
        if let Ok(meta) = fs::symlink_metadata(&resolved)
            && meta.file_type().is_symlink()
        {
            hops += 1;
            if hops > MAX_SYMLINK_HOPS {
                return SymlinkResolution::LoopOrLimit;
            }
            let Ok(target) = fs::read_link(&resolved) else {
                return SymlinkResolution::Unreadable;
            };
            if target.is_absolute() {
                resolved.clear();
            } else {
                resolved.pop();
            }
            let mut target_parts: Vec<std::ffi::OsString> = Vec::new();
            for comp in target.components() {
                match comp {
                    std::path::Component::Prefix(p) => {
                        target_parts.push(p.as_os_str().to_os_string())
                    }
                    std::path::Component::RootDir => {
                        target_parts.push(std::ffi::OsString::from("/"))
                    }
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => {
                        target_parts.push(std::ffi::OsString::from(".."))
                    }
                    std::path::Component::Normal(seg) => target_parts.push(seg.to_os_string()),
                }
            }
            for seg in target_parts.into_iter().rev() {
                pending.push_front(seg);
            }
        }
    }

    if hops == 0 {
        return SymlinkResolution::Unreadable;
    }
    SymlinkResolution::Resolved(format_canonical_mount_path(&resolved))
}

/// Walks an enclosing ancestor workspace's non-excluded `members` / `default-members` literal
/// entries and glob prefixes (including unexcluded child workspace subtrees, bounded by
/// `VisitBudget` and walk limits) to detect any in-repo symlink (including multi-hop chains
/// pointing to not-yet-created targets) along a pattern prefix that resolves into, aliases,
/// or contains `child_ws_phys`.
#[allow(clippy::too_many_arguments)]
fn detect_ancestor_symlink_aliases(
    anc_dir: &Path,
    child_ws_root: &str,
    child_ws_phys: &PhysicalPathKey,
    child_excluded_by_anc: bool,
    anc_excludes: &[String],
    anc_literal_members: &[String],
    anc_member_globs: &[CargoGlob],
    anc_default_member_literals: &[String],
    anc_default_member_globs: &[CargoGlob],
    ws_cargo_rel: &str,
    visit_budget: &mut VisitBudget,
    diag: &mut MalformedDiagnostics,
) -> Vec<String> {
    if !anc_dir.is_dir() {
        return Vec::new();
    }
    let mut conflicts: BTreeSet<String> = BTreeSet::new();

    // 1. Check literal `[workspace].members` and `[workspace].default-members` entries for
    //    any symlink component resolving into/aliasing/containing `child_ws_phys`.
    for lit in anc_literal_members
        .iter()
        .chain(anc_default_member_literals.iter())
    {
        if lit == "." {
            continue;
        }
        if let Some(sym_rel) = first_symlink_component_in_dir(anc_dir, lit, false) {
            let sym_path = anc_dir.join(&sym_rel);
            match resolve_symlink_target_canonical_path(&sym_path) {
                SymlinkResolution::Resolved(sym_canon)
                    if managed_crate_paths_overlap_normalized(
                        &sym_canon,
                        &child_ws_phys.canonical_path,
                    ) =>
                {
                    conflicts.insert(format!(
                        "symlink '{sym_rel}' along literal pattern '{lit}' aliases child workspace '{child_ws_root}'"
                    ));
                }
                SymlinkResolution::LoopOrLimit => {
                    conflicts.insert(format!(
                        "symlink '{sym_rel}' along literal pattern '{lit}' exceeded symlink hop limit ({MAX_SYMLINK_HOPS})"
                    ));
                }
                _ => {}
            }
        }
    }

    if anc_member_globs.is_empty() && anc_default_member_globs.is_empty() {
        return conflicts.into_iter().collect();
    }

    // 2. Bounded prefix walk across non-excluded ancestor `members` and `default-members` globs
    //    (descending into unexcluded child workspace subtrees as well, e.g. `sdk/modules -> crates`
    //    under `*/modules/*`, while respecting parent `exclude = ["sdk"]`).
    let mut stack: Vec<(PathBuf, Vec<String>, usize)> =
        vec![(anc_dir.to_path_buf(), Vec::new(), 0)];
    let mut visited_dirs = 0usize;
    let mut visited_entries = 0usize;

    while let Some((dir_path, rel_segs, depth)) = stack.pop() {
        if depth > MAX_GLOB_DEPTH {
            if !child_excluded_by_anc {
                conflicts.insert(format!(
                    "ancestor glob symlink prefix walk exceeded maximum depth ({MAX_GLOB_DEPTH})"
                ));
            }
            break;
        }
        visited_dirs += 1;
        if visited_dirs > MAX_GLOB_WALK_DIRS {
            if !child_excluded_by_anc {
                conflicts.insert(format!(
                    "ancestor glob symlink prefix walk exceeded maximum visited directories ({MAX_GLOB_WALK_DIRS})"
                ));
            }
            break;
        }
        if !visit_budget.try_claim(ws_cargo_rel, diag) {
            if !child_excluded_by_anc {
                conflicts.insert(
                    "ancestor glob symlink prefix walk exceeded global manifest visit limit"
                        .to_string(),
                );
            }
            break;
        }
        let Ok(read_dir) = fs::read_dir(&dir_path) else {
            continue;
        };
        let mut entries: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
        for entry_res in read_dir {
            visited_entries += 1;
            if visited_entries > MAX_GLOB_ENTRIES {
                if !child_excluded_by_anc {
                    conflicts.insert(format!(
                        "ancestor glob symlink prefix walk exceeded maximum visited entries ({MAX_GLOB_ENTRIES})"
                    ));
                }
                return conflicts.into_iter().collect();
            }
            let Ok(entry) = entry_res else {
                continue;
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name == ".git" {
                continue;
            }
            entries.push((name, entry.path(), file_type));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, child_path, file_type) in entries.into_iter().rev() {
            let mut child_segs = rel_segs.clone();
            child_segs.push(name);
            let seg_refs: Vec<&str> = child_segs.iter().map(String::as_str).collect();
            let child_rel = child_segs.join("/");

            let excluded_in_anc =
                is_excluded_path_with_literals(&child_rel, anc_excludes, anc_literal_members);
            let member_glob_hits_or_prefixes = anc_member_globs
                .iter()
                .any(|g| g.matches_entry(&seg_refs, true) || g.can_match_descendant(&seg_refs));
            let default_glob_hits_or_prefixes = anc_default_member_globs
                .iter()
                .any(|g| g.matches_entry(&seg_refs, true) || g.can_match_descendant(&seg_refs));

            if file_type.is_symlink() {
                let active_member_sym = !excluded_in_anc && member_glob_hits_or_prefixes;
                let active_default_sym = default_glob_hits_or_prefixes
                    && !(excluded_in_anc && member_glob_hits_or_prefixes);
                if active_member_sym || active_default_sym {
                    match resolve_symlink_target_canonical_path(&child_path) {
                        SymlinkResolution::Resolved(sym_canon)
                            if managed_crate_paths_overlap_normalized(
                                &sym_canon,
                                &child_ws_phys.canonical_path,
                            ) =>
                        {
                            conflicts.insert(format!(
                                "symlink '{child_rel}' aliases child workspace '{child_ws_root}' along ancestor glob prefix"
                            ));
                        }
                        SymlinkResolution::LoopOrLimit => {
                            conflicts.insert(format!(
                                "symlink '{child_rel}' along ancestor glob prefix exceeded symlink hop limit ({MAX_SYMLINK_HOPS})"
                            ));
                        }
                        _ => {}
                    }
                }
                continue;
            }

            if !file_type.is_dir() {
                continue;
            }

            let has_literal_descendant = anc_literal_members
                .iter()
                .any(|lit| lit != &child_rel && path_starts_with_rel(lit, &child_rel));
            let can_descend_member = (!excluded_in_anc || has_literal_descendant)
                && anc_member_globs
                    .iter()
                    .any(|g| g.can_match_descendant(&seg_refs));
            let can_descend_default = anc_default_member_globs
                .iter()
                .any(|g| g.can_match_descendant(&seg_refs))
                && !(excluded_in_anc
                    && anc_member_globs
                        .iter()
                        .any(|g| g.can_match_descendant(&seg_refs)));
            if can_descend_member || can_descend_default {
                stack.push((child_path, child_segs, depth + 1));
            }
        }
    }

    conflicts.into_iter().collect()
}

/// Deterministically expands `[workspace].default-members` globs using the same bounded walk
/// limits, counting raw filesystem hits per glob and deduplicating matched directories across
/// all globs (zero per-glob path clones) while refusing matching or prefix symlinks fail-closed.
fn expand_workspace_default_member_globs(
    ws_dir: &Path,
    default_member_globs: &[CargoGlob],
    member_globs: &[CargoGlob],
    excludes: &[String],
    literal_members: &[String],
) -> std::result::Result<DefaultMembersGlobExpansion, String> {
    let mut raw_hits = vec![0usize; default_member_globs.len()];
    if !ws_dir.is_dir() {
        return Ok(DefaultMembersGlobExpansion {
            matched_dir_first_glob: BTreeMap::new(),
            matched_dirs_overflow: 0,
            symlink_conflicts: Vec::new(),
            raw_hits,
        });
    }
    let mut matched_dir_first_glob: BTreeMap<String, usize> = BTreeMap::new();
    let mut matched_dirs_overflow = 0usize;
    let mut symlink_conflicts = BTreeSet::new();
    let mut stack: Vec<(PathBuf, Vec<String>, usize)> = vec![(ws_dir.to_path_buf(), Vec::new(), 0)];
    let mut visited_dirs = 0usize;
    let mut visited_entries = 0usize;

    while let Some((dir_path, rel_segs, depth)) = stack.pop() {
        if depth > MAX_GLOB_DEPTH {
            return Err(format!(
                "workspace default-members glob traversal exceeded maximum depth ({MAX_GLOB_DEPTH})"
            ));
        }
        visited_dirs += 1;
        if visited_dirs > MAX_GLOB_WALK_DIRS {
            return Err(format!(
                "workspace default-members glob traversal exceeded maximum visited directories ({MAX_GLOB_WALK_DIRS})"
            ));
        }
        let read_dir = fs::read_dir(&dir_path)
            .map_err(|e| format!("unable to read directory '{}': {e}", dir_path.display()))?;
        let mut entries: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
        for entry_res in read_dir {
            visited_entries += 1;
            if visited_entries > MAX_GLOB_ENTRIES {
                return Err(format!(
                    "workspace default-members glob traversal exceeded maximum visited entries ({MAX_GLOB_ENTRIES})"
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
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if name == ".git" {
                continue;
            }
            entries.push((name, entry.path(), file_type));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, child_path, file_type) in entries.into_iter().rev() {
            let mut child_segs = rel_segs.clone();
            child_segs.push(name);
            let seg_refs: Vec<&str> = child_segs.iter().map(String::as_str).collect();
            let child_rel = child_segs.join("/");

            if file_type.is_symlink() {
                let child_excluded =
                    is_excluded_path_with_literals(&child_rel, excludes, literal_members);
                let matched_by_member_glob = member_globs
                    .iter()
                    .any(|g| g.matches_entry(&seg_refs, true));
                if default_member_globs
                    .iter()
                    .any(|g| g.matches_entry(&seg_refs, true) || g.can_match_descendant(&seg_refs))
                    && !(child_excluded && matched_by_member_glob)
                {
                    symlink_conflicts.insert(child_rel);
                }
                continue;
            }

            let is_dir = file_type.is_dir();
            let mut first_matching_glob: Option<usize> = None;
            for (idx, g) in default_member_globs.iter().enumerate() {
                if g.matches_entry(&seg_refs, is_dir) {
                    raw_hits[idx] += 1;
                    if is_dir && first_matching_glob.is_none() {
                        first_matching_glob = Some(idx);
                    }
                }
            }
            if let Some(first_idx) = first_matching_glob
                && !matched_dir_first_glob.contains_key(&child_rel)
            {
                if matched_dir_first_glob.len() < MAX_IMPLICIT_MEMBERS {
                    matched_dir_first_glob.insert(child_rel, first_idx);
                } else {
                    matched_dirs_overflow = matched_dirs_overflow.saturating_add(1);
                }
            }
            if is_dir
                && default_member_globs
                    .iter()
                    .any(|g| g.can_match_descendant(&seg_refs))
            {
                stack.push((child_path, child_segs, depth + 1));
            }
        }
    }

    Ok(DefaultMembersGlobExpansion {
        matched_dir_first_glob,
        matched_dirs_overflow,
        symlink_conflicts: symlink_conflicts.into_iter().collect(),
        raw_hits,
    })
}

fn parse_crate_package_and_edges_checked(
    table: &toml::Table,
    cargo_rel: &str,
) -> (
    bool,
    CratePackageObserved,
    Vec<CrateDepObserved>,
    Vec<String>,
) {
    let mut errors = Vec::new();
    let (has_package, mut pkg_obs) = match manifest_package_section(table) {
        PackageSection::None => (false, CratePackageObserved::default()),
        PackageSection::DuplicateBoth => {
            errors.push(format!(
                "{cargo_rel}: manifest cannot declare both [package] and [project]"
            ));
            (false, CratePackageObserved::default())
        }
        PackageSection::NotTable(section) => {
            errors.push(format!("{cargo_rel}: [{section}] must be a TOML table"));
            (false, CratePackageObserved::default())
        }
        PackageSection::Valid(pkg) => {
            let mut inherited_package_fields = BTreeSet::new();
            let mut invalid_workspace_fields = Vec::new();
            for &field in CARGO_INHERITABLE_PACKAGE_FIELDS {
                if let Some(tbl) = pkg.get(field).and_then(toml::Value::as_table)
                    && let Some(ws_flag) = tbl.get("workspace")
                {
                    if ws_flag == &toml::Value::Boolean(true) && tbl.len() == 1 {
                        inherited_package_fields.insert(field.to_string());
                    } else {
                        invalid_workspace_fields.push(field.to_string());
                    }
                }
            }
            let edition_workspace = inherited_package_fields.contains("edition");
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
                    errors.push(format!(
                        "{cargo_rel}: [package].workspace must be a TOML string"
                    ));
                    None
                }
            };
            let version_workspace = inherited_package_fields.contains("version");
            let rust_version_workspace = inherited_package_fields.contains("rust-version");
            let (rust_version, invalid_rust_version) = if rust_version_workspace {
                (None, false)
            } else {
                match pkg.get("rust-version") {
                    None => (None, false),
                    Some(toml::Value::String(s)) => (Some(s.clone()), false),
                    Some(_) => (None, true),
                }
            };
            let license_workspace = inherited_package_fields.contains("license");
            (
                true,
                CratePackageObserved {
                    name: pkg
                        .get("name")
                        .and_then(toml::Value::as_str)
                        .map(str::to_string),
                    edition,
                    invalid_edition,
                    rust_version,
                    invalid_rust_version,
                    workspace,
                    version_workspace,
                    edition_workspace,
                    rust_version_workspace,
                    license_workspace,
                    inherited_package_fields,
                    invalid_workspace_fields,
                    lints_workspace: false,
                    uses_deprecated_project_section: table.contains_key("project"),
                    deprecated_2024_dep_tables: Vec::new(),
                    deprecated_2024_target_fields: Vec::new(),
                    invalid_target_declarations: Vec::new(),
                    missing_cargo_target: false,
                    missing_explicit_targets: Vec::new(),
                },
            )
        }
    };

    if has_package {
        inspect_crate_targets_and_2024_fields(table, &mut pkg_obs);
    }

    if has_package && let Some(lints_val) = table.get("lints") {
        match lints_val.as_table() {
            Some(lints_tbl) => {
                if let Some(ws_flag) = lints_tbl.get("workspace") {
                    if ws_flag == &toml::Value::Boolean(true) && lints_tbl.len() == 1 {
                        pkg_obs.lints_workspace = true;
                    } else {
                        pkg_obs.invalid_workspace_fields.push("lints".to_string());
                    }
                }
            }
            None => {
                errors.push(format!("{cargo_rel}: [lints] must be a TOML table"));
            }
        }
    }

    let mut edges = Vec::new();
    let mut deprecated_2024_dep_tables = Vec::new();
    collect_dep_sections(table, None, &mut edges, &mut deprecated_2024_dep_tables);
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for (cfg, cfg_val) in targets {
            if let Some(tbl) = cfg_val.as_table() {
                collect_dep_sections(
                    tbl,
                    Some(cfg.clone()),
                    &mut edges,
                    &mut deprecated_2024_dep_tables,
                );
            }
        }
    }
    pkg_obs.deprecated_2024_dep_tables = deprecated_2024_dep_tables;
    (has_package, pkg_obs, edges, errors)
}

fn is_string_array(val: &toml::Value) -> bool {
    val.as_array()
        .is_some_and(|arr| arr.iter().all(toml::Value::is_str))
}

fn inspect_crate_targets_and_2024_fields(table: &toml::Table, pkg_obs: &mut CratePackageObserved) {
    if let Some(lib_val) = table.get("lib") {
        match lib_val.as_table() {
            None => pkg_obs
                .invalid_target_declarations
                .push("top-level `lib` must be a TOML table ([lib])".to_string()),
            Some(lib_tbl) => {
                if let Some(name_val) = lib_tbl.get("name") {
                    match name_val.as_str() {
                        Some(s) if !s.is_empty() => {}
                        Some(_) => pkg_obs
                            .invalid_target_declarations
                            .push("[lib].name must not be empty".to_string()),
                        None => pkg_obs
                            .invalid_target_declarations
                            .push("[lib].name must be a TOML string".to_string()),
                    }
                }
                if let Some(ct) = lib_tbl.get("crate-type")
                    && !is_string_array(ct)
                {
                    pkg_obs
                        .invalid_target_declarations
                        .push("[lib].crate-type must be an array of strings".to_string());
                }
                if let Some(ct) = lib_tbl.get("crate_type") {
                    if !is_string_array(ct) {
                        pkg_obs
                            .invalid_target_declarations
                            .push("[lib].crate_type must be an array of strings".to_string());
                    }
                    pkg_obs
                        .deprecated_2024_target_fields
                        .push("[lib].crate_type (use `crate-type`)".to_string());
                }
                if let Some(pm) = lib_tbl.get("proc-macro")
                    && !pm.is_bool()
                {
                    pkg_obs
                        .invalid_target_declarations
                        .push("[lib].proc-macro must be a boolean".to_string());
                }
                if let Some(pm) = lib_tbl.get("proc_macro") {
                    if !pm.is_bool() {
                        pkg_obs
                            .invalid_target_declarations
                            .push("[lib].proc_macro must be a boolean".to_string());
                    }
                    pkg_obs
                        .deprecated_2024_target_fields
                        .push("[lib].proc_macro (use `proc-macro`)".to_string());
                }
            }
        }
    }

    // Cargo requires a non-empty string `name` on every `[[bin]]`, `[[example]]`, `[[test]]`,
    // and `[[bench]]` target. Under Edition 2024, Cargo rejects underscored `crate_type` on
    // `[[example]]`, `[[test]]`, and `[[bench]]` (while ignoring `crate_type` on `[[bin]]`),
    // and rejects underscored `proc_macro` across all four target array sections.
    for (section, check_crate_type) in [
        ("bin", false),
        ("example", true),
        ("test", true),
        ("bench", true),
    ] {
        let Some(sec_val) = table.get(section) else {
            continue;
        };
        let Some(items) = sec_val.as_array() else {
            pkg_obs.invalid_target_declarations.push(format!(
                "`{section}` must be an array of tables (`[[{section}]]`)"
            ));
            continue;
        };
        for (idx, item) in items.iter().enumerate() {
            let Some(target_tbl) = item.as_table() else {
                pkg_obs.invalid_target_declarations.push(format!(
                    "[[{section}]] target entry #{idx} must be a TOML table"
                ));
                continue;
            };
            match target_tbl.get("name") {
                None => pkg_obs.invalid_target_declarations.push(format!(
                    "[[{section}]] target entry #{idx} is missing required `name` field"
                )),
                Some(toml::Value::String(s)) if !s.is_empty() => {}
                Some(toml::Value::String(_)) => pkg_obs.invalid_target_declarations.push(format!(
                    "[[{section}]] target entry #{idx} `name` must not be empty"
                )),
                Some(_) => pkg_obs.invalid_target_declarations.push(format!(
                    "[[{section}]] target entry #{idx} `name` must be a TOML string"
                )),
            }
            if check_crate_type {
                if let Some(ct) = target_tbl.get("crate-type")
                    && !is_string_array(ct)
                {
                    pkg_obs.invalid_target_declarations.push(format!(
                        "[[{section}]].crate-type must be an array of strings"
                    ));
                }
                if let Some(ct) = target_tbl.get("crate_type") {
                    if !is_string_array(ct) {
                        pkg_obs.invalid_target_declarations.push(format!(
                            "[[{section}]].crate_type must be an array of strings"
                        ));
                    }
                    pkg_obs
                        .deprecated_2024_target_fields
                        .push(format!("[[{section}]].crate_type (use `crate-type`)"));
                }
            }
            if let Some(pm) = target_tbl.get("proc-macro")
                && !pm.is_bool()
            {
                pkg_obs
                    .invalid_target_declarations
                    .push(format!("[[{section}]].proc-macro must be a boolean"));
            }
            if let Some(pm) = target_tbl.get("proc_macro") {
                if !pm.is_bool() {
                    pkg_obs
                        .invalid_target_declarations
                        .push(format!("[[{section}]].proc_macro must be a boolean"));
                }
                pkg_obs
                    .deprecated_2024_target_fields
                    .push(format!("[[{section}]].proc_macro (use `proc-macro`)"));
            }
        }
    }
}

fn collect_dep_sections(
    table: &toml::Table,
    target_cfg: Option<String>,
    out: &mut Vec<CrateDepObserved>,
    deprecated_2024_dep_tables: &mut Vec<String>,
) {
    let sections = [
        ("dependencies", CrateDepKind::Normal, false),
        ("build-dependencies", CrateDepKind::Build, false),
        ("build_dependencies", CrateDepKind::Build, true),
        ("dev-dependencies", CrateDepKind::Dev, false),
        ("dev_dependencies", CrateDepKind::Dev, true),
    ];
    for (section_key, kind, is_deprecated_2024) in sections {
        if let Some(deps) = table.get(section_key).and_then(toml::Value::as_table) {
            if is_deprecated_2024 {
                let label = match &target_cfg {
                    Some(cfg) => format!("target.'{cfg}'.{section_key}"),
                    None => section_key.to_string(),
                };
                deprecated_2024_dep_tables.push(label);
            }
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
                    Some(toml::Value::Boolean(true)) => true,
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
                let uses_underscore_default_features = tbl.contains_key("default_features");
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
                    uses_underscore_default_features,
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
    ws_path_keys: &BTreeSet<String>,
) -> (Option<String>, Vec<String>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (None, vec![]);
    };
    let Ok(table) = raw.parse::<toml::Table>() else {
        return (None, vec![]);
    };
    let pkg_name = match manifest_package_section(&table) {
        PackageSection::Valid(p) => p
            .get("name")
            .and_then(toml::Value::as_str)
            .map(str::to_string),
        _ => None,
    };
    let mut externals = Vec::new();
    let mut collect_deps = |deps: &toml::Table| {
        for (k, v) in deps {
            let uses_workspace = v
                .as_table()
                .and_then(|t| t.get("workspace"))
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);
            // When `workspace = true` is set, Cargo ignores member-level `package` and `path`
            // overrides and resolves both strictly from `[workspace.dependencies.<key>]`.
            let (resolved, has_effective_path) = if uses_workspace {
                let pkg = ws_aliases
                    .get(k)
                    .cloned()
                    .unwrap_or_else(|| k.clone())
                    .replace('_', "-");
                (pkg, ws_path_keys.contains(k))
            } else {
                let pkg = v
                    .as_table()
                    .and_then(|t| t.get("package"))
                    .and_then(toml::Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| k.clone())
                    .replace('_', "-");
                (pkg, v.as_table().is_some_and(|t| t.contains_key("path")))
            };
            let is_local_shared = resolved.starts_with("shared-") || has_effective_path;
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
    #[serde(default, skip_serializing_if = "String::is_empty")]
    manifest_sha256: String,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    actual_sha256: Option<String>,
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
                    manifest_sha256: v.manifest_sha256.clone(),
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
                            actual_sha256: f.actual_sha256.clone(),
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
                    manifest_sha256: v.manifest_sha256,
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
                            actual_sha256: f.actual_sha256,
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
        let ws_path_keys = BTreeSet::new();

        let (_, externals) = inspect_crate_manifest(&manifest, &ws_aliases, &ws_path_keys);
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

        let empty = BTreeSet::new();
        let globs = vec![CargoGlob::parse("crates/*/application").unwrap()];
        let exp = expand_workspace_member_globs(&ws, &globs, &[], &[], &empty).unwrap();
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
        let err = expand_workspace_member_globs(&ws, &deep_globs, &[], &[], &empty).unwrap_err();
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

        let empty = BTreeSet::new();
        let globs = vec![CargoGlob::parse("crates/*/application").unwrap()];
        let exp = expand_workspace_member_globs(&ws, &globs, &[], &[], &empty).unwrap();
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
        let empty = BTreeSet::new();
        let excludes = vec!["extras/disabled".to_string()];
        let exp = expand_workspace_member_globs(&ws, &globs, &excludes, &[], &empty).unwrap();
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
        let err = expand_workspace_member_globs(&ws, &unbounded, &[], &[], &empty).unwrap_err();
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

    #[test]
    fn owners_registry_accepts_legacy_string_arrays_preserves_multiline_comments_and_rejects_malformed()
     {
        let store = FsWorkspaceStore::new(std::env::temp_dir());
        let existing = r#"[owners]
shared-storage-infrastructure = ["rusqlite"]
shared-http-infrastructure = ["reqwest"]

[owners.observability-infrastructure]
crate_path = "crates/shared/observability/infrastructure"
package = "shared-observability-infrastructure"
block_id = "rust-observability"
mode = "reference"
owns_external = [
  # keep inline comment
  "hachi-observability", # trailing item comment
  "tracing",
  "tracing-subscriber",
]
"#;

        let entry = OwnerEntrySpec {
            owner_key: "observability-infrastructure".into(),
            crate_path: "crates/shared/observability/infrastructure".into(),
            package_name: "shared-observability-infrastructure".into(),
            block_id: "rust-observability".into(),
            mode: "reference".into(),
            owns_external: vec![
                "tracing".into(),
                "tracing-subscriber".into(),
                "hachi-observability".into(),
            ],
            notice_sha256: None,
        };

        // Identical reapply MUST preserve both legacy string-array entries AND multiline comments verbatim!
        let patched = store
            .patch_dependency_owners_non_destructive(Some(existing), std::slice::from_ref(&entry))
            .unwrap();
        assert_eq!(
            patched, existing,
            "unchanged patch must preserve legacy string-arrays and multiline owns_external comments verbatim"
        );

        // Colliding key pointing at an existing legacy string-array MUST be refused (never converted to table).
        let colliding = OwnerEntrySpec {
            owner_key: "shared-storage-infrastructure".into(),
            ..entry.clone()
        };
        assert!(
            store
                .patch_dependency_owners_non_destructive(Some(existing), &[colliding])
                .is_err(),
            "patcher must refuse to overwrite legacy string-array owner key"
        );

        // Malformed array elements and scalar values MUST fail closed in both parser and patcher.
        for bad in [
            "[owners]\nbad = [123]\n",
            "[owners]\nbad = [\"ok\", true]\n",
            "[owners]\nbad = 123\n",
            "[owners]\nbad = \"str\"\n",
            "[owners]\nbad = true\n",
        ] {
            let tbl: toml::Table = bad.parse().unwrap();
            let mut malformed = MalformedDiagnostics::default();
            let _ = parse_owners_table(&tbl, "dependency-owners.toml", &mut malformed);
            assert!(
                !malformed.is_empty(),
                "parser must reject malformed owners entry:\n{bad}"
            );
            assert!(
                store
                    .patch_dependency_owners_non_destructive(
                        Some(bad),
                        std::slice::from_ref(&entry)
                    )
                    .is_err(),
                "patcher must reject malformed owners entry:\n{bad}"
            );
        }
    }

    #[test]
    fn global_visit_budget_caps_failed_manifest_visits_fail_closed() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo =
            std::env::temp_dir().join(format!("hachi-visit-budget-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(repo.join("sdk/crates/app")).unwrap();
        std::fs::write(
            repo.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n",
        )
        .unwrap();
        // Declare MAX_TOTAL_MANIFEST_VISITS + 250 missing path dependencies so every visit fails.
        let mut deps = String::from(
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n",
        );
        for i in 0..(MAX_TOTAL_MANIFEST_VISITS + 250) {
            deps.push_str(&format!("missing_{i} = {{ path = \"../missing_{i}\" }}\n"));
        }
        std::fs::write(repo.join("sdk/crates/app/Cargo.toml"), deps).unwrap();

        let store = FsWorkspaceStore::new(&repo);
        let snap = store.inspect_workspace_wiring("sdk").unwrap();
        assert!(
            snap.malformed_manifests.iter().any(|m| m
                .starts_with("workspace manifest visit limit (4096) exceeded while inspecting '")),
            "failed visits must trip global visit limit with reason before path: {:?}",
            snap.malformed_manifests
        );
        assert!(
            snap.malformed_manifests.len() <= MAX_TOTAL_MANIFEST_VISITS + 2,
            "diagnostics must stay bounded by global visit cap, got {}",
            snap.malformed_manifests.len()
        );

        // Long workspace path (>512 bytes) MUST keep the visit-limit reason prefix intact before
        // any path truncation!
        let mut long_budget = VisitBudget::new(MAX_TOTAL_MANIFEST_VISITS);
        long_budget.attempted = MAX_TOTAL_MANIFEST_VISITS;
        let mut long_diag = MalformedDiagnostics::default();
        let long_path = format!("{}/Cargo.toml", "deep_segment/".repeat(50));
        assert!(long_path.len() > MAX_SINGLE_WORKSPACE_DIAG_BYTES);
        assert!(!long_budget.try_claim(&long_path, &mut long_diag));
        let msgs = long_diag.into_vec();
        assert_eq!(msgs.len(), 1);
        assert!(
            msgs[0]
                .starts_with("workspace manifest visit limit (4096) exceeded while inspecting '"),
            "visit-limit reason must precede truncated path, got: {}",
            msgs[0]
        );
        assert!(
            msgs[0].len() <= MAX_SINGLE_WORKSPACE_DIAG_BYTES,
            "diagnostic must remain within single-diag cap: {}",
            msgs[0].len()
        );

        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn physical_path_key_resolves_symlinks_and_detects_case_aliases_dynamically() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo =
            std::env::temp_dir().join(format!("hachi-phys-key-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(repo.join("sdk/crates/shared/observability/domain")).unwrap();
        std::fs::create_dir_all(repo.join("runtime")).unwrap();

        let store = FsWorkspaceStore::new(&repo);
        let sdk_key = store.resolve_physical_path_key("sdk").unwrap();
        let rt_key = store.resolve_physical_path_key("runtime").unwrap();
        assert!(!sdk_key.same_target(&rt_key));

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(repo.join("sdk"), repo.join("sdk_link")).unwrap();
            let link_key = store
                .resolve_physical_path_key("sdk_link/crates/shared/observability/domain")
                .unwrap();
            let direct_key = store
                .resolve_physical_path_key("sdk/crates/shared/observability/domain")
                .unwrap();
            assert!(
                link_key.same_target(&direct_key),
                "symlink alias must resolve to identical physical key: {link_key:?} vs {direct_key:?}"
            );
            // Also verify not-yet-created subpaths under a symlink resolve identically.
            let link_planned = store
                .resolve_physical_path_key("sdk_link/crates/shared/new_slot/domain")
                .unwrap();
            let direct_planned = store
                .resolve_physical_path_key("sdk/crates/shared/new_slot/domain")
                .unwrap();
            assert_eq!(link_planned.canonical_path, direct_planned.canonical_path);
        }

        // Dynamic mount case-insensitivity check: if `repo/SDK` refers to the same dir as `repo/sdk`,
        // physical keys for both existing and planned subpaths MUST match!
        let canon_sdk = std::fs::canonicalize(repo.join("sdk")).unwrap();
        if is_case_insensitive_mount(&canon_sdk) {
            let upper_key = store.resolve_physical_path_key("SDK").unwrap();
            assert!(
                sdk_key.same_target(&upper_key),
                "case-insensitive mount must equate sdk and SDK: {sdk_key:?} vs {upper_key:?}"
            );
            let lower_planned = store
                .resolve_physical_path_key("sdk/crates/shared/new_slot/domain")
                .unwrap();
            let upper_planned = store
                .resolve_physical_path_key("SDK/crates/shared/NEW_SLOT/Domain")
                .unwrap();
            assert_eq!(
                lower_planned.canonical_path, upper_planned.canonical_path,
                "planned subpaths on case-insensitive mount must fold identically"
            );
        }

        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn malformed_workspace_diagnostics_deduplicate_and_cap_8192_non_string_members() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let repo = std::env::temp_dir().join(format!(
            "hachi-bounded-ws-diag-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(repo.join("sdk")).unwrap();

        let mut cargo = String::from("[workspace]\nresolver = \"3\"\nmembers = [\n");
        for i in 0..8_192 {
            cargo.push_str(&format!("  {i},\n"));
        }
        cargo.push_str("]\n");
        std::fs::write(repo.join("sdk/Cargo.toml"), cargo).unwrap();

        let store = FsWorkspaceStore::new(&repo);
        let snap = store.inspect_workspace_wiring("sdk").unwrap();
        assert_eq!(
            snap.malformed_manifests.len(),
            2,
            "8,192 identical diagnostics must deduplicate to 1 + omitted count: {:?}",
            snap.malformed_manifests
        );
        assert!(
            snap.malformed_manifests[0].contains("[workspace].members contains non-string entry")
        );
        assert_eq!(
            snap.malformed_manifests[1],
            "additional malformed workspace diagnostics omitted: 8191"
        );
        let total_bytes: usize = snap.malformed_manifests.iter().map(String::len).sum();
        assert!(
            total_bytes <= MAX_WORKSPACE_DIAGNOSTIC_BYTES,
            "got {total_bytes} bytes"
        );

        // Also verify distinct malformed diagnostics cap at MAX_WORKSPACE_DIAGNOSTICS + 1 and <= 16 KiB.
        let mut distinct = String::from("[workspace]\nresolver = \"3\"\nmembers = [\n");
        for i in 0..200 {
            distinct.push_str(&format!("  \"../escape_{i}\",\n"));
        }
        distinct.push_str("]\n");
        std::fs::write(repo.join("sdk/Cargo.toml"), distinct).unwrap();
        let snap_distinct = store.inspect_workspace_wiring("sdk").unwrap();
        assert!(
            snap_distinct.malformed_manifests.len() <= MAX_WORKSPACE_DIAGNOSTICS + 1,
            "distinct malformed diagnostics must cap at {} + 1 (got {})",
            MAX_WORKSPACE_DIAGNOSTICS,
            snap_distinct.malformed_manifests.len()
        );
        assert!(
            snap_distinct
                .malformed_manifests
                .last()
                .unwrap()
                .contains("additional malformed workspace diagnostics omitted: 136"),
            "expected 200 - 64 = 136 omitted, got {:?}",
            snap_distinct.malformed_manifests.last()
        );
        let distinct_bytes: usize = snap_distinct
            .malformed_manifests
            .iter()
            .map(String::len)
            .sum();
        assert!(
            distinct_bytes <= MAX_WORKSPACE_DIAGNOSTIC_BYTES,
            "distinct diagnostics exceeded 16 KiB: {distinct_bytes}"
        );

        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn crate_manifest_parser_detects_numeric_edition_msrv_missing_target_name_and_edition_2024_fields()
     {
        // 1. Numeric `[workspace.package]` edition & rust-version must never be silently discarded.
        let ws_tbl: toml::Table = "edition = 2024\nrust-version = 1.89\n".parse().unwrap();
        let ws_fields = parse_workspace_package_fields(&ws_tbl);
        assert!(ws_fields.has_edition && ws_fields.invalid_edition && ws_fields.edition.is_none());
        assert!(
            ws_fields.has_rust_version
                && ws_fields.invalid_rust_version
                && ws_fields.rust_version.is_none()
        );

        // 2. Numeric `[package]` edition & rust-version, missing `[[bin]]` name, and Edition 2024
        //    deprecated `[lib]` keys (`crate_type`, `proc_macro`).
        let bad_pkg: toml::Table = r#"
[package]
name = "sample"
version = "0.1.0"
edition = 2024
rust-version = 1.89

[lib]
crate_type = ["rlib"]
proc_macro = false

[[bin]]
path = "src/main.rs"

[[example]]
name = 42
path = "examples/ex.rs"
"#
        .parse()
        .unwrap();
        let (has_pkg, obs, _, errs) =
            parse_crate_package_and_edges_checked(&bad_pkg, "sample/Cargo.toml");
        assert!(has_pkg && errs.is_empty(), "{errs:?}");
        assert!(obs.invalid_edition);
        assert!(obs.invalid_rust_version);
        assert!(
            obs.deprecated_2024_target_fields
                .iter()
                .any(|f| f.contains("[lib].crate_type")),
            "{:?}",
            obs.deprecated_2024_target_fields
        );
        assert!(
            obs.deprecated_2024_target_fields
                .iter()
                .any(|f| f.contains("[lib].proc_macro")),
            "{:?}",
            obs.deprecated_2024_target_fields
        );
        assert!(
            obs.invalid_target_declarations
                .iter()
                .any(|d| d.contains("[[bin]]") && d.contains("missing required `name`")),
            "{:?}",
            obs.invalid_target_declarations
        );
        assert!(
            obs.invalid_target_declarations
                .iter()
                .any(|d| d.contains("[[example]]") && d.contains("must be a TOML string")),
            "{:?}",
            obs.invalid_target_declarations
        );

        // 3. Clean hyphenated controls pass with zero invalid or deprecated target diagnostics.
        let clean_pkg: toml::Table = r#"
[package]
name = "sample"
version = "0.1.0"
edition = "2024"
rust-version = "1.89"

[lib]
crate-type = ["rlib"]
proc-macro = false

[[bin]]
name = "sample"
path = "src/main.rs"
"#
        .parse()
        .unwrap();
        let (has_clean, clean_obs, _, clean_errs) =
            parse_crate_package_and_edges_checked(&clean_pkg, "sample/Cargo.toml");
        assert!(has_clean && clean_errs.is_empty());
        assert!(!clean_obs.invalid_edition);
        assert!(!clean_obs.invalid_rust_version);
        assert!(clean_obs.deprecated_2024_target_fields.is_empty());
        assert!(clean_obs.invalid_target_declarations.is_empty());
    }
}
