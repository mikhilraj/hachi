//! Preview-only building-block install planner emitting operations for `hachi_apply_plan`.

use crate::kernel::{
    KernelPortDecision, evaluate_kernel_port_for_block, relative_path_to_canonical_kernel,
};
use crate::ports::{
    CatalogStore, CrateDepKind, CrateDepObserved, CratePackageObserved, DigestPort,
    OwnerEntryObserved, OwnerEntrySpec, WorkspaceDepObserved, WorkspaceDepSpec,
    WorkspacePackageFields, WorkspaceStore, WorkspaceWiringSnapshot,
};
use crate::validation::{
    ExpectedReferencePin, LockOwnership, OwnedPathEntry, canonical_infra_dep_edges,
    extract_planned_dirs_and_files, is_valid_sha256_hex, resolve_expected_notice_sha256,
    validate_all_workspace_inheritance, validate_all_workspace_package_collisions,
    validate_cargo_git_url, validate_copy_mode_no_stale_external_pin,
    validate_effective_workspace_msrv, validate_effective_workspace_msrv_excluding,
    validate_enclosing_ancestor_workspace_captures, validate_generated_crate_file_mappings,
    validate_incompatible_external_owners, validate_kernel_reuse_no_duplicate_local_domain,
    validate_local_workspace_dep, validate_lock_row_identity_against_manifest,
    validate_managed_package_name_collisions, validate_managed_path_overlaps_for_install,
    validate_missing_workspace_dependencies, validate_owner_registry_conflicts,
    validate_planned_workspace_glob_conflicts, validate_projected_lock_coherence,
    validate_reference_crate_edges, validate_reference_workspace_dep,
    validate_unmatched_workspace_member_globs, validate_workspace_default_members,
    validate_workspace_package_edition,
};
use crate::verify::verify_workspace_dependency_cycles;
use blocks_domain::closure::resolve_closure;
use blocks_domain::model::{
    BlockAvailability, BlockManifest, BlocksLock, CatalogSourceKind, CopySource, InstallMode,
    LocalOwner, LockedBlock, LockedFile, check_path_component_hygiene, join_workspace_rel_path,
    normalize_repo_rel_path, normalize_workspace_root,
};
use blocks_domain::plan::{
    BlockInstallPlan, InstallConflict, PlanAction, PlannedOp, ResolvedPackagePin,
    canonical_tree_manifest, unified_diff,
};
use blocks_domain::semver::{Version, msrv_compatible};
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::{BTreeMap, BTreeSet};

pub const LOCK_REL_PATH: &str = ".hachi/blocks.lock.toml";

/// Explicit source reference style for `reference` mode (`git` rev vs version pin).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ReferenceSourceMode {
    /// Exact Git repo URL + full 40-char commit rev (`git = "...", rev = "..."`).
    #[default]
    GitRev,
    /// Exact SemVer version pin (`version = "=0.1.0"`, e.g. registry or prepared offline cache).
    VersionPin,
}

#[derive(Clone, Debug)]
pub struct InstallRequest {
    pub block_id: String,
    pub target: String,
    pub workspace_root: Option<String>,
    pub mode: Option<InstallMode>,
    /// Explicit reference source mode when provided by caller; `None` preserves an existing
    /// locked reference source on reapply (defaulting to `GitRev` on fresh install).
    pub reference_source: Option<ReferenceSourceMode>,
    /// Optional local git URL override (e.g. `file:///...` for isolated offline git testing).
    pub reference_git_override: Option<String>,
    pub requested_features: Vec<String>,
    pub msrv: Option<String>,
    pub license_allowlist: Vec<String>,
}

pub fn default_workspace_root(target: &str) -> Result<&'static str> {
    match target {
        "rust-backend" => Ok("backend"),
        "rust-sdk" => Ok("sdk"),
        "rust-runtime" => Ok("runtime"),
        "wasm-runtime" => Ok("wasm"),
        "desktop" => Ok("desktop"),
        "graphics" => Ok("graphics"),
        other => Err(HachiError::InvalidArgument(format!(
            "unsupported Rust target '{other}' (expected rust-backend, rust-sdk, rust-runtime, wasm-runtime, desktop, or graphics)"
        ))),
    }
}

fn validate_and_normalize_workspace_root(raw: &str) -> Result<String> {
    if raw.is_empty() {
        return Err(HachiError::InvalidArgument(
            "invalid workspace_root '': path must not be empty".into(),
        ));
    }
    if let Err(reason) = check_path_component_hygiene(raw) {
        return Err(HachiError::InvalidArgument(format!(
            "invalid workspace_root '{raw}': {reason}"
        )));
    }
    if raw.contains('\\') {
        return Err(HachiError::InvalidArgument(format!(
            "invalid workspace_root '{raw}': backslash is not allowed"
        )));
    }
    if raw.starts_with('/') {
        return Err(HachiError::InvalidArgument(format!(
            "invalid workspace_root '{raw}': absolute path is not allowed"
        )));
    }
    if raw.split('/').any(|seg| seg == "..") {
        return Err(HachiError::InvalidArgument(format!(
            "invalid workspace_root '{raw}': parent '..' traversal is not allowed"
        )));
    }
    Ok(normalize_workspace_root(raw))
}

fn validate_locked_paths_hygiene(lock_key: &str, locked: &LockedBlock) -> Vec<InstallConflict> {
    let mut issues = Vec::new();
    let check = |field: &str, raw: &str, out: &mut Vec<InstallConflict>| {
        if let Err(reason) = check_path_component_hygiene(raw) {
            out.push(InstallConflict {
                path: LOCK_REL_PATH.into(),
                code: "invalid_lock_path".into(),
                message: format!(
                    "blocks.lock.toml entry '{lock_key}' field '{field}' ('{raw}') is invalid: {reason}"
                ),
            });
        } else if raw.contains('\\') || raw.starts_with('/') || raw.split('/').any(|s| s == "..") {
            out.push(InstallConflict {
                path: LOCK_REL_PATH.into(),
                code: "invalid_lock_path".into(),
                message: format!(
                    "blocks.lock.toml entry '{lock_key}' field '{field}' ('{raw}') contains disallowed backslash, absolute root, or '..' traversal"
                ),
            });
        }
    };
    if locked.workspace_root.is_empty() {
        issues.push(InstallConflict {
            path: LOCK_REL_PATH.into(),
            code: "invalid_lock_path".into(),
            message: format!("blocks.lock.toml entry '{lock_key}' has empty workspace_root"),
        });
    } else {
        check("workspace_root", &locked.workspace_root, &mut issues);
    }
    if !locked.owner_crate_path.is_empty() {
        check("owner_crate_path", &locked.owner_crate_path, &mut issues);
    }
    for member in &locked.installed_members {
        check("installed_members", member, &mut issues);
    }
    for file in &locked.files {
        check("files.path", &file.path, &mut issues);
    }
    issues
}

/// Build a preview-only `BlockInstallPlan` bound to the active catalog snapshot and live files.
///
/// Never mutates disk; callers execute approved plans exclusively through `hachi_apply_plan`.
pub fn plan_install(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    digest: &impl DigestPort,
    request: &InstallRequest,
) -> Result<BlockInstallPlan> {
    if request.reference_source == Some(ReferenceSourceMode::VersionPin)
        && request.reference_git_override.is_some()
    {
        return Err(HachiError::InvalidArgument(
            "cannot combine --reference-source version with --reference-git-url".into(),
        ));
    }
    if let Some(override_url) = request.reference_git_override.as_deref()
        && let Err(reason) = validate_cargo_git_url(override_url)
    {
        return Err(HachiError::InvalidArgument(format!(
            "invalid --reference-git-url '{override_url}': {reason}"
        )));
    }
    let index = catalog.load_index()?;
    let ws_root = match &request.workspace_root {
        Some(explicit) => validate_and_normalize_workspace_root(explicit)?,
        None => default_workspace_root(&request.target)?.to_string(),
    };
    let ws_cargo_path = join_workspace_rel_path(&ws_root, "Cargo.toml");

    // Load the requested manifest and any transitive `requires_blocks` on demand.
    let mut loaded: BTreeMap<String, BlockManifest> = BTreeMap::new();
    let mut stack = vec![request.block_id.clone()];
    while let Some(id) = stack.pop() {
        if loaded.contains_key(&id) {
            continue;
        }
        let manifest = catalog.load_manifest(&id)?;
        for req in &manifest.requires_blocks {
            if !loaded.contains_key(req) {
                stack.push(req.clone());
            }
        }
        loaded.insert(id, manifest);
    }
    let closure = resolve_closure(&loaded, &request.block_id)?;

    let local_view = workspace.scan_local_owners_in_workspace(&request.target, &ws_root)?;
    let existing_wiring = workspace.inspect_workspace_wiring(&ws_root)?;
    let existing_lock = workspace.read_lock()?;
    let mut updated_lock = existing_lock.clone();
    if updated_lock.schema_version == 0 {
        updated_lock.schema_version = 1;
    }

    let mut operations: Vec<PlannedOp> = Vec::new();
    let mut conflicts: Vec<InstallConflict> = Vec::new();
    let mut warnings: Vec<String> = index.warnings.clone();
    let mut new_members: Vec<String> = Vec::new();
    let mut new_ws_deps: Vec<WorkspaceDepSpec> = Vec::new();
    let mut new_owners: Vec<OwnerEntrySpec> = Vec::new();
    let mut new_owner_slots: Vec<(String, String, String)> = Vec::new();
    let mut resolved_packages: Vec<ResolvedPackagePin> = Vec::new();
    let mut planned_crate_packages: BTreeMap<String, CratePackageObserved> = BTreeMap::new();
    let mut planned_crate_dep_edges: BTreeMap<String, Vec<CrateDepObserved>> = BTreeMap::new();
    struct PlannedBlockManagedCrates {
        block_id: String,
        crates: Vec<(String, String)>,
        use_kernel_port: bool,
    }
    let mut planned_managed_crates_by_block: Vec<PlannedBlockManagedCrates> = Vec::new();
    let mut any_preflight_blocked = false;

    let closure_keys: BTreeSet<String> = closure
        .iter()
        .map(|b| BlocksLock::key(&request.target, &b.id))
        .collect();
    let mut replaced_members: BTreeSet<String> = BTreeSet::new();
    for key in &closure_keys {
        if let Some(prev) = existing_lock.blocks.get(key)
            && normalize_workspace_root(&prev.workspace_root) == ws_root
        {
            for member in &prev.installed_members {
                if !member.is_empty() {
                    replaced_members.insert(normalize_repo_rel_path(member));
                }
            }
            if !prev.owner_crate_path.is_empty() {
                replaced_members.insert(normalize_repo_rel_path(&prev.owner_crate_path));
            }
        }
    }

    // Validate path hygiene, unbound manifest digests, AND single-winner catalog identity
    // coherence across ALL existing lock rows in ALL workspace roots (not just the touched root!)
    // BEFORE planning or writing. This ensures two workspace roots can never end up bound to
    // conflicting versions or policies of the same block ID under the active single-winner
    // catalog resolver, and prevents silent policy fallback on missing `manifest_sha256` or
    // omitted `--extra-catalog`.
    let ws_physical_key = workspace.resolve_physical_path_key(&ws_root)?;
    let target_lock_key = BlocksLock::key(&request.target, &request.block_id);
    let mut lock_manifests: BTreeMap<String, BlockManifest> = BTreeMap::new();
    let mut ownership_by_key: BTreeMap<String, LockOwnership> = BTreeMap::new();
    for (k, locked) in &existing_lock.blocks {
        let hygiene_issues = validate_locked_paths_hygiene(k, locked);
        if !hygiene_issues.is_empty() {
            conflicts.extend(hygiene_issues);
            continue;
        }
        let resolved_manifest = if let Some(m) = loaded.get(&locked.id) {
            Some(m)
        } else {
            if !lock_manifests.contains_key(&locked.id) {
                match catalog.load_manifest(&locked.id) {
                    Ok(manifest) => {
                        lock_manifests.insert(locked.id.clone(), manifest);
                    }
                    Err(err) => {
                        if locked.manifest_sha256.is_empty()
                            || !is_valid_sha256_hex(&locked.manifest_sha256)
                        {
                            conflicts.push(InstallConflict {
                                path: LOCK_REL_PATH.into(),
                                code: "unbound_manifest_digest".into(),
                                message: format!(
                                    "unbound_manifest_digest: existing locked block '{k}' in workspace '{}' is missing a valid manifest_sha256 digest ('{}'); reinstall or rebind '{k}' explicitly before modifying the workspace",
                                    locked.workspace_root, locked.manifest_sha256
                                ),
                            });
                        }
                        conflicts.push(InstallConflict {
                            path: LOCK_REL_PATH.into(),
                            code: "missing_lock_block_manifest".into(),
                            message: format!(
                                "existing locked block '{}' in workspace '{}' cannot be loaded from active catalogs ({err}); supply the required --extra-catalog before modifying this workspace",
                                locked.id, locked.workspace_root
                            ),
                        });
                    }
                }
            }
            lock_manifests.get(&locked.id)
        };

        if let Some(resolved) = resolved_manifest {
            if !closure_keys.contains(k) {
                // Retained (non-closure) existing lock row in ANY workspace root: run the exact
                // shared identity validator (strict SemVer on `version` & `reference_version`,
                // `unbound_manifest_digest`, `reference_version == package_version`, provenance,
                // mode, owner, members, features) so cross-root drift fails closed before writes.
                for (code, reason) in
                    validate_lock_row_identity_against_manifest(k, locked, resolved)
                {
                    conflicts.push(InstallConflict {
                        path: LOCK_REL_PATH.into(),
                        code: code.into(),
                        message: format!(
                            "retained locked block '{k}' in workspace '{}' does not match active catalog manifest for '{}': {reason}",
                            locked.workspace_root, locked.id
                        ),
                    });
                }
            } else if k == &target_lock_key {
                // Explicitly targeted lock row: allow reinstalling/repairing broken SemVer,
                // `reference_version`, or `manifest_sha256`, while STILL refusing silent fallback
                // from an external/project-local overlay to stock stack catalog when
                // `--extra-catalog` is omitted.
                let manifest_hash_changed = resolved.manifest_sha256 != locked.manifest_sha256;
                let silent_stack_fallback = locked.source_kind != CatalogSourceKind::Stack
                    && resolved.provenance.source_kind == CatalogSourceKind::Stack
                    && (resolved.version != locked.version || manifest_hash_changed);
                if silent_stack_fallback {
                    conflicts.push(InstallConflict {
                        path: LOCK_REL_PATH.into(),
                        code: "catalog_manifest_mismatch".into(),
                        message: format!(
                            "locked block '{k}' ({}@{} from '{}') does not match active catalog resolution ({}@{} from '{}'); refusing silent catalog fallback (supply the matching --extra-catalog)",
                            locked.id,
                            locked.version,
                            locked.source_kind.as_str(),
                            resolved.id,
                            resolved.version,
                            resolved.provenance.source_kind.as_str()
                        ),
                    });
                }
            } else {
                // Already-locked transitive dependency in closure:
                // - Reject missing/invalid `manifest_sha256`.
                // - Strictly parse `locked.version` (and `locked.reference_version` if present)
                //   with `Version::parse_semver` (NEVER falling back to lexical comparison).
                // - Refuse silent stack fallback, downgrades, or same-version policy/pin drift.
                if locked.manifest_sha256.is_empty()
                    || !is_valid_sha256_hex(&locked.manifest_sha256)
                {
                    conflicts.push(InstallConflict {
                        path: LOCK_REL_PATH.into(),
                        code: "unbound_manifest_digest".into(),
                        message: format!(
                            "unbound_manifest_digest: existing locked block '{k}' in workspace '{}' is missing a valid manifest_sha256 digest ('{}'); reinstall or rebind '{k}' explicitly before modifying the workspace",
                            locked.workspace_root, locked.manifest_sha256
                        ),
                    });
                } else {
                    let manifest_hash_changed = resolved.manifest_sha256 != locked.manifest_sha256;
                    let silent_stack_fallback = locked.source_kind != CatalogSourceKind::Stack
                        && resolved.provenance.source_kind == CatalogSourceKind::Stack
                        && (resolved.version != locked.version || manifest_hash_changed);
                    if silent_stack_fallback {
                        conflicts.push(InstallConflict {
                            path: LOCK_REL_PATH.into(),
                            code: "catalog_manifest_mismatch".into(),
                            message: format!(
                                "locked block '{k}' ({}@{} from '{}') does not match active catalog resolution ({}@{} from '{}'); refusing silent catalog fallback (supply the matching --extra-catalog)",
                                locked.id,
                                locked.version,
                                locked.source_kind.as_str(),
                                resolved.id,
                                resolved.version,
                                resolved.provenance.source_kind.as_str()
                            ),
                        });
                    } else if let Err(err) = Version::parse_semver(&locked.version) {
                        conflicts.push(InstallConflict {
                            path: LOCK_REL_PATH.into(),
                            code: "invalid_lock_semver".into(),
                            message: format!(
                                "locked transitive dependency '{k}' has invalid SemVer version '{}': {err}; reinstall '{k}' explicitly to repair",
                                locked.version
                            ),
                        });
                    } else if let Some(lv) = locked.reference_version.as_deref()
                        && let Err(err) = Version::parse_semver(lv)
                    {
                        conflicts.push(InstallConflict {
                            path: LOCK_REL_PATH.into(),
                            code: "invalid_lock_semver".into(),
                            message: format!(
                                "locked transitive dependency '{k}' has invalid SemVer reference_version '{lv}': {err}; reinstall '{k}' explicitly to repair"
                            ),
                        });
                    } else if let (Ok(resolved_ver), Ok(locked_ver)) = (
                        Version::parse_semver(&resolved.version),
                        Version::parse_semver(&locked.version),
                    ) {
                        let ver_cmp = resolved_ver.cmp(&locked_ver);
                        let ref_ver_drift = ver_cmp == std::cmp::Ordering::Equal
                            && locked.mode == InstallMode::Reference
                            && resolved
                                .reference
                                .as_ref()
                                .map(|r| r.package_version.as_str())
                                != locked.reference_version.as_deref();
                        if ver_cmp == std::cmp::Ordering::Less
                            || (ver_cmp == std::cmp::Ordering::Equal
                                && (manifest_hash_changed || ref_ver_drift))
                        {
                            conflicts.push(InstallConflict {
                                path: LOCK_REL_PATH.into(),
                                code: "catalog_manifest_mismatch".into(),
                                message: format!(
                                    "locked block '{k}' ({}@{} from '{}') does not match active catalog resolution ({}@{} from '{}'); refusing silent downgrade or policy drift (supply the matching --extra-catalog)",
                                    locked.id,
                                    locked.version,
                                    locked.source_kind.as_str(),
                                    resolved.id,
                                    resolved.version,
                                    resolved.provenance.source_kind.as_str()
                                ),
                            });
                        }
                    }
                }
            }
        }
        ownership_by_key.insert(
            k.clone(),
            LockOwnership::from_raw_with_workspace(
                &locked.normalized_crate_paths(),
                &locked.normalized_file_paths(),
                workspace,
            )?,
        );
    }

    if !conflicts.is_empty() {
        let mut plan = BlockInstallPlan {
            target: request.target.clone(),
            workspace_root: ws_root,
            requested_block: request.block_id.clone(),
            catalog_snapshot: index.index_sha256,
            resolved_packages,
            summary: Default::default(),
            operations,
            conflicts,
            warnings,
        };
        plan.finalize();
        return Ok(plan);
    }

    if !existing_wiring.malformed_manifests.is_empty() {
        for malformed in &existing_wiring.malformed_manifests {
            conflicts.push(InstallConflict {
                path: ws_cargo_path.clone(),
                code: "malformed_manifest".into(),
                message: format!("malformed or unreadable workspace manifest: {malformed}"),
            });
        }
        let mut plan = BlockInstallPlan {
            target: request.target.clone(),
            workspace_root: ws_root,
            requested_block: request.block_id.clone(),
            catalog_snapshot: index.index_sha256,
            resolved_packages,
            summary: Default::default(),
            operations,
            conflicts,
            warnings,
        };
        plan.finalize();
        return Ok(plan);
    }

    // Fail closed BEFORE any writes if the pre-existing workspace or any external local path
    // crate already contains a Cargo dependency cycle (matches `cargo metadata` & `verify`).
    let mut preflight_cycles = Vec::new();
    verify_workspace_dependency_cycles(&ws_root, &existing_wiring, &mut preflight_cycles);
    if !preflight_cycles.is_empty() {
        for message in preflight_cycles {
            conflicts.push(InstallConflict {
                path: ws_cargo_path.clone(),
                code: "dependency_cycle".into(),
                message,
            });
        }
        let mut plan = BlockInstallPlan {
            target: request.target.clone(),
            workspace_root: ws_root,
            requested_block: request.block_id.clone(),
            catalog_snapshot: index.index_sha256,
            resolved_packages,
            summary: Default::default(),
            operations,
            conflicts,
            warnings,
        };
        plan.finalize();
        return Ok(plan);
    }

    for &block in &closure {
        validate_block_compatibility(
            block,
            request,
            &existing_wiring,
            &ws_root,
            &replaced_members,
        )?;

        if block.language != "rust" {
            return Err(HachiError::InvalidArgument(format!(
                "Rust pilot installer supports language 'rust' only (got '{}' for '{}')",
                block.language, block.id
            )));
        }

        let is_requested_block = block.id == request.block_id;
        let slot = block.slot_for_target(&request.target);
        let owner_key = format!("{slot}-{}", block.layer);
        let lock_key = BlocksLock::key(&request.target, &block.id);

        // Distinguish explicitly requested root blocks from transitive dependencies:
        // - Explicitly requested block honors exact `request.mode` (preserving explicit
        //   `mode_mismatch` rejection when switching an already-installed block's mode).
        // - Transitive dependency ALREADY installed for `(target, physical workspace_root)` in a
        //   supported mode preserves its existing mode (and locked source/pin/features) instead
        //   of being forced into the parent block's mode.
        // - Transitive dependency NOT yet installed uses `request.mode` only when supported by
        //   its manifest (otherwise its own `default_mode`).
        let requested_mode_for_block = if is_requested_block {
            request.mode
        } else if let Some(prev) = existing_lock.blocks.get(&lock_key)
            && workspace
                .resolve_physical_path_key(&normalize_workspace_root(&prev.workspace_root))?
                .same_target(&ws_physical_key)
            && block.supported_modes.contains(&prev.mode)
        {
            Some(prev.mode)
        } else {
            request.mode.filter(|m| block.supported_modes.contains(m))
        };
        let mode = block
            .resolve_mode(requested_mode_for_block)
            .map_err(HachiError::InvalidArgument)?;

        // Fail closed on in-place `workspace_root` reassignment OR mode changes
        // (`reference <-> copy`) so previously locked workspaces, stale external deps,
        // workspace edges, and owns_external entries are never orphaned silently.
        let mut preflight_blocked = false;
        if let Some(prev) = existing_lock.blocks.get(&lock_key) {
            if normalize_workspace_root(&prev.workspace_root) != ws_root {
                preflight_blocked = true;
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "workspace_root_conflict".into(),
                    message: format!(
                        "block '{}' for target '{}' is already installed under workspace_root '{}'; refusing silent reassignment to '{}' (remove or migrate '{}' first rather than orphaning its generated files and Cargo wiring)",
                        block.id, request.target, prev.workspace_root, ws_root, prev.workspace_root
                    ),
                });
            }
            if prev.mode != mode {
                preflight_blocked = true;
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "mode_mismatch".into(),
                    message: format!(
                        "block '{}' is already installed on '{}' in '{}' mode; refusing silent switch to '{}' mode without explicit removal/migration",
                        block.id,
                        request.target,
                        prev.mode.as_str(),
                        mode.as_str()
                    ),
                });
            }
        }

        // Reuse existing `shared-kernel-domain` ONLY after exact canonical package, path, and
        // exported required-port checks pass; fail helpfully before writes on misconfigured or
        // incompatible kernel crates instead of installing broken Cargo wiring.
        let kernel_decision =
            evaluate_kernel_port_for_block(workspace, &ws_root, &existing_wiring, block)?;
        let use_kernel_port = match &kernel_decision {
            KernelPortDecision::Compatible => true,
            KernelPortDecision::Absent | KernelPortDecision::NotApplicable => false,
            KernelPortDecision::InvalidConfig { path, message } => {
                preflight_blocked = true;
                conflicts.push(InstallConflict {
                    path: path.clone(),
                    code: "invalid_kernel_domain".into(),
                    message: message.clone(),
                });
                existing_lock
                    .blocks
                    .get(&lock_key)
                    .map(|prev| prev.used_kernel_port)
                    .unwrap_or(false)
            }
            KernelPortDecision::IncompatiblePort { path, message } => {
                preflight_blocked = true;
                conflicts.push(InstallConflict {
                    path: path.clone(),
                    code: "incompatible_kernel_port".into(),
                    message: message.clone(),
                });
                existing_lock
                    .blocks
                    .get(&lock_key)
                    .map(|prev| prev.used_kernel_port)
                    .unwrap_or(false)
            }
        };

        // Fail closed on in-place `used_kernel_port` drift in BOTH directions (standalone ->
        // kernel appears, or kernel -> kernel disappears) before writing any files so obsolete
        // local domain crates or kernel dependencies are never orphaned silently.
        if let Some(prev) = existing_lock.blocks.get(&lock_key)
            && prev.used_kernel_port != use_kernel_port
        {
            preflight_blocked = true;
            let transition = if use_kernel_port {
                "standalone local domain crate -> shared-kernel-domain reuse"
            } else {
                "shared-kernel-domain reuse -> standalone local domain crate"
            };
            conflicts.push(InstallConflict {
                path: LOCK_REL_PATH.into(),
                code: "kernel_port_mismatch".into(),
                message: format!(
                    "block '{}' is already installed on '{}' with used_kernel_port={}; refusing silent switch ({transition}) without explicit removal/migration because obsolete crates or workspace dependencies would be orphaned",
                    block.id, request.target, prev.used_kernel_port
                ),
            });
        }

        // Fail closed on unsupported `[workspace.package].edition` (e.g. `"2015"` or non-string)
        // before generating crates that inherit `edition.workspace = true`.
        for message in validate_workspace_package_edition(&ws_root, &block.id, &existing_wiring) {
            preflight_blocked = true;
            conflicts.push(InstallConflict {
                path: ws_cargo_path.clone(),
                code: "unsupported_workspace_edition".into(),
                message,
            });
        }

        // Fail closed BEFORE any writes if ANY planned managed crate path intersects another
        // lock entry (`other_key != lock_key`) logically OR physically (case-insensitive mount /
        // symlink aliases), preventing two lock keys from owning the same generated crates.
        let mut planned_crate_paths = BTreeSet::new();
        if !use_kernel_port && !block.port_copy_files.is_empty() {
            planned_crate_paths.insert(block.rust_crate_rel_dir(&ws_root, &slot, "domain"));
        }
        planned_crate_paths.insert(block.rust_crate_rel_dir(&ws_root, &slot, &block.layer));
        let planned_crate_ownership = LockOwnership::from_raw_with_workspace(
            &planned_crate_paths,
            &BTreeSet::new(),
            workspace,
        )?;
        for (conflict_path, message) in validate_managed_path_overlaps_for_install(
            &lock_key,
            &planned_crate_ownership,
            &ownership_by_key,
        ) {
            preflight_blocked = true;
            conflicts.push(InstallConflict {
                path: conflict_path,
                code: "managed_path_overlap".into(),
                message,
            });
        }

        if preflight_blocked {
            any_preflight_blocked = true;
            continue;
        }

        let needs_distribution = (!use_kernel_port && !block.port_copy_files.is_empty())
            || match mode {
                InstallMode::Copy => {
                    let mappings = if use_kernel_port && !block.kernel_copy_files.is_empty() {
                        &block.kernel_copy_files
                    } else {
                        &block.copy_files
                    };
                    mappings.iter().any(|m| m.from == CopySource::Distribution)
                }
                InstallMode::Reference => block
                    .reference
                    .as_ref()
                    .map(|r| {
                        let files = if use_kernel_port && !r.kernel_facade_files.is_empty() {
                            &r.kernel_facade_files
                        } else {
                            &r.facade_files
                        };
                        files.iter().any(|m| m.from == CopySource::Distribution)
                    })
                    .unwrap_or(false),
                InstallMode::Create => false,
            };
        verify_block_integrity(catalog, digest, block, needs_distribution)?;

        // Check incompatible existing external crate owners (e.g. existing `reqwest` in `shared/http/infrastructure`),
        // normalizing Cargo `_` / `-` names and scanning both physical owners in `ws_root` and all effective workspace member edges.
        let own_member = format!("crates/shared/{slot}/{}", block.layer);
        for (conflict_path, message) in validate_incompatible_external_owners(
            &ws_root,
            &request.target,
            &slot,
            &own_member,
            &block.id,
            &block.incompatible_external_owners,
            &local_view.owners,
            &existing_wiring,
        ) {
            conflicts.push(InstallConflict {
                path: conflict_path,
                code: "incompatible_owner".into(),
                message,
            });
        }

        if use_kernel_port {
            warnings.push(format!(
                "reusing existing shared-kernel-domain port for '{}' in {} (no duplicate domain crate generated)",
                block.id, ws_root
            ));
        }

        // Validate generated crate file mappings BEFORE staging planned files: every generated
        // Rust crate MUST provide `src/lib.rs` and MUST NOT target reserved `Cargo.toml`.
        for (conflict_path, code, message) in
            validate_generated_crate_file_mappings(&ws_root, block, &slot, mode, use_kernel_port)
        {
            conflicts.push(InstallConflict {
                path: conflict_path,
                code,
                message,
            });
        }

        // Record normalized NOTICE attribution digest (shared identically with `verify`).
        let notice_sha256 =
            resolve_expected_notice_sha256(block).map_err(HachiError::InvalidManifest)?;

        let mut block_installed_members: Vec<String> = Vec::new();
        let mut block_locked_files: Vec<LockedFile> = Vec::new();
        let mut planned_files: BTreeMap<String, String> = BTreeMap::new();

        // 1. If NOT reusing an existing kernel port, install the pure zero-dep `domain` port in `copy` mode!
        let mut managed_crates: Vec<(String, String)> = Vec::new();
        let domain_pkg_name = if use_kernel_port {
            let domain_member = format!("crates/shared/{slot}/domain");
            let domain_pkg = BlockManifest::rust_package_name(&slot, "domain");
            for (conflict_path, message) in validate_kernel_reuse_no_duplicate_local_domain(
                &ws_root,
                &domain_member,
                &domain_pkg,
                &block.id,
                &existing_wiring,
            ) {
                conflicts.push(InstallConflict {
                    path: conflict_path,
                    code: "duplicate_local_domain".into(),
                    message,
                });
            }
            if !existing_wiring
                .workspace_dep_keys
                .contains_key("shared-kernel-domain")
            {
                new_ws_deps.push(WorkspaceDepSpec::LocalPath {
                    name: "shared-kernel-domain".to_string(),
                    rel_path: relative_path_to_canonical_kernel(&ws_root),
                });
            }
            "shared-kernel-domain".to_string()
        } else {
            let domain_member = format!("crates/shared/{slot}/domain");
            let domain_dir = block.rust_crate_rel_dir(&ws_root, &slot, "domain");
            let domain_pkg = BlockManifest::rust_package_name(&slot, "domain");
            let domain_lib = BlockManifest::rust_lib_name(&slot, "domain");

            if !block.port_copy_files.is_empty() {
                if let Some(existing_ws_dep) = existing_wiring.workspace_dep_keys.get(&domain_pkg) {
                    for message in validate_local_workspace_dep(
                        &ws_root,
                        &domain_pkg,
                        &domain_member,
                        &block.id,
                        existing_ws_dep,
                    ) {
                        conflicts.push(InstallConflict {
                            path: ws_cargo_path.clone(),
                            code: "workspace_dep_conflict".into(),
                            message,
                        });
                    }
                }
                managed_crates.push((domain_member.clone(), domain_pkg.clone()));

                for mapping in &block.port_copy_files {
                    let norm_dest = normalize_repo_rel_path(&mapping.dest);
                    if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
                        continue;
                    }
                    let bytes = read_verified_mapped_source(catalog, digest, block, mapping)?;
                    let text = String::from_utf8(bytes).map_err(|_| {
                        HachiError::InvalidManifest(format!(
                            "non-UTF-8 port file '{}'",
                            mapping.source
                        ))
                    })?;
                    planned_files.insert(format!("{domain_dir}/{norm_dest}"), text);
                }
                let dom_cargo = workspace.render_canonical_crate_cargo_toml(
                    &domain_pkg,
                    &domain_lib,
                    &existing_wiring.workspace_package,
                    &block.msrv,
                    &[],
                )?;
                planned_files.insert(format!("{domain_dir}/Cargo.toml"), dom_cargo);

                new_members.push(domain_member.clone());
                block_installed_members.push(domain_member.clone());
                planned_crate_packages.insert(
                    domain_member.clone(),
                    projected_generated_crate_package(
                        &domain_pkg,
                        &existing_wiring.workspace_package,
                        &block.msrv,
                    ),
                );
                planned_crate_dep_edges.insert(domain_member.clone(), Vec::new());
                new_ws_deps.push(WorkspaceDepSpec::LocalPath {
                    name: domain_pkg.clone(),
                    rel_path: domain_member,
                });
            }
            domain_pkg
        };
        let domain_crate_ident = domain_pkg_name.replace('-', "_");

        // 2. Install the infrastructure/presentation owning crate (`crates/shared/<slot>/<layer>/`)
        let infra_member = format!("crates/shared/{slot}/{}", block.layer);
        let infra_dir = block.rust_crate_rel_dir(&ws_root, &slot, &block.layer);
        let infra_pkg = BlockManifest::rust_package_name(&slot, &block.layer);
        let infra_lib = BlockManifest::rust_lib_name(&slot, &block.layer);

        if let Some(existing_ws_dep) = existing_wiring.workspace_dep_keys.get(&infra_pkg) {
            for message in validate_local_workspace_dep(
                &ws_root,
                &infra_pkg,
                &infra_member,
                &block.id,
                existing_ws_dep,
            ) {
                conflicts.push(InstallConflict {
                    path: ws_cargo_path.clone(),
                    code: "workspace_dep_conflict".into(),
                    message,
                });
            }
        }
        managed_crates.push((infra_member.clone(), infra_pkg.clone()));

        let managed_refs: Vec<(&str, &str)> = managed_crates
            .iter()
            .map(|(m, p)| (m.as_str(), p.as_str()))
            .collect();
        for (conflict_path, message) in validate_managed_package_name_collisions(
            &ws_root,
            &managed_refs,
            use_kernel_port,
            &block.id,
            &existing_wiring,
        ) {
            conflicts.push(InstallConflict {
                path: conflict_path,
                code: "duplicate_package_name".into(),
                message,
            });
        }
        planned_managed_crates_by_block.push(PlannedBlockManagedCrates {
            block_id: block.id.clone(),
            crates: managed_crates,
            use_kernel_port,
        });

        new_members.push(infra_member.clone());
        block_installed_members.push(infra_member.clone());
        planned_crate_packages.insert(
            infra_member.clone(),
            projected_generated_crate_package(
                &infra_pkg,
                &existing_wiring.workspace_package,
                &block.msrv,
            ),
        );
        new_ws_deps.push(WorkspaceDepSpec::LocalPath {
            name: infra_pkg.clone(),
            rel_path: infra_member.clone(),
        });

        let mut owns_external = block.wraps_external.clone();
        let mut ref_pkg_name: Option<String> = None;
        let mut ref_pkg_version: Option<String> = None;
        let mut ref_source_kind: Option<String> = None;
        let mut ref_git_url: Option<String> = None;
        let mut ref_default_features: Option<bool> = None;
        let mut resolved_features: Vec<String> = Vec::new();
        let mut resolved_feature_set: BTreeSet<String> = BTreeSet::new();
        let mut resolved_target_gated: BTreeMap<String, String> = BTreeMap::new();

        // Scope caller-requested `--feature` flags strictly to the explicitly requested block
        // (never blindly forwarding them onto transitive closure dependencies).
        let block_requested_features: &[String] = if is_requested_block {
            &request.requested_features
        } else {
            &[]
        };

        match mode {
            InstallMode::Reference => {
                let spec = block.reference.as_ref().ok_or_else(|| {
                    HachiError::InvalidArgument(format!(
                        "block '{}' lacks a [reference] specification",
                        block.id
                    ))
                })?;

                // Validate requested features against the union of `[reference].optional_features`
                // and `[reference.target_gated_features]` (shared helper with `verify`).
                for feat in block_requested_features {
                    if !spec.declares_feature(feat) {
                        return Err(HachiError::InvalidArgument(format!(
                            "block '{}' does not declare optional feature '{feat}' (available: [{}])",
                            block.id,
                            spec.declared_features().join(", ")
                        )));
                    }
                }

                // Union with previously locked features AND revalidate every retained feature against
                // the new manifest version's declared features on upgrades.
                let mut combined_features: BTreeSet<String> = BTreeSet::new();
                if let Some(prev) = existing_lock.blocks.get(&lock_key) {
                    for prior_feat in &prev.reference_features {
                        if !spec.declares_feature(prior_feat) {
                            return Err(HachiError::InvalidArgument(format!(
                                "previously locked feature '{prior_feat}' on block '{}' is no longer declared in version {} (available: [{}])",
                                block.id,
                                block.version,
                                spec.declared_features().join(", ")
                            )));
                        }
                        combined_features.insert(prior_feat.clone());
                    }
                }
                combined_features.extend(block_requested_features.iter().cloned());

                let mut normal_feats = Vec::new();
                let mut target_feats: BTreeMap<String, Vec<String>> = BTreeMap::new();
                for feat in &combined_features {
                    if let Some(cfg) = spec.target_gated_features.get(feat) {
                        target_feats
                            .entry(cfg.clone())
                            .or_default()
                            .push(feat.clone());
                        resolved_target_gated.insert(feat.clone(), cfg.clone());
                    } else {
                        normal_feats.push(feat.clone());
                    }
                }
                resolved_features = combined_features.iter().cloned().collect();
                resolved_feature_set = combined_features;

                // Pin common version/git with default-features = false in [workspace.dependencies].
                // Scope parent-only `--reference-source` and `--reference-git-url` overrides
                // strictly to the explicitly requested block; transitive dependencies preserve
                // their existing locked source/URL or fall back to their own catalog provenance.
                let explicit_reference_source = if is_requested_block {
                    request.reference_source
                } else {
                    None
                };
                let explicit_git_override = if is_requested_block {
                    request.reference_git_override.as_deref()
                } else {
                    None
                };
                if explicit_reference_source == Some(ReferenceSourceMode::VersionPin)
                    && explicit_git_override.is_some()
                {
                    return Err(HachiError::InvalidArgument(
                        "cannot combine --reference-source version with --reference-git-url".into(),
                    ));
                }
                let prev_ref = existing_lock
                    .blocks
                    .get(&lock_key)
                    .filter(|p| p.mode == InstallMode::Reference);
                let effective_source = if explicit_git_override.is_some() {
                    ReferenceSourceMode::GitRev
                } else if let Some(explicit) = explicit_reference_source {
                    explicit
                } else if prev_ref.and_then(|p| p.reference_source_kind.as_deref())
                    == Some("version")
                {
                    ReferenceSourceMode::VersionPin
                } else {
                    ReferenceSourceMode::GitRev
                };

                let (ver, git, rev) = match effective_source {
                    ReferenceSourceMode::GitRev => {
                        let effective_git = if let Some(override_url) = explicit_git_override {
                            override_url.to_string()
                        } else if let Some(prev_git) = prev_ref
                            .filter(|p| p.reference_source_kind.as_deref() != Some("version"))
                            .and_then(|p| p.reference_git_url.as_deref())
                        {
                            prev_git.to_string()
                        } else {
                            block.provenance.repo.clone()
                        };
                        if let Err(reason) = validate_cargo_git_url(&effective_git) {
                            return Err(HachiError::InvalidArgument(format!(
                                "invalid reference git URL '{effective_git}' for block '{}': {reason}",
                                block.id
                            )));
                        }
                        if let Some(prev) = prev_ref {
                            let prev_kind =
                                prev.reference_source_kind.as_deref().unwrap_or("git-rev");
                            if prev_kind == "version" {
                                warnings.push(format!(
                                    "migrating reference source for '{}' from version pin to git '{}'",
                                    block.id, effective_git
                                ));
                            } else if let Some(prev_url) = prev.reference_git_url.as_deref()
                                && prev_url != effective_git
                            {
                                warnings.push(format!(
                                    "migrating reference git URL for '{}' from '{}' to '{}'",
                                    block.id, prev_url, effective_git
                                ));
                            }
                        }
                        ref_source_kind = Some("git-rev".into());
                        ref_git_url = Some(effective_git.clone());
                        (
                            None,
                            Some(effective_git),
                            Some(block.provenance.rev.clone()),
                        )
                    }
                    ReferenceSourceMode::VersionPin => {
                        if let Some(prev) = prev_ref
                            && prev.reference_source_kind.as_deref() != Some("version")
                        {
                            warnings.push(format!(
                                "migrating reference source for '{}' from git to version '={}'",
                                block.id, spec.package_version
                            ));
                        }
                        ref_source_kind = Some("version".into());
                        (Some(format!("={}", spec.package_version)), None, None)
                    }
                };
                ref_default_features = Some(spec.default_features);

                // Fail closed BEFORE writing any files if `[workspace.dependencies].<ref_pkg>`
                // has ANY conflicting source selector (`tag`, `branch`, `path`, `version`,
                // `registry`, `registry-index`, mismatched `git`/`rev`, `package`, `features`, or
                // missing/enabled `default-features`), sharing the exact validator with `verify`.
                if let Some(existing_ws_dep) =
                    existing_wiring.workspace_dep_keys.get(&spec.package_name)
                {
                    let expected_pin = match (&ver, &git, &rev) {
                        (Some(v), _, _) => ExpectedReferencePin::Version {
                            version: v.as_str(),
                        },
                        (_, Some(g), Some(r)) => ExpectedReferencePin::GitRev {
                            git: g.as_str(),
                            rev: r.as_str(),
                        },
                        _ => ExpectedReferencePin::GitRev {
                            git: block.provenance.repo.as_str(),
                            rev: block.provenance.rev.as_str(),
                        },
                    };
                    let prev_ver_owned: Option<String> = existing_lock
                        .blocks
                        .get(&lock_key)
                        .filter(|p| {
                            p.mode == InstallMode::Reference
                                && p.reference_source_kind.as_deref() == Some("version")
                        })
                        .and_then(|prev| {
                            prev.reference_version.as_deref().map(|v| format!("={v}"))
                        });
                    let prev_locked_pin = existing_lock
                        .blocks
                        .get(&lock_key)
                        .filter(|p| p.mode == InstallMode::Reference)
                        .and_then(|prev| match prev.reference_source_kind.as_deref() {
                            Some("version") => prev_ver_owned
                                .as_deref()
                                .map(|v| ExpectedReferencePin::Version { version: v }),
                            _ => {
                                let pg = prev
                                    .reference_git_url
                                    .as_deref()
                                    .unwrap_or(prev.repo.as_str());
                                Some(ExpectedReferencePin::GitRev {
                                    git: pg,
                                    rev: prev.rev.as_str(),
                                })
                            }
                        });
                    let prev_locked_df = existing_lock
                        .blocks
                        .get(&lock_key)
                        .filter(|p| p.mode == InstallMode::Reference)
                        .and_then(|p| p.reference_default_features);
                    for message in validate_reference_workspace_dep(
                        &ws_root,
                        &spec.package_name,
                        &block.id,
                        expected_pin,
                        prev_locked_pin,
                        spec.default_features,
                        prev_locked_df,
                        existing_ws_dep,
                    ) {
                        conflicts.push(InstallConflict {
                            path: ws_cargo_path.clone(),
                            code: "workspace_dep_conflict".into(),
                            message,
                        });
                    }
                }

                // Fail closed BEFORE writing any files if ANY effective workspace member
                // (explicit, glob-matched, or implicit path-dep member) declares a forbidden
                // normal/dev/build edge on `spec.package_name` (or unauthorized owner features).
                let expected_normal_set: BTreeSet<String> = normal_feats.iter().cloned().collect();
                let expected_target_set: BTreeMap<String, BTreeSet<String>> = target_feats
                    .iter()
                    .map(|(cfg, fs)| (cfg.clone(), fs.iter().cloned().collect()))
                    .collect();
                for (conflict_path, message) in validate_reference_crate_edges(
                    &ws_root,
                    &infra_member,
                    &spec.package_name,
                    &expected_normal_set,
                    &expected_target_set,
                    false,
                    &existing_wiring,
                ) {
                    conflicts.push(InstallConflict {
                        path: conflict_path,
                        code: "reference_edge_conflict".into(),
                        message,
                    });
                }

                new_ws_deps.push(WorkspaceDepSpec::ExternalPinned {
                    name: spec.package_name.clone(),
                    version: ver,
                    git,
                    rev,
                    default_features: spec.default_features,
                });

                if !owns_external.contains(&spec.package_name) {
                    owns_external.push(spec.package_name.clone());
                }
                ref_pkg_name = Some(spec.package_name.clone());
                ref_pkg_version = Some(spec.package_version.clone());

                let mappings = if use_kernel_port && !spec.kernel_facade_files.is_empty() {
                    &spec.kernel_facade_files
                } else {
                    &spec.facade_files
                };
                if mappings.is_empty() {
                    return Err(HachiError::InvalidArgument(format!(
                        "block '{}' has no facade_files for reference mode",
                        block.id
                    )));
                }
                for mapping in mappings {
                    let norm_dest = normalize_repo_rel_path(&mapping.dest);
                    if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
                        continue;
                    }
                    let bytes = read_verified_mapped_source(catalog, digest, block, mapping)?;
                    let raw = String::from_utf8(bytes).map_err(|_| {
                        HachiError::InvalidManifest(format!(
                            "non-UTF-8 facade '{}'",
                            mapping.source
                        ))
                    })?;
                    let rendered = raw.replace("{{domain_crate}}", &domain_crate_ident);
                    planned_files.insert(format!("{infra_dir}/{norm_dest}"), rendered);
                }
            }
            InstallMode::Copy => {
                // Reject optional Cargo feature flags in `copy` mode (copy mode has no external
                // reference package dependency edge to carry Cargo feature flags).
                if let Some(bad_feat) = block_requested_features.first() {
                    return Err(HachiError::InvalidArgument(format!(
                        "block '{}' in copy mode does not accept Cargo feature '{bad_feat}'; use reference mode for optional Cargo features",
                        block.id
                    )));
                }
                // Share verify's exact stale external pin / edge check in install preflight BEFORE
                // any writes so unused external pins (e.g. `hachi-clock = "=0.1.0"`) fail closed
                // cleanly at preview & apply rather than installing and failing immediate verify.
                if let Some(spec) = block.reference.as_ref() {
                    for (conflict_path, message) in validate_copy_mode_no_stale_external_pin(
                        &ws_root,
                        &infra_member,
                        &spec.package_name,
                        &block.id,
                        &existing_wiring,
                    ) {
                        conflicts.push(InstallConflict {
                            path: conflict_path,
                            code: "stale_external_pin".into(),
                            message,
                        });
                    }
                }
                let mappings = if use_kernel_port && !block.kernel_copy_files.is_empty() {
                    &block.kernel_copy_files
                } else {
                    &block.copy_files
                };
                if mappings.is_empty() {
                    return Err(HachiError::InvalidArgument(format!(
                        "block '{}' has no copy_files for copy mode",
                        block.id
                    )));
                }
                for mapping in mappings {
                    let norm_dest = normalize_repo_rel_path(&mapping.dest);
                    if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
                        continue;
                    }
                    let bytes = read_verified_mapped_source(catalog, digest, block, mapping)?;
                    let raw = String::from_utf8(bytes).map_err(|_| {
                        HachiError::InvalidManifest(format!(
                            "non-UTF-8 copy source '{}'",
                            mapping.source
                        ))
                    })?;
                    let rendered = raw.replace("{{domain_crate}}", &domain_crate_ident);
                    planned_files.insert(format!("{infra_dir}/{norm_dest}"), rendered);
                }
            }
            InstallMode::Create => unreachable!(),
        }

        // Validate `<ws_root>/dependency-owners.toml` for legacy `external` vs `owns_external`
        // collisions, unrelated owner key hijacking, and incompatible external crate ownership
        // BEFORE any write!
        let expected_owns_set: BTreeSet<String> = owns_external.iter().cloned().collect();
        for (conflict_path, code, message) in validate_owner_registry_conflicts(
            &ws_root,
            &block.id,
            &owner_key,
            &infra_member,
            &infra_pkg,
            mode.as_str(),
            &expected_owns_set,
            &block.incompatible_external_owners,
            ref_pkg_name.as_deref(),
            notice_sha256.as_deref(),
            &existing_wiring,
            false,
        ) {
            conflicts.push(InstallConflict {
                path: conflict_path,
                code,
                message,
            });
        }

        let infra_edges = canonical_infra_dep_edges(
            &domain_pkg_name,
            mode,
            block.reference.as_ref(),
            &resolved_feature_set,
        );
        let observed_infra_edges: Vec<CrateDepObserved> = infra_edges
            .iter()
            .map(|e| CrateDepObserved {
                key: e.workspace_key.clone(),
                kind: CrateDepKind::Normal,
                workspace: true,
                features: e.features.clone(),
                target_cfg: e.target_cfg.clone(),
                ..Default::default()
            })
            .collect();
        planned_crate_dep_edges.insert(infra_member.clone(), observed_infra_edges);
        let infra_cargo = workspace.render_canonical_crate_cargo_toml(
            &infra_pkg,
            &infra_lib,
            &existing_wiring.workspace_package,
            &block.msrv,
            &infra_edges,
        )?;
        planned_files.insert(format!("{infra_dir}/Cargo.toml"), infra_cargo);

        // 3. Detect cross-lock managed path overlaps (logical AND physical aliases), local edits,
        //    and untracked files strictly before proposing any overwrite.
        //    For any previously locked managed file owned by this lock key (including managed
        //    `Cargo.toml` files), refuse BEFORE writing whenever `on_disk_sha256 != locked.base_sha256`.
        //    When pristine (`on_disk_sha256 == locked.base_sha256`), workspace-shape regeneration
        //    updates both disk bytes and lockfile baseline cleanly.
        let planned_file_paths: BTreeSet<String> = planned_files
            .keys()
            .map(|p| normalize_repo_rel_path(p))
            .collect();

        // Refuse upgrades/reinstalls that would drop or orphan ANY previously locked managed
        // file path, workspace member, or owner registry key (do NOT silently leave stale files,
        // members, or `[owners.<key>]` entries behind without explicit migration).
        if let Some(prev) = existing_lock.blocks.get(&lock_key) {
            if (!prev.owner_key.is_empty() && prev.owner_key != owner_key)
                || (!prev.slot.is_empty() && prev.slot != slot)
                || (!prev.owner_crate_path.is_empty() && prev.owner_crate_path != infra_member)
            {
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "orphaned_managed_artifacts".into(),
                    message: format!(
                        "upgrading/reinstalling block '{}' on '{}' would orphan previous owner '{}' (slot '{}', crate '{}') in favor of '{}' (slot '{}', crate '{}'); refuse dropping managed owners without explicit migration",
                        block.id,
                        request.target,
                        prev.owner_key,
                        prev.slot,
                        prev.owner_crate_path,
                        owner_key,
                        slot,
                        infra_member
                    ),
                });
            }
            let prev_members: BTreeSet<String> = prev
                .installed_members
                .iter()
                .filter(|m| !m.is_empty())
                .map(|m| normalize_repo_rel_path(m))
                .collect();
            let planned_members: BTreeSet<String> = block_installed_members
                .iter()
                .filter(|m| !m.is_empty())
                .map(|m| normalize_repo_rel_path(m))
                .collect();
            let dropped_members: Vec<&String> = prev_members.difference(&planned_members).collect();
            if !dropped_members.is_empty() {
                conflicts.push(InstallConflict {
                    path: ws_cargo_path.clone(),
                    code: "orphaned_managed_artifacts".into(),
                    message: format!(
                        "upgrading/reinstalling block '{}' on '{}' would orphan previously installed workspace member(s) {dropped_members:?}; refuse dropping managed workspace members without explicit migration",
                        block.id, request.target
                    ),
                });
            }
            let prev_files = prev.normalized_file_paths();
            let dropped_files: Vec<&String> = prev_files.difference(&planned_file_paths).collect();
            if !dropped_files.is_empty() {
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "orphaned_managed_artifacts".into(),
                    message: format!(
                        "upgrading/reinstalling block '{}' on '{}' would orphan previously locked managed file(s) {dropped_files:?}; refuse dropping managed files without explicit migration",
                        block.id, request.target
                    ),
                });
            }
        }

        let planned_full_ownership = LockOwnership::from_raw_with_workspace(
            &planned_crate_paths,
            &planned_file_paths,
            workspace,
        )?;
        for (conflict_path, message) in validate_managed_path_overlaps_for_install(
            &lock_key,
            &planned_full_ownership,
            &ownership_by_key,
        ) {
            conflicts.push(InstallConflict {
                path: conflict_path,
                code: "managed_path_overlap".into(),
                message,
            });
        }

        for (repo_path, content) in planned_files {
            let post_sha = digest.sha256_hex(content.as_bytes());
            let old = workspace.read_file(&repo_path)?;
            let pre_sha = old.as_deref().map(|s| digest.sha256_hex(s.as_bytes()));

            if let Some(existing_text) = old.as_deref() {
                let actual_sha = pre_sha.as_deref().unwrap_or_default();
                let norm_path = normalize_repo_rel_path(&repo_path);
                let cand_entry = OwnedPathEntry {
                    physical: Some(workspace.resolve_physical_path_key(&norm_path)?),
                    normalized: norm_path,
                };
                let owned_by_other = ownership_by_key
                    .iter()
                    .any(|(k, own)| k != &lock_key && own.contains_overlapping_file(&cand_entry));
                if owned_by_other {
                    // Already reported as `managed_path_overlap` above.
                } else if let Some((owner_block, base_sha)) =
                    existing_lock.find_file_base_sha256_for_key(&lock_key, &repo_path)
                {
                    if actual_sha != base_sha {
                        conflicts.push(InstallConflict {
                            path: repo_path.clone(),
                            code: "locally_modified".into(),
                            message: format!(
                                "refusing to overwrite locally edited file '{repo_path}' (installed by '{}'; expected base_sha256 {base_sha}, found {actual_sha})",
                                owner_block.id
                            ),
                        });
                    }
                } else if existing_text != content {
                    conflicts.push(InstallConflict {
                        path: repo_path.clone(),
                        code: "untracked_existing_file".into(),
                        message: format!(
                            "refusing to overwrite existing untracked file '{repo_path}' not tracked in .hachi/blocks.lock.toml"
                        ),
                    });
                }
            }

            let action = PlanAction::from_contents(old.as_deref(), &content);
            let diff = unified_diff(&repo_path, old.as_deref(), &content);
            let mut provenance = BTreeSet::new();
            provenance.insert(format!(
                "block:{}@{} ({})",
                block.id,
                block.version,
                mode.as_str()
            ));

            operations.push(PlannedOp {
                path: repo_path.clone(),
                action,
                owner_target: request.target.clone(),
                pre_sha256: pre_sha.clone(),
                base_sha256: pre_sha,
                post_sha256: post_sha.clone(),
                content,
                diff,
                provenance,
            });
            block_locked_files.push(LockedFile {
                path: repo_path,
                base_sha256: post_sha,
            });
        }

        new_owners.push(OwnerEntrySpec {
            owner_key: owner_key.clone(),
            crate_path: infra_member.clone(),
            package_name: infra_pkg.clone(),
            block_id: block.id.clone(),
            mode: mode.as_str().to_string(),
            owns_external,
            notice_sha256: notice_sha256.clone(),
        });
        new_owner_slots.push((owner_key.clone(), slot.clone(), block.layer.clone()));

        resolved_packages.push(ResolvedPackagePin {
            block_id: block.id.clone(),
            version: block.version.clone(),
            mode: mode.as_str().to_string(),
            slot: slot.clone(),
            used_kernel_port: use_kernel_port,
            repo: ref_git_url
                .clone()
                .unwrap_or_else(|| block.provenance.repo.clone()),
            rev: block.provenance.rev.clone(),
            distribution_tree_sha256: block.provenance.distribution_tree_sha256.clone(),
            package_name: ref_pkg_name.clone(),
            features: resolved_features.clone(),
        });

        ownership_by_key.insert(lock_key.clone(), planned_full_ownership);
        updated_lock.blocks.insert(
            lock_key,
            LockedBlock {
                id: block.id.clone(),
                version: block.version.clone(),
                manifest_sha256: block.manifest_sha256.clone(),
                target: request.target.clone(),
                workspace_root: ws_root.clone(),
                slot,
                capability: block.capability.clone(),
                mode,
                used_kernel_port: use_kernel_port,
                license: block.license.clone(),
                msrv: block.msrv.clone(),
                source_kind: block.provenance.source_kind,
                repo: block.provenance.repo.clone(),
                tag: block.provenance.tag.clone(),
                rev: block.provenance.rev.clone(),
                distribution_tree_sha256: block.provenance.distribution_tree_sha256.clone(),
                templates_tree_sha256: block.provenance.templates_tree_sha256.clone(),
                notice_sha256,
                update_policy: block.provenance.update_policy,
                reference_package: ref_pkg_name,
                reference_version: ref_pkg_version,
                reference_source_kind: ref_source_kind,
                reference_git_url: ref_git_url,
                reference_default_features: ref_default_features,
                reference_features: resolved_features,
                target_gated_features: resolved_target_gated,
                installed_members: block_installed_members,
                owner_key,
                owner_crate_path: infra_member,
                owner_package: infra_pkg,
                files: block_locked_files,
            },
        );
    }

    // Re-expand whenever planned literal members can interact with `[workspace].exclude`
    // (ancestor, equal, OR descendant exclude entries!) or workspace globs, then project the
    // FULL post-install workspace state (`proposed_wiring`) and run ONE unified shared
    // validation pipeline matching `verify` BEFORE ANY WRITES!
    if !any_preflight_blocked {
        let mut seen_conflicts: BTreeSet<(String, String, String)> = conflicts
            .iter()
            .map(|c| (c.path.clone(), c.code.clone(), c.message.clone()))
            .collect();
        let mut push_unique = |path: String, code: &str, message: String| {
            let key = (path.clone(), code.to_string(), message.clone());
            if seen_conflicts.insert(key) {
                conflicts.push(InstallConflict {
                    path,
                    code: code.to_string(),
                    message,
                });
            }
        };

        let needs_reexpansion = !new_members.is_empty()
            && (!existing_wiring.workspace_excludes.is_empty()
                || !existing_wiring.workspace_member_globs.is_empty()
                || !existing_wiring.workspace_default_member_globs.is_empty());

        let reexpanded_wiring_opt = if needs_reexpansion {
            let reexpanded =
                workspace.inspect_workspace_wiring_with_planned_members(&ws_root, &new_members)?;
            for malformed in &reexpanded.malformed_manifests {
                push_unique(
                    ws_cargo_path.clone(),
                    "malformed_manifest",
                    format!(
                        "adding planned literal member(s) un-excludes malformed workspace manifest/member: {malformed}"
                    ),
                );
            }
            Some(reexpanded)
        } else {
            None
        };
        let base_wiring = reexpanded_wiring_opt.as_ref().unwrap_or(&existing_wiring);

        // Reject duplicate owner keys within the same install closure before overlaying.
        let mut closure_owner_keys: BTreeMap<&str, &str> = BTreeMap::new();
        for spec in &new_owners {
            if let Some(&prev_block) = closure_owner_keys.get(spec.owner_key.as_str())
                && prev_block != spec.block_id.as_str()
            {
                let owners_path = join_workspace_rel_path(&ws_root, "dependency-owners.toml");
                push_unique(
                    owners_path,
                    "owner_registry_conflict",
                    format!(
                        "blocks '{prev_block}' and '{}' in the same install closure both claim owner key '{}'",
                        spec.block_id, spec.owner_key
                    ),
                );
            } else {
                closure_owner_keys.insert(spec.owner_key.as_str(), spec.block_id.as_str());
            }
        }

        // Reject conflicting final `[workspace.dependencies]` keys BEFORE overlaying into
        // `proposed_wiring` (e.g. a `[reference].package_name` colliding with a planned or
        // existing local managed crate name such as `shared-clock-infrastructure` or
        // `shared-clock-domain`, or two conflicting entries for the same dependency key).
        let mut planned_local_dep_names: BTreeMap<String, String> = BTreeMap::new();
        for (row_key, row_locked) in &updated_lock.blocks {
            let row_ws_root = normalize_workspace_root(&row_locked.workspace_root);
            let row_ws_phys = workspace.resolve_physical_path_key(&row_ws_root)?;
            if !row_ws_phys.same_target(&ws_physical_key) {
                continue;
            }
            if !row_locked.owner_package.is_empty() {
                planned_local_dep_names.insert(
                    row_locked.owner_package.replace('_', "-"),
                    format!("managed crate '{}' ({row_key})", row_locked.owner_package),
                );
            }
            if row_locked.used_kernel_port {
                planned_local_dep_names.insert(
                    "shared-kernel-domain".to_string(),
                    format!("reused 'shared-kernel-domain' ({row_key})"),
                );
            } else {
                let dom_pkg = BlockManifest::rust_package_name(&row_locked.slot, "domain");
                if row_locked
                    .installed_members
                    .iter()
                    .any(|m| m.ends_with("/domain"))
                {
                    planned_local_dep_names.insert(
                        dom_pkg.replace('_', "-"),
                        format!("managed crate '{dom_pkg}' ({row_key})"),
                    );
                }
            }
        }
        let mut seen_ws_dep_specs: BTreeMap<String, &WorkspaceDepSpec> = BTreeMap::new();
        let mut collided_dep_keys: BTreeSet<String> = BTreeSet::new();
        for spec in &new_ws_deps {
            let (dep_name, is_external) = match spec {
                WorkspaceDepSpec::LocalPath { name, .. } => (name.as_str(), false),
                WorkspaceDepSpec::ExternalPinned { name, .. } => (name.as_str(), true),
            };
            let norm_name = dep_name.replace('_', "-");
            if is_external
                && let Some(local_owner_desc) = planned_local_dep_names.get(&norm_name)
                && collided_dep_keys.insert(norm_name.clone())
            {
                push_unique(
                    ws_cargo_path.clone(),
                    "workspace_dep_key_collision",
                    format!(
                        "{ws_cargo_path} [workspace.dependencies] key '{dep_name}' from [reference].package_name collides with {local_owner_desc}"
                    ),
                );
            }
            if let Some(&prev_spec) = seen_ws_dep_specs.get(dep_name) {
                if prev_spec != spec && collided_dep_keys.insert(norm_name) {
                    push_unique(
                        ws_cargo_path.clone(),
                        "workspace_dep_key_collision",
                        format!(
                            "{ws_cargo_path} [workspace.dependencies] key '{dep_name}' has conflicting planned definitions ({prev_spec:?} vs {spec:?})"
                        ),
                    );
                }
            } else {
                seen_ws_dep_specs.insert(dep_name.to_string(), spec);
            }
        }
        for (row_key, row_locked) in &updated_lock.blocks {
            if row_locked.mode != InstallMode::Reference {
                continue;
            }
            let row_ws_root = normalize_workspace_root(&row_locked.workspace_root);
            let row_ws_phys = workspace.resolve_physical_path_key(&row_ws_root)?;
            if !row_ws_phys.same_target(&ws_physical_key) {
                continue;
            }
            if let Some(ref_pkg) = row_locked.reference_package.as_deref() {
                let norm_ref = ref_pkg.replace('_', "-");
                if let Some(local_owner_desc) = planned_local_dep_names.get(&norm_ref)
                    && collided_dep_keys.insert(norm_ref)
                {
                    push_unique(
                        ws_cargo_path.clone(),
                        "workspace_dep_key_collision",
                        format!(
                            "{ws_cargo_path} [workspace.dependencies] reference key '{ref_pkg}' ({row_key}) collides with {local_owner_desc}"
                        ),
                    );
                }
            }
        }

        let proposed_wiring = build_proposed_wiring(
            base_wiring,
            &replaced_members,
            &new_members,
            &new_ws_deps,
            &planned_crate_packages,
            &planned_crate_dep_edges,
            &new_owners,
        );

        let mut proposed_local_owners = local_view.owners.clone();
        for (spec, (_, slot, layer)) in new_owners.iter().zip(new_owner_slots.iter()) {
            proposed_local_owners.push(LocalOwner {
                target: request.target.clone(),
                workspace_root: ws_root.clone(),
                slot: slot.clone(),
                layer: layer.clone(),
                crate_path: join_workspace_rel_path(&ws_root, &spec.crate_path),
                package_name: spec.package_name.clone(),
                owns_external: spec.owns_external.clone(),
                source: "planned".into(),
                is_kernel_port: false,
            });
        }

        // Unified workspace-level validation on the FULL projected final workspace state
        // (existing, newly visible via un-exclusion, AND all planned/upgraded crates).
        for (conflict_path, message) in
            validate_missing_workspace_dependencies(&ws_root, &proposed_wiring)
        {
            push_unique(conflict_path, "missing_workspace_dependency", message);
        }
        for (conflict_path, message) in
            validate_all_workspace_package_collisions(&ws_root, &proposed_wiring)
        {
            push_unique(conflict_path, "duplicate_package_name", message);
        }
        for (conflict_path, message) in
            validate_all_workspace_inheritance(&ws_root, &proposed_wiring)
        {
            push_unique(conflict_path, "missing_workspace_inheritance", message);
        }
        let mut post_cycles = Vec::new();
        verify_workspace_dependency_cycles(&ws_root, &proposed_wiring, &mut post_cycles);
        for message in post_cycles {
            push_unique(ws_cargo_path.clone(), "dependency_cycle", message);
        }
        for entry in &planned_managed_crates_by_block {
            let managed_refs: Vec<(&str, &str)> = entry
                .crates
                .iter()
                .map(|(m, p)| (m.as_str(), p.as_str()))
                .collect();
            for (conflict_path, message) in validate_managed_package_name_collisions(
                &ws_root,
                &managed_refs,
                entry.use_kernel_port,
                &entry.block_id,
                &proposed_wiring,
            ) {
                push_unique(conflict_path, "duplicate_package_name", message);
            }
        }

        let planned_paths: Vec<&str> = operations.iter().map(|op| op.path.as_str()).collect();

        // Fail closed if ANY planned directory (including intermediate ancestors like
        // `crates/shared`) would match a `[workspace].members` glob without a `Cargo.toml`, OR
        // if any `[workspace].members` glob matches zero existing AND zero planned members.
        if !base_wiring.workspace_member_globs.is_empty() {
            if !planned_paths.is_empty() {
                for (conflict_path, message) in validate_planned_workspace_glob_conflicts(
                    &ws_root,
                    &planned_paths,
                    &new_members,
                    |dir_rel| {
                        let rel =
                            join_workspace_rel_path(&ws_root, &format!("{dir_rel}/Cargo.toml"));
                        Ok(workspace.read_file(&rel)?.is_some())
                    },
                    &request.block_id,
                    base_wiring,
                )? {
                    push_unique(conflict_path, "workspace_glob_conflict", message);
                }
            }
            for (conflict_path, message) in
                validate_unmatched_workspace_member_globs(&ws_root, base_wiring, &new_members)
            {
                push_unique(conflict_path, "workspace_glob_conflict", message);
            }
        }

        // Fail closed if `[workspace].default-members` (literals or globs) matches any existing
        // or planned non-member directory or matches zero paths.
        for (conflict_path, message) in validate_workspace_default_members(
            &ws_root,
            &proposed_wiring,
            &planned_paths,
            &new_members,
        ) {
            push_unique(conflict_path, "workspace_default_member_conflict", message);
        }

        // Fail closed if ANY planned directory or planned crate under independent child `ws_root`
        // would be matched/captured by an enclosing ancestor `[workspace].members` or
        // `[workspace].default-members`, OR if an unexcluded ancestor has unsupported patterns
        // or symlink aliases into `ws_root`.
        let (planned_dirs_in_ws, _) =
            extract_planned_dirs_and_files(&ws_root, &planned_paths, &new_members);
        for (conflict_path, message) in validate_enclosing_ancestor_workspace_captures(
            &ws_root,
            &proposed_wiring,
            &planned_dirs_in_ws,
            &request.block_id,
        ) {
            push_unique(conflict_path, "ancestor_workspace_conflict", message);
        }

        // Validate the proposed final `[workspace.dependencies]`, `[workspace].members`,
        // `[owners.*]`, effective MSRV, and planned crate edges against EVERY affected lock row
        // (existing retained AND newly installed in closure) in the same physical `workspace_root`
        // BEFORE any writes.
        if !resolved_packages.is_empty() {
            for (row_key, row_locked) in &updated_lock.blocks {
                let row_ws_root = normalize_workspace_root(&row_locked.workspace_root);
                let row_ws_phys = workspace.resolve_physical_path_key(&row_ws_root)?;
                if !row_ws_phys.same_target(&ws_physical_key) {
                    continue;
                }
                let row_manifest_opt = loaded
                    .get(&row_locked.id)
                    .or_else(|| lock_manifests.get(&row_locked.id));
                let required_msrv = row_manifest_opt
                    .map(|m| m.msrv.as_str())
                    .unwrap_or(row_locked.msrv.as_str());
                for message in validate_effective_workspace_msrv(
                    &ws_root,
                    &row_locked.id,
                    required_msrv,
                    &proposed_wiring,
                ) {
                    push_unique(ws_cargo_path.clone(), "msrv_incompatible", message);
                }
                let row_ref_pkg = row_manifest_opt
                    .and_then(|m| m.reference.as_ref().map(|r| r.package_name.clone()))
                    .or_else(|| row_locked.reference_package.clone());
                let row_owner_path = row_locked.owner_crate_path.as_str();
                let is_in_closure = closure_keys.contains(row_key);

                match row_locked.mode {
                    InstallMode::Copy => {
                        if let Some(ref_pkg) = row_ref_pkg.as_deref() {
                            for (conflict_path, message) in validate_copy_mode_no_stale_external_pin(
                                &ws_root,
                                row_owner_path,
                                ref_pkg,
                                &row_locked.id,
                                &proposed_wiring,
                            ) {
                                push_unique(conflict_path, "stale_external_pin", message);
                            }
                        }
                    }
                    InstallMode::Reference => {
                        if let Some(ref_pkg) = row_ref_pkg.as_deref() {
                            if let Some(obs) = proposed_wiring.workspace_dep_keys.get(ref_pkg) {
                                let expected_default_features =
                                    row_locked.reference_default_features.unwrap_or(true);
                                let expected_ver_owned: Option<String>;
                                let expected_pin = match row_locked.reference_source_kind.as_deref()
                                {
                                    Some("version") => {
                                        expected_ver_owned = row_locked
                                            .reference_version
                                            .as_deref()
                                            .map(|v| format!("={v}"));
                                        ExpectedReferencePin::Version {
                                            version: expected_ver_owned.as_deref().unwrap_or(""),
                                        }
                                    }
                                    _ => {
                                        let expected_git = row_locked
                                            .reference_git_url
                                            .as_deref()
                                            .unwrap_or(row_locked.repo.as_str());
                                        ExpectedReferencePin::GitRev {
                                            git: expected_git,
                                            rev: row_locked.rev.as_str(),
                                        }
                                    }
                                };
                                for message in validate_reference_workspace_dep(
                                    &ws_root,
                                    ref_pkg,
                                    &row_locked.id,
                                    expected_pin,
                                    None,
                                    expected_default_features,
                                    None,
                                    obs,
                                ) {
                                    push_unique(
                                        ws_cargo_path.clone(),
                                        "workspace_dep_conflict",
                                        message,
                                    );
                                }
                            }

                            let expected_normal: BTreeSet<String> = row_locked
                                .reference_features
                                .iter()
                                .filter(|f| !row_locked.target_gated_features.contains_key(*f))
                                .cloned()
                                .collect();
                            let mut expected_by_cfg: BTreeMap<String, BTreeSet<String>> =
                                BTreeMap::new();
                            for (feat, cfg) in &row_locked.target_gated_features {
                                expected_by_cfg
                                    .entry(cfg.clone())
                                    .or_default()
                                    .insert(feat.clone());
                            }
                            for (conflict_path, message) in validate_reference_crate_edges(
                                &ws_root,
                                row_owner_path,
                                ref_pkg,
                                &expected_normal,
                                &expected_by_cfg,
                                true,
                                &proposed_wiring,
                            ) {
                                push_unique(conflict_path, "reference_edge_conflict", message);
                            }
                        }
                    }
                    InstallMode::Create => {}
                }

                if row_locked.used_kernel_port {
                    let row_slot = row_manifest_opt
                        .map(|m| m.slot_for_target(&row_locked.target))
                        .unwrap_or_else(|| row_locked.slot.clone());
                    let dom_member = format!("crates/shared/{row_slot}/domain");
                    let dom_pkg = BlockManifest::rust_package_name(&row_slot, "domain");
                    for (conflict_path, message) in validate_kernel_reuse_no_duplicate_local_domain(
                        &ws_root,
                        &dom_member,
                        &dom_pkg,
                        &row_locked.id,
                        &proposed_wiring,
                    ) {
                        push_unique(conflict_path, "duplicate_local_domain", message);
                    }
                }

                if let Some(row_manifest) = row_manifest_opt {
                    let mut expected_owns: BTreeSet<String> =
                        row_manifest.wraps_external.iter().cloned().collect();
                    if row_locked.mode == InstallMode::Reference
                        && let Some(ref_pkg) = row_ref_pkg.as_deref()
                    {
                        expected_owns.insert(ref_pkg.to_string());
                    }
                    let owner_ref_pkg = if row_locked.mode == InstallMode::Reference {
                        row_ref_pkg.as_deref()
                    } else {
                        None
                    };
                    for (conflict_path, code, message) in validate_owner_registry_conflicts(
                        &ws_root,
                        &row_locked.id,
                        &row_locked.owner_key,
                        row_owner_path,
                        &row_locked.owner_package,
                        row_locked.mode.as_str(),
                        &expected_owns,
                        &row_manifest.incompatible_external_owners,
                        owner_ref_pkg,
                        row_locked.notice_sha256.as_deref(),
                        &proposed_wiring,
                        is_in_closure,
                    ) {
                        push_unique(conflict_path, &code, message);
                    }

                    if !row_manifest.incompatible_external_owners.is_empty() {
                        for (conflict_path, message) in validate_incompatible_external_owners(
                            &ws_root,
                            &row_locked.target,
                            &row_locked.slot,
                            row_owner_path,
                            &row_locked.id,
                            &row_manifest.incompatible_external_owners,
                            &proposed_local_owners,
                            &proposed_wiring,
                        ) {
                            push_unique(conflict_path, "incompatible_owner", message);
                        }
                    }
                }
            }
        }

        // Shared projected-lock coherence check across EVERY root in the projected final lock map
        // (strict SemVer, reference_version parity, manifest identity, and transitive
        // `requires_blocks` presence on the same target + physical `workspace_root`).
        let mut projected_manifest_cache: BTreeMap<
            String,
            std::result::Result<BlockManifest, String>,
        > = loaded
            .iter()
            .chain(lock_manifests.iter())
            .map(|(id, m)| (id.clone(), Ok(m.clone())))
            .collect();
        for issue in validate_projected_lock_coherence(
            catalog,
            workspace,
            &updated_lock,
            &mut projected_manifest_cache,
        )? {
            push_unique(LOCK_REL_PATH.into(), issue.code, issue.message);
        }
    }

    let resolved_ids: Vec<String> = resolved_packages
        .iter()
        .map(|p| p.block_id.clone())
        .collect();

    if !resolved_packages.is_empty() && conflicts.is_empty() {
        // Non-destructive patch of <ws_root>/Cargo.toml
        let old_ws_cargo = workspace.read_file(&ws_cargo_path)?.ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "consumer workspace manifest '{ws_cargo_path}' not found"
            ))
        })?;
        let new_ws_cargo = workspace.patch_cargo_workspace_non_destructive(
            &old_ws_cargo,
            &new_members,
            &new_ws_deps,
        )?;
        push_file_op(
            &mut operations,
            digest,
            ws_cargo_path,
            &request.target,
            Some(&old_ws_cargo),
            new_ws_cargo,
            &resolved_ids,
        );

        // Non-destructive patch of <ws_root>/dependency-owners.toml
        let owners_path = join_workspace_rel_path(&ws_root, "dependency-owners.toml");
        let old_owners = workspace.read_file(&owners_path)?;
        let new_owners_text = workspace
            .patch_dependency_owners_non_destructive(old_owners.as_deref(), &new_owners)?;
        push_file_op(
            &mut operations,
            digest,
            owners_path,
            &request.target,
            old_owners.as_deref(),
            new_owners_text,
            &resolved_ids,
        );

        // Update .hachi/blocks.lock.toml
        let old_lock_text = workspace.read_file(LOCK_REL_PATH)?;
        let new_lock_text = workspace.render_lock(&updated_lock)?;
        push_file_op(
            &mut operations,
            digest,
            LOCK_REL_PATH.into(),
            "_cross_target",
            old_lock_text.as_deref(),
            new_lock_text,
            &resolved_ids,
        );
    }

    let mut plan = BlockInstallPlan {
        target: request.target.clone(),
        workspace_root: ws_root,
        requested_block: request.block_id.clone(),
        catalog_snapshot: index.index_sha256,
        resolved_packages,
        summary: Default::default(),
        operations,
        conflicts,
        warnings,
    };
    plan.finalize();
    Ok(plan)
}

/// Reads a mapped template or distribution file and verifies its exact bytes against the
/// manifest's pinned SHA-256 digest right at read time (eliminating TOCTOU and unhashed reads).
fn read_verified_mapped_source(
    catalog: &impl CatalogStore,
    digest: &impl DigestPort,
    block: &BlockManifest,
    mapping: &blocks_domain::model::CopyMapping,
) -> Result<Vec<u8>> {
    let (bytes, expected) = match mapping.from {
        CopySource::Template => {
            let expected = block
                .template_files
                .iter()
                .find(|f| f.path == mapping.source)
                .ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "block '{}' maps template file '{}' without a pinned [[template_files]] SHA-256 digest",
                        block.id, mapping.source
                    ))
                })?;
            (
                catalog.read_template_file(block, &mapping.source)?,
                expected,
            )
        }
        CopySource::Distribution => {
            let expected = block
                .distribution_files
                .iter()
                .find(|f| f.path == mapping.source)
                .ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "block '{}' maps distribution file '{}' without a pinned [[distribution_files]] SHA-256 digest",
                        block.id, mapping.source
                    ))
                })?;
            (
                catalog.read_distribution_file(block, &mapping.source)?,
                expected,
            )
        }
    };
    let actual = digest.sha256_hex(&bytes);
    if actual != expected.sha256 {
        return Err(HachiError::InvalidManifest(format!(
            "SHA-256 mapped source mismatch for block '{}' file '{}': expected {}, got {actual}",
            block.id, mapping.source, expected.sha256
        )));
    }
    Ok(bytes)
}

fn validate_block_compatibility(
    block: &BlockManifest,
    request: &InstallRequest,
    existing_wiring: &crate::ports::WorkspaceWiringSnapshot,
    ws_root: &str,
    replaced_members: &BTreeSet<String>,
) -> Result<()> {
    if block.availability != BlockAvailability::Installable {
        return Err(HachiError::InvalidArgument(format!(
            "block '{}' is metadata_only and does not yet have a verified installable bundle",
            block.id
        )));
    }
    Version::parse_semver(&block.version).map_err(|e| {
        HachiError::InvalidManifest(format!(
            "block '{}' declares invalid SemVer version '{}': {e}",
            block.id, block.version
        ))
    })?;
    if let Some(spec) = &block.reference {
        Version::parse_semver(&spec.package_version).map_err(|e| {
            HachiError::InvalidManifest(format!(
                "block '{}' declares invalid [reference].package_version '{}': {e}",
                block.id, spec.package_version
            ))
        })?;
    }
    if !block.targets.iter().any(|t| t == &request.target) {
        return Err(HachiError::InvalidArgument(format!(
            "block '{}' does not support target '{}' (supported: {})",
            block.id,
            request.target,
            block.targets.join(", ")
        )));
    }
    if let Some(consumer_msrv) = &request.msrv
        && !msrv_compatible(&block.msrv, consumer_msrv)?
    {
        return Err(HachiError::InvalidArgument(format!(
            "block '{}' requires MSRV {} which exceeds consumer MSRV {}",
            block.id, block.msrv, consumer_msrv
        )));
    }
    let msrv_issues = validate_effective_workspace_msrv_excluding(
        ws_root,
        &block.id,
        &block.msrv,
        existing_wiring,
        replaced_members,
    );
    if !msrv_issues.is_empty() {
        return Err(HachiError::InvalidArgument(msrv_issues.join("; ")));
    }
    if !request.license_allowlist.is_empty()
        && !request
            .license_allowlist
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&block.license))
    {
        return Err(HachiError::InvalidArgument(format!(
            "block '{}' license '{}' is not in allowlist [{}]",
            block.id,
            block.license,
            request.license_allowlist.join(", ")
        )));
    }
    Ok(())
}

/// Fail-closed verification of template files (always) and canonical distribution files
/// (always when `require_distribution` is true, or whenever the local distribution bundle is present).
pub fn verify_block_integrity(
    catalog: &impl CatalogStore,
    digest: &impl DigestPort,
    block: &BlockManifest,
    require_distribution: bool,
) -> Result<()> {
    if block.availability != BlockAvailability::Installable {
        return Err(HachiError::InvalidManifest(format!(
            "block '{}' is metadata_only (no installable source bundle)",
            block.id
        )));
    }

    // 1. Verify template tree if present.
    if !block.template_files.is_empty() || !block.provenance.templates_tree_sha256.is_empty() {
        let mut entries = Vec::with_capacity(block.template_files.len());
        for expected in &block.template_files {
            let bytes = catalog.read_template_file(block, &expected.path)?;
            let actual = digest.sha256_hex(&bytes);
            if actual != expected.sha256 {
                return Err(HachiError::InvalidManifest(format!(
                    "SHA-256 template integrity mismatch for block '{}' file '{}': expected {}, got {}",
                    block.id, expected.path, expected.sha256, actual
                )));
            }
            entries.push((expected.path.clone(), actual));
        }
        let actual_tree = digest.sha256_hex(canonical_tree_manifest(entries).as_bytes());
        if actual_tree != block.provenance.templates_tree_sha256 {
            return Err(HachiError::InvalidManifest(format!(
                "templates tree SHA-256 mismatch for block '{}': expected {}, got {}",
                block.id, block.provenance.templates_tree_sha256, actual_tree
            )));
        }
    }

    // 2. Verify canonical distribution metadata is declared; verify full bundle tree when required or locally cached.
    if block.distribution_files.is_empty() || block.provenance.distribution_tree_sha256.is_empty() {
        return Err(HachiError::InvalidManifest(format!(
            "block '{}' lacks a canonical distribution digest manifest",
            block.id
        )));
    }
    let manifest_dist_tree = digest.sha256_hex(
        canonical_tree_manifest(
            block
                .distribution_files
                .iter()
                .map(|f| (f.path.clone(), f.sha256.clone()))
                .collect(),
        )
        .as_bytes(),
    );
    if manifest_dist_tree != block.provenance.distribution_tree_sha256 {
        return Err(HachiError::InvalidManifest(format!(
            "manifest distribution_tree_sha256 mismatch for block '{}': expected {}, computed {}",
            block.id, block.provenance.distribution_tree_sha256, manifest_dist_tree
        )));
    }

    let has_bundle = catalog.has_distribution_bundle(block)?;
    if !require_distribution && !has_bundle {
        return Ok(());
    }
    let mut dist_entries = Vec::with_capacity(block.distribution_files.len());
    for expected in &block.distribution_files {
        let bytes = catalog.read_distribution_file(block, &expected.path)?;
        let actual = digest.sha256_hex(&bytes);
        if actual != expected.sha256 {
            return Err(HachiError::InvalidManifest(format!(
                "SHA-256 distribution integrity mismatch for block '{}' file '{}': expected {}, got {}",
                block.id, expected.path, expected.sha256, actual
            )));
        }
        dist_entries.push((expected.path.clone(), actual));
    }
    let actual_dist_tree = digest.sha256_hex(canonical_tree_manifest(dist_entries).as_bytes());
    if actual_dist_tree != block.provenance.distribution_tree_sha256 {
        return Err(HachiError::InvalidManifest(format!(
            "distribution tree SHA-256 mismatch for block '{}': expected {}, got {}",
            block.id, block.provenance.distribution_tree_sha256, actual_dist_tree
        )));
    }
    Ok(())
}

fn push_file_op(
    operations: &mut Vec<PlannedOp>,
    digest: &impl DigestPort,
    path: String,
    owner_target: &str,
    old: Option<&str>,
    new_content: String,
    resolved_ids: &[String],
) {
    let pre_sha = old.map(|s| digest.sha256_hex(s.as_bytes()));
    let post_sha = digest.sha256_hex(new_content.as_bytes());
    let action = PlanAction::from_contents(old, &new_content);
    let diff = unified_diff(&path, old, &new_content);
    let provenance = resolved_ids
        .iter()
        .map(|id| format!("block:{id}"))
        .collect();
    operations.push(PlannedOp {
        path,
        action,
        owner_target: owner_target.to_string(),
        pre_sha256: pre_sha.clone(),
        base_sha256: pre_sha,
        post_sha256: post_sha,
        content: new_content,
        diff,
        provenance,
    });
}

fn projected_generated_crate_package(
    pkg_name: &str,
    ws_package: &WorkspacePackageFields,
    fallback_msrv: &str,
) -> CratePackageObserved {
    let mut inherited = BTreeSet::new();
    if ws_package.has_version {
        inherited.insert("version".to_string());
    }
    if ws_package.has_edition {
        inherited.insert("edition".to_string());
    }
    if ws_package.has_rust_version {
        inherited.insert("rust-version".to_string());
    }
    if ws_package.has_license {
        inherited.insert("license".to_string());
    }
    CratePackageObserved {
        name: Some(pkg_name.to_string()),
        edition: if ws_package.has_edition {
            None
        } else {
            Some("2024".to_string())
        },
        invalid_edition: false,
        rust_version: if ws_package.has_rust_version || fallback_msrv.is_empty() {
            None
        } else {
            Some(fallback_msrv.to_string())
        },
        invalid_rust_version: false,
        workspace: None,
        version_workspace: ws_package.has_version,
        edition_workspace: ws_package.has_edition,
        rust_version_workspace: ws_package.has_rust_version,
        license_workspace: ws_package.has_license,
        inherited_package_fields: inherited,
        invalid_workspace_fields: Vec::new(),
        lints_workspace: false,
        uses_deprecated_project_section: false,
        deprecated_2024_dep_tables: Vec::new(),
        deprecated_2024_target_fields: Vec::new(),
        invalid_target_declarations: Vec::new(),
        missing_cargo_target: false,
        missing_explicit_targets: Vec::new(),
    }
}

fn build_proposed_wiring(
    existing: &WorkspaceWiringSnapshot,
    replaced_members: &BTreeSet<String>,
    new_members: &[String],
    new_ws_deps: &[WorkspaceDepSpec],
    planned_crate_packages: &BTreeMap<String, CratePackageObserved>,
    planned_crate_dep_edges: &BTreeMap<String, Vec<CrateDepObserved>>,
    new_owners: &[OwnerEntrySpec],
) -> WorkspaceWiringSnapshot {
    let mut proposed = existing.clone();
    for replaced in replaced_members {
        proposed.crate_packages.remove(replaced);
        proposed.crate_dep_edges.remove(replaced);
    }
    for member in new_members {
        if !proposed.workspace_members.iter().any(|m| m == member) {
            proposed.workspace_members.push(member.clone());
        }
        if !proposed
            .workspace_literal_members
            .iter()
            .any(|m| m == member)
        {
            proposed.workspace_literal_members.push(member.clone());
        }
    }
    for spec in new_ws_deps {
        match spec {
            WorkspaceDepSpec::LocalPath { name, rel_path } => {
                proposed.workspace_dep_keys.insert(
                    name.clone(),
                    WorkspaceDepObserved {
                        path: Some(rel_path.clone()),
                        ..Default::default()
                    },
                );
            }
            WorkspaceDepSpec::ExternalPinned {
                name,
                version,
                git,
                rev,
                default_features,
            } => {
                proposed.workspace_dep_keys.insert(
                    name.clone(),
                    WorkspaceDepObserved {
                        version: version.clone(),
                        git: git.clone(),
                        rev: rev.clone(),
                        default_features: Some(*default_features),
                        ..Default::default()
                    },
                );
            }
        }
    }
    for (member, pkg) in planned_crate_packages {
        proposed.crate_packages.insert(member.clone(), pkg.clone());
    }
    for (member, edges) in planned_crate_dep_edges {
        proposed
            .crate_dep_edges
            .insert(member.clone(), edges.clone());
    }
    for spec in new_owners {
        let mut merged_owns: BTreeSet<String> = spec.owns_external.iter().cloned().collect();
        if let Some(prev) = proposed.owner_entries.get(&spec.owner_key) {
            if prev.is_legacy_array {
                // Preserve legacy-array conflict state rather than masking it.
                continue;
            }
            for item in &prev.owns_external {
                merged_owns.insert(item.clone());
            }
            proposed.owner_entries.insert(
                spec.owner_key.clone(),
                OwnerEntryObserved {
                    is_legacy_array: false,
                    crate_path: Some(spec.crate_path.clone()),
                    package: Some(spec.package_name.clone()),
                    block_id: Some(spec.block_id.clone()),
                    mode: Some(spec.mode.clone()),
                    notice_sha256: spec.notice_sha256.clone(),
                    owns_external: merged_owns.into_iter().collect(),
                    legacy_external: prev.legacy_external.clone(),
                    has_legacy_external_key: prev.has_legacy_external_key,
                },
            );
        } else {
            proposed.owner_entries.insert(
                spec.owner_key.clone(),
                OwnerEntryObserved {
                    is_legacy_array: false,
                    crate_path: Some(spec.crate_path.clone()),
                    package: Some(spec.package_name.clone()),
                    block_id: Some(spec.block_id.clone()),
                    mode: Some(spec.mode.clone()),
                    notice_sha256: spec.notice_sha256.clone(),
                    owns_external: merged_owns.into_iter().collect(),
                    legacy_external: Vec::new(),
                    has_legacy_external_key: false,
                },
            );
        }
    }
    proposed
}
