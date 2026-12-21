//! Preview-only building-block install planner emitting operations for `hachi_apply_plan`.

use crate::kernel::{
    CANONICAL_KERNEL_PKG, KernelPortDecision, evaluate_kernel_port_for_block,
    relative_path_to_canonical_kernel,
};
use crate::ports::{
    CatalogStore, CrateDepKind, CrateDepObserved, CratePackageObserved, DigestPort,
    OwnerEntryObserved, OwnerEntrySpec, PhysicalPathKey, WorkspaceDepObserved, WorkspaceDepSpec,
    WorkspacePackageFields, WorkspaceStore, WorkspaceWiringSnapshot,
};
use crate::validation::{
    ExpectedReferencePin, LockOwnership, OwnedPathEntry, OwnerRegistryMode, RowWiringScope,
    canonical_infra_dep_edges, derive_expected_managed_file_paths, derive_expected_members,
    extract_planned_dirs_and_files, is_valid_sha256_hex, resolve_expected_notice_sha256,
    validate_all_workspace_inheritance, validate_all_workspace_package_collisions,
    validate_cargo_git_url, validate_copy_mode_no_stale_external_pin,
    validate_effective_workspace_msrv_excluding, validate_enclosing_ancestor_workspace_captures,
    validate_generated_crate_file_mappings, validate_incompatible_external_owners,
    validate_kernel_reuse_no_duplicate_local_domain, validate_local_workspace_dep,
    validate_lock_managed_path_overlaps, validate_lock_row_identity_against_manifest,
    validate_lock_row_mode_and_reference_structure, validate_lock_row_structural_wiring,
    validate_lock_row_tree_digests, validate_managed_package_name_collisions,
    validate_managed_path_overlaps_for_install, validate_missing_workspace_dependencies,
    validate_owner_registry_conflicts, validate_planned_workspace_glob_conflicts,
    validate_projected_lock_coherence, validate_reference_crate_edges,
    validate_reference_package_not_downgraded, validate_reference_workspace_dep,
    validate_retained_lock_files, validate_unmatched_workspace_member_globs,
    validate_workspace_default_members, validate_workspace_package_edition,
};
use crate::verify::{verify_live_workspace_wiring, verify_workspace_dependency_cycles};
use blocks_domain::closure::resolve_closure;
use blocks_domain::model::{
    BlockAvailability, BlockManifest, BlocksLock, CatalogSourceKind, CopySource, InstallMode,
    LocalOwner, LockedBlock, LockedFile, WorkspaceLocalView, check_path_component_hygiene,
    join_workspace_rel_path, normalize_repo_rel_path, normalize_workspace_root,
};
use blocks_domain::plan::{
    BlockInstallPlan, InstallConflict, PlanAction, PlannedOp, ReadPrecondition,
    ReadPreconditionKind, ResolvedPackagePin, canonical_plan_payload, canonical_tree_manifest,
    unified_diff,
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
    /// Applies to the requested block and any newly installed transitive reference dependencies.
    pub reference_source: Option<ReferenceSourceMode>,
    /// Optional local git URL override (e.g. `file:///...` for isolated offline git testing).
    /// Scoped strictly to the requested block.
    pub reference_git_override: Option<String>,
    pub requested_features: Vec<String>,
    pub msrv: Option<String>,
    pub license_allowlist: Vec<String>,
    /// Explicitly opt into atomically upgrading stale retained lock rows across all workspace
    /// roots whose active catalog manifest has a strictly newer SemVer (`new_version > locked.version`).
    pub coordinate_upgrades: bool,
    /// Optional expected `plan_sha256` approval binding; refuses with `plan_sha256_mismatch`
    /// before writes if the computed plan digest differs.
    pub expected_plan_sha256: Option<String>,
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

/// Returns `true` strictly when `locked` is a valid stale lock row whose active catalog
/// `resolved` manifest is a strictly newer SemVer (`resolved.version > locked.version`) without
/// silent catalog fallback, missing manifest digest, invalid SemVer, or unsupported mode/target.
fn is_strictly_newer_coordinated_candidate(locked: &LockedBlock, resolved: &BlockManifest) -> bool {
    if locked.id != resolved.id {
        return false;
    }
    if !is_valid_sha256_hex(&locked.manifest_sha256)
        || !is_valid_sha256_hex(&locked.distribution_tree_sha256)
    {
        return false;
    }
    let manifest_has_templates = !resolved.template_files.is_empty()
        || !resolved.provenance.templates_tree_sha256.is_empty();
    if (!locked.templates_tree_sha256.is_empty() || manifest_has_templates)
        && !is_valid_sha256_hex(&locked.templates_tree_sha256)
    {
        return false;
    }
    if let Some(notice) = locked.notice_sha256.as_deref()
        && !is_valid_sha256_hex(notice)
    {
        return false;
    }
    let (Ok(locked_ver), Ok(resolved_ver)) = (
        Version::parse_semver(&locked.version),
        Version::parse_semver(&resolved.version),
    ) else {
        return false;
    };
    if resolved_ver <= locked_ver {
        return false;
    }
    if let Some(lv) = locked.reference_version.as_deref()
        && Version::parse_semver(lv).is_err()
    {
        return false;
    }
    let silent_stack_fallback = locked.source_kind != CatalogSourceKind::Stack
        && resolved.provenance.source_kind == CatalogSourceKind::Stack;
    if silent_stack_fallback {
        return false;
    }
    if !resolved.targets.iter().any(|t| t == &locked.target) {
        return false;
    }
    if !resolved.supported_modes.contains(&locked.mode) {
        return false;
    }
    if locked.used_kernel_port && !resolved.reuse_kernel_port {
        return false;
    }
    true
}

/// Verifies that an existing lock row selected for upgrade (direct upgrade, coordinated sibling,
/// primary row under `--coordinate-upgrades`, or already-locked transitive dependency) satisfies
/// the EXACT SAME structural lock-row, tree-digest, and live workspace-wiring invariants shared
/// with `verify` BEFORE any writes occur.
///
/// Compares prior ownership and metadata strictly against prior lock state so legitimate new
/// additions in the target upgrade release (such as expanded `wraps_external` or newly added
/// domain/transitive artifacts) remain permitted and are validated post-projection.
#[allow(clippy::too_many_arguments)]
fn validate_stale_row_pre_upgrade_integrity(
    catalog: &impl CatalogStore,
    digest: &impl DigestPort,
    lock_key: &str,
    locked: &LockedBlock,
    resolved: &BlockManifest,
    workspace: &impl WorkspaceStore,
    ws_root: &str,
    ws_phys: &PhysicalPathKey,
    wiring: &WorkspaceWiringSnapshot,
    local_owners_cache: &mut BTreeMap<(PhysicalPathKey, String), WorkspaceLocalView>,
    reason_prefix: &str,
) -> Result<Vec<InstallConflict>> {
    let mut issues = Vec::new();

    // 0. Prior cryptographic digest format checks (`manifest_sha256`, `distribution_tree_sha256`,
    //    `templates_tree_sha256`, optional `notice_sha256`) and strict SemVer 2.0.0 version.
    for (code, message) in validate_lock_row_tree_digests(lock_key, locked, Some(resolved)) {
        issues.push(InstallConflict {
            path: LOCK_REL_PATH.into(),
            code: code.into(),
            message: format!("{reason_prefix}: {message}"),
        });
    }
    if let Err(err) = Version::parse_semver(&locked.version) {
        issues.push(InstallConflict {
            path: LOCK_REL_PATH.into(),
            code: "invalid_lock_semver".into(),
            message: format!(
                "{reason_prefix}: blocks.lock.toml entry '{lock_key}' version '{}' is not valid SemVer 2.0.0: {err}",
                locked.version
            ),
        });
    }

    // 1. Structural mode & reference-field invariants shared identically with `verify`.
    for (code, message) in validate_lock_row_mode_and_reference_structure(lock_key, locked) {
        issues.push(InstallConflict {
            path: LOCK_REL_PATH.into(),
            code: code.into(),
            message: format!("{reason_prefix}: {message}"),
        });
    }

    // 2. Prior lockfile slot/owner/member metadata consistency (comparing prior state against
    //    prior lock identity; exact manifest parity additionally enforced when manifest unchanged).
    let same_manifest = locked.manifest_sha256 == resolved.manifest_sha256;
    let prior_slot = if same_manifest {
        resolved.slot_for_target(&locked.target)
    } else {
        locked.slot.clone()
    };
    let prior_layer = if same_manifest {
        resolved.layer.as_str()
    } else {
        locked
            .owner_crate_path
            .rsplit('/')
            .next()
            .filter(|s| {
                matches!(
                    *s,
                    "domain" | "application" | "infrastructure" | "presentation"
                )
            })
            .unwrap_or(resolved.layer.as_str())
    };
    let expected_owner_key = format!("{prior_slot}-{prior_layer}");
    let expected_owner_path = format!("crates/shared/{prior_slot}/{prior_layer}");
    let expected_owner_pkg = BlockManifest::rust_package_name(&prior_slot, prior_layer);
    if prior_slot.is_empty()
        || locked.slot != prior_slot
        || locked.owner_key != expected_owner_key
        || locked.owner_crate_path != expected_owner_path
        || locked.owner_package != expected_owner_pkg
    {
        issues.push(InstallConflict {
            path: LOCK_REL_PATH.into(),
            code: "corrupted_lock_row".into(),
            message: format!(
                "{reason_prefix}: blocks.lock.toml entry '{lock_key}' owner/slot metadata ('{}', '{}', '{}', '{}') does not match expected ('{prior_slot}', '{expected_owner_key}', '{expected_owner_path}', '{expected_owner_pkg}')",
                locked.slot, locked.owner_key, locked.owner_crate_path, locked.owner_package
            ),
        });
    }

    let prior_domain_member = format!("crates/shared/{prior_slot}/domain");
    let locked_members_set: BTreeSet<String> = locked.installed_members.iter().cloned().collect();
    let expected_prior_members: BTreeSet<String> = if same_manifest {
        derive_expected_members(locked, resolved)
    } else {
        let mut m = BTreeSet::new();
        if !locked.used_kernel_port && locked_members_set.contains(&prior_domain_member) {
            m.insert(prior_domain_member);
        }
        m.insert(expected_owner_path);
        m
    };
    if locked.installed_members.len() != locked_members_set.len()
        || locked_members_set != expected_prior_members
    {
        issues.push(InstallConflict {
            path: LOCK_REL_PATH.into(),
            code: "corrupted_lock_row".into(),
            message: format!(
                "{reason_prefix}: blocks.lock.toml entry '{lock_key}' installed_members ({:?}) != expected ({:?})",
                locked.installed_members, expected_prior_members
            ),
        });
    }

    // 3. Lockfile `files` integrity (64-hex hashes, zero duplicates, expected member paths,
    //    files exist on disk; plus exact manifest hash check when same manifest).
    if locked.manifest_sha256 == resolved.manifest_sha256 {
        for (path, code, message) in validate_retained_lock_files(
            catalog,
            workspace,
            digest,
            lock_key,
            locked,
            resolved,
            &wiring.workspace_package,
        )? {
            issues.push(InstallConflict {
                path,
                code: code.into(),
                message: format!("{reason_prefix}: {message}"),
            });
        }
    } else {
        if locked.files.is_empty() {
            issues.push(InstallConflict {
                path: LOCK_REL_PATH.into(),
                code: "corrupted_lock_row".into(),
                message: format!(
                    "{reason_prefix}: blocks.lock.toml entry '{lock_key}' has an empty files list"
                ),
            });
        }

        let member_prefixes: Vec<String> = expected_prior_members
            .iter()
            .map(|m| format!("{}/", join_workspace_rel_path(ws_root, m)))
            .collect();
        let mut seen_norm_files: BTreeSet<String> = BTreeSet::new();
        for f in &locked.files {
            if !is_valid_sha256_hex(&f.base_sha256) {
                issues.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "invalid_lock_sha256".into(),
                    message: format!(
                        "{reason_prefix}: blocks.lock.toml entry '{lock_key}' file '{}' has invalid base_sha256 '{}'",
                        f.path, f.base_sha256
                    ),
                });
            }
            if let Some(actual) = f.actual_sha256.as_deref()
                && !actual.is_empty()
                && !is_valid_sha256_hex(actual)
            {
                issues.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "invalid_lock_sha256".into(),
                    message: format!(
                        "{reason_prefix}: blocks.lock.toml entry '{lock_key}' file '{}' has invalid actual_sha256 '{actual}'",
                        f.path
                    ),
                });
            }
            let norm = normalize_repo_rel_path(&f.path);
            if !seen_norm_files.insert(norm.clone()) {
                issues.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "duplicate_lock_file".into(),
                    message: format!(
                        "{reason_prefix}: blocks.lock.toml entry '{lock_key}' contains duplicate managed file entry '{norm}'"
                    ),
                });
            }
            if !member_prefixes.iter().any(|pref| norm.starts_with(pref)) {
                issues.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "unexpected_lock_file".into(),
                    message: format!(
                        "{reason_prefix}: blocks.lock.toml entry '{lock_key}' lists unexpected managed file '{norm}' outside managed crate members"
                    ),
                });
            }
            if workspace.read_file(&norm)?.is_none() {
                issues.push(InstallConflict {
                    path: norm.clone(),
                    code: "missing_managed_file".into(),
                    message: format!(
                        "{reason_prefix}: locked file '{norm}' for '{lock_key}' is missing on disk"
                    ),
                });
            }
        }

        for member in &expected_prior_members {
            for required_rel in [
                format!("{member}/Cargo.toml"),
                format!("{member}/src/lib.rs"),
            ] {
                let full_norm = join_workspace_rel_path(ws_root, &required_rel);
                if !seen_norm_files.contains(&full_norm) {
                    issues.push(InstallConflict {
                        path: LOCK_REL_PATH.into(),
                        code: "missing_lock_file".into(),
                        message: format!(
                            "{reason_prefix}: blocks.lock.toml entry '{lock_key}' is missing required managed file entry '{full_norm}'"
                        ),
                    });
                }
            }
        }
    }

    // 4. Exact live Cargo.toml & dependency-owners.toml structural wiring check shared with
    //    `verify` (checking locked reference_package / reference_version / reference_source_kind /
    //    reference_git_url / reference_default_features against live `[workspace.dependencies]`,
    //    crate edges, workspace members, path aliases, and prior owner entries).
    for (path, code, message) in validate_lock_row_structural_wiring(
        locked,
        RowWiringScope::StalePreUpgrade(resolved),
        workspace,
        ws_root,
        ws_phys,
        wiring,
        None,
        local_owners_cache,
    )? {
        issues.push(InstallConflict {
            path,
            code,
            message: format!("{reason_prefix}: {message}"),
        });
    }

    Ok(issues)
}

struct PlannedBlockManagedCrates {
    block_id: String,
    crates: Vec<(String, String)>,
    use_kernel_port: bool,
}

struct PlannedBlockTask {
    block_id: String,
    target: String,
    ws_root: String,
    ws_phys: PhysicalPathKey,
    is_primary_requested: bool,
    is_primary_closure: bool,
    is_coordinated_upgrade: bool,
    /// Inherited reference source style for freshly introduced transitive reference dependencies
    /// (propagated from the owning root's parent style without overriding already-locked pins).
    inherited_reference_source: Option<ReferenceSourceMode>,
}

struct TouchedRootPlan {
    ws_root: String,
    owner_targets: BTreeSet<String>,
    replaced_members: BTreeSet<String>,
    new_members: Vec<String>,
    new_ws_deps: Vec<WorkspaceDepSpec>,
    new_owners: Vec<OwnerEntrySpec>,
    new_owner_slots: Vec<(String, String, String, String)>,
    planned_crate_packages: BTreeMap<String, CratePackageObserved>,
    planned_crate_dep_edges: BTreeMap<String, Vec<CrateDepObserved>>,
    planned_managed_crates_by_block: Vec<PlannedBlockManagedCrates>,
    resolved_ids: Vec<String>,
    planned_op_paths: Vec<String>,
}

impl TouchedRootPlan {
    fn new(ws_root: String) -> Self {
        Self {
            ws_root,
            owner_targets: BTreeSet::new(),
            replaced_members: BTreeSet::new(),
            new_members: Vec::new(),
            new_ws_deps: Vec::new(),
            new_owners: Vec::new(),
            new_owner_slots: Vec::new(),
            planned_crate_packages: BTreeMap::new(),
            planned_crate_dep_edges: BTreeMap::new(),
            planned_managed_crates_by_block: Vec::new(),
            resolved_ids: Vec::new(),
            planned_op_paths: Vec::new(),
        }
    }

    fn effective_owner_target(&self) -> String {
        if self.owner_targets.len() == 1 {
            self.owner_targets.iter().next().unwrap().clone()
        } else {
            "_cross_target".to_string()
        }
    }
}

fn finalize_install_plan(
    mut plan: BlockInstallPlan,
    digest: &impl DigestPort,
    expected_plan_sha256: Option<&str>,
) -> BlockInstallPlan {
    if !plan.conflicts.is_empty() {
        plan.operations.clear();
        plan.read_preconditions.clear();
    }
    plan.finalize();
    plan.plan_sha256 = digest.sha256_hex(canonical_plan_payload(&plan).as_bytes());
    if let Some(expected) = expected_plan_sha256
        && plan.plan_sha256 != expected
    {
        plan.conflicts.push(InstallConflict {
            path: LOCK_REL_PATH.into(),
            code: "plan_sha256_mismatch".into(),
            message: format!(
                "computed plan_sha256 '{}' does not match expected --plan-sha256 '{}'; re-run preview and review the updated plan before approving",
                plan.plan_sha256, expected
            ),
        });
        plan.operations.clear();
        plan.read_preconditions.clear();
        plan.finalize();
    }
    plan
}

fn load_manifest_closure(
    catalog: &impl CatalogStore,
    root_id: &str,
    loaded: &mut BTreeMap<String, BlockManifest>,
) -> Result<()> {
    let mut stack = vec![root_id.to_string()];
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
    Ok(())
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
    let primary_ws_root = match &request.workspace_root {
        Some(explicit) => validate_and_normalize_workspace_root(explicit)?,
        None => default_workspace_root(&request.target)?.to_string(),
    };
    let primary_ws_phys = workspace.resolve_physical_path_key(&primary_ws_root)?;

    // Load the primary requested manifest and any transitive `requires_blocks` on demand.
    let mut loaded: BTreeMap<String, BlockManifest> = BTreeMap::new();
    load_manifest_closure(catalog, &request.block_id, &mut loaded)?;
    let primary_closure_ids: Vec<String> = resolve_closure(&loaded, &request.block_id)?
        .into_iter()
        .map(|m| m.id.clone())
        .collect();
    let primary_closure_keys: BTreeSet<String> = primary_closure_ids
        .iter()
        .map(|id| BlocksLock::key(&request.target, id))
        .collect();
    let target_lock_key = BlocksLock::key(&request.target, &request.block_id);

    let (existing_lock, initial_lock_raw) = workspace.read_lock_with_raw()?;
    let mut updated_lock = existing_lock.clone();
    if updated_lock.schema_version == 0 {
        updated_lock.schema_version = 1;
    }

    let mut operations: Vec<PlannedOp> = Vec::new();
    let mut conflicts: Vec<InstallConflict> = Vec::new();
    let mut warnings: Vec<String> = index.warnings.clone();
    let mut resolved_packages: Vec<ResolvedPackagePin> = Vec::new();
    let mut lock_manifests: BTreeMap<String, BlockManifest> = BTreeMap::new();
    let mut ownership_by_key: BTreeMap<String, LockOwnership> = BTreeMap::new();
    let mut wiring_by_phys: BTreeMap<PhysicalPathKey, (String, WorkspaceWiringSnapshot)> =
        BTreeMap::new();
    let mut local_owners_cache: BTreeMap<(PhysicalPathKey, String), WorkspaceLocalView> =
        BTreeMap::new();

    // Ensure primary physical root wiring is scanned once.
    wiring_by_phys.insert(
        primary_ws_phys.clone(),
        (
            primary_ws_root.clone(),
            workspace.inspect_workspace_wiring(&primary_ws_root)?,
        ),
    );

    // Phase 1: Validate lock path hygiene and load active manifests for ALL existing lock rows
    // across ALL roots, plus discover eligible stale rows when `--coordinate-upgrades` is set.
    let mut valid_existing_row_ws: BTreeMap<String, (String, PhysicalPathKey)> = BTreeMap::new();
    let mut eligible_coordinated_keys: BTreeSet<String> = BTreeSet::new();

    for (k, locked) in &existing_lock.blocks {
        let hygiene_issues = validate_locked_paths_hygiene(k, locked);
        if !hygiene_issues.is_empty() {
            conflicts.extend(hygiene_issues);
            continue;
        }
        let row_ws_root = normalize_workspace_root(&locked.workspace_root);
        let row_ws_phys = workspace.resolve_physical_path_key(&row_ws_root)?;
        if !wiring_by_phys.contains_key(&row_ws_phys) {
            let scanned = workspace.inspect_workspace_wiring(&row_ws_root)?;
            wiring_by_phys.insert(row_ws_phys.clone(), (row_ws_root.clone(), scanned));
        }
        valid_existing_row_ws.insert(k.clone(), (row_ws_root, row_ws_phys));

        if !loaded.contains_key(&locked.id) && !lock_manifests.contains_key(&locked.id) {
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

        if request.coordinate_upgrades
            && !primary_closure_keys.contains(k)
            && let Some(resolved) = loaded
                .get(&locked.id)
                .or_else(|| lock_manifests.get(&locked.id))
            && is_strictly_newer_coordinated_candidate(locked, resolved)
        {
            eligible_coordinated_keys.insert(k.clone());
        }
    }

    // Build deterministic execution task list: primary closure first, then any coordinated stale
    // rows (and their missing/stale transitive `requires_blocks`) in sorted deterministic order.
    let mut planned_tasks: Vec<PlannedBlockTask> = Vec::new();
    let mut scheduled_keys: BTreeSet<String> = BTreeSet::new();
    let mut coordinated_lock_keys: Vec<String> = Vec::new();

    let primary_parent_ref_source = request.reference_source.or_else(|| {
        if request.reference_git_override.is_some() {
            return None;
        }
        existing_lock
            .blocks
            .get(&target_lock_key)
            .filter(|prev| {
                prev.mode == InstallMode::Reference
                    && prev.reference_source_kind.as_deref() == Some("version")
            })
            .map(|_| ReferenceSourceMode::VersionPin)
    });

    for id in &primary_closure_ids {
        let key = BlocksLock::key(&request.target, id);
        let is_primary_requested = id == &request.block_id;
        let inherited_reference_source =
            if !is_primary_requested && !existing_lock.blocks.contains_key(&key) {
                primary_parent_ref_source
            } else {
                None
            };
        scheduled_keys.insert(key);
        planned_tasks.push(PlannedBlockTask {
            block_id: id.clone(),
            target: request.target.clone(),
            ws_root: primary_ws_root.clone(),
            ws_phys: primary_ws_phys.clone(),
            is_primary_requested,
            is_primary_closure: true,
            is_coordinated_upgrade: false,
            inherited_reference_source,
        });
    }

    if request.coordinate_upgrades && !eligible_coordinated_keys.is_empty() {
        let mut scheduled_task_index: BTreeMap<String, usize> = BTreeMap::new();
        for coord_key in &eligible_coordinated_keys {
            let locked = &existing_lock.blocks[coord_key];
            if let Err(err) = load_manifest_closure(catalog, &locked.id, &mut loaded) {
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "missing_lock_block_manifest".into(),
                    message: format!(
                        "coordinated upgrade for '{coord_key}' failed to load transitive manifest closure: {err}"
                    ),
                });
                continue;
            }
            let coord_closure_ids: Vec<String> = match resolve_closure(&loaded, &locked.id) {
                Ok(c) => c.into_iter().map(|m| m.id.clone()).collect(),
                Err(err) => {
                    conflicts.push(InstallConflict {
                        path: LOCK_REL_PATH.into(),
                        code: "missing_lock_block_manifest".into(),
                        message: format!(
                            "coordinated upgrade for '{coord_key}' failed to resolve closure: {err}"
                        ),
                    });
                    continue;
                }
            };
            let parent_ref_style = if locked.mode == InstallMode::Reference {
                match locked.reference_source_kind.as_deref() {
                    Some("version") => Some(ReferenceSourceMode::VersionPin),
                    Some("git-rev") => Some(ReferenceSourceMode::GitRev),
                    _ => None,
                }
            } else {
                None
            };
            let (coord_ws_root, coord_ws_phys) = valid_existing_row_ws[coord_key].clone();
            for dep_id in coord_closure_ids {
                let dep_key = BlocksLock::key(&locked.target, &dep_id);
                let is_self = dep_id == locked.id;
                let dep_existing = existing_lock.blocks.get(&dep_key);
                if scheduled_keys.contains(&dep_key) {
                    // If another coordinated parent in the same secondary root also introduces
                    // this fresh transitive reference dependency, propagate its reference style
                    // without overwriting an existing pin (preferring deterministic GitRev if two
                    // reference parents in the same root disagree).
                    if !is_self
                        && dep_existing.is_none()
                        && let Some(&idx) = scheduled_task_index.get(&dep_key)
                        && let Some(style) = parent_ref_style
                    {
                        let slot = &mut planned_tasks[idx].inherited_reference_source;
                        *slot = match *slot {
                            None => Some(style),
                            Some(existing) if existing == style => Some(existing),
                            Some(_) => Some(ReferenceSourceMode::GitRev),
                        };
                    }
                    continue;
                }
                let should_schedule = is_self
                    || dep_existing.is_none()
                    || eligible_coordinated_keys.contains(&dep_key);
                if !should_schedule {
                    continue;
                }
                let (task_ws_root, task_ws_phys) =
                    if let Some((r, p)) = valid_existing_row_ws.get(&dep_key) {
                        (r.clone(), p.clone())
                    } else {
                        (coord_ws_root.clone(), coord_ws_phys.clone())
                    };
                let inherited_reference_source = if !is_self && dep_existing.is_none() {
                    parent_ref_style
                } else {
                    None
                };
                scheduled_keys.insert(dep_key.clone());
                coordinated_lock_keys.push(dep_key.clone());
                scheduled_task_index.insert(dep_key, planned_tasks.len());
                planned_tasks.push(PlannedBlockTask {
                    block_id: dep_id,
                    target: locked.target.clone(),
                    ws_root: task_ws_root,
                    ws_phys: task_ws_phys,
                    is_primary_requested: false,
                    is_primary_closure: false,
                    is_coordinated_upgrade: dep_existing.is_some(),
                    inherited_reference_source,
                });
            }
        }
    }
    coordinated_lock_keys.sort();
    coordinated_lock_keys.dedup();

    // Populate prior ownership strictly from prior lock state for scheduled (upgraded/reinstalled)
    // rows, and include expected manifest-derived paths for retained rows (which must match the
    // active catalog manifest identically). Phase 3 replaces each scheduled row's entry with its
    // final planned ownership before Phase 4 checks pairwise overlaps on the desired projection.
    for (k, locked) in &existing_lock.blocks {
        let Some((row_ws_root, _)) = valid_existing_row_ws.get(k) else {
            continue;
        };
        let mut owned_crates = locked.normalized_crate_paths();
        let mut owned_files = locked.normalized_file_paths();
        if !scheduled_keys.contains(k)
            && let Some(resolved) = loaded
                .get(&locked.id)
                .or_else(|| lock_manifests.get(&locked.id))
        {
            for member in derive_expected_members(locked, resolved) {
                owned_crates.insert(join_workspace_rel_path(row_ws_root, &member));
            }
            owned_files.extend(derive_expected_managed_file_paths(locked, resolved));
        }
        ownership_by_key.insert(
            k.clone(),
            LockOwnership::from_raw_with_workspace(&owned_crates, &owned_files, workspace)?,
        );
    }

    // Collect touched physical roots and per-root replaceable members for ALL planned tasks.
    let mut touched_roots: BTreeMap<PhysicalPathKey, TouchedRootPlan> = BTreeMap::new();
    for task in &planned_tasks {
        let root_plan = touched_roots
            .entry(task.ws_phys.clone())
            .or_insert_with(|| TouchedRootPlan::new(task.ws_root.clone()));
        root_plan.owner_targets.insert(task.target.clone());
        let task_key = BlocksLock::key(&task.target, &task.block_id);
        if let Some(prev) = existing_lock.blocks.get(&task_key)
            && let Some((_, prev_phys)) = valid_existing_row_ws.get(&task_key)
            && prev_phys.same_target(&task.ws_phys)
        {
            for member in &prev.installed_members {
                if !member.is_empty() {
                    root_plan
                        .replaced_members
                        .insert(normalize_repo_rel_path(member));
                }
            }
            if !prev.owner_crate_path.is_empty() {
                root_plan
                    .replaced_members
                    .insert(normalize_repo_rel_path(&prev.owner_crate_path));
            }
        }
    }

    // Phase 2: Enforce identity, lock-file structural integrity, and untouched-root workspace
    // wiring invariants on EVERY existing lock row BEFORE any planning or writes!
    let mut untouched_emitted_roots: BTreeSet<PhysicalPathKey> = BTreeSet::new();
    let mut untouched_ancestor_counts: BTreeMap<PhysicalPathKey, usize> = BTreeMap::new();

    for (k, locked) in &existing_lock.blocks {
        let Some((row_ws_root, row_ws_phys)) = valid_existing_row_ws.get(k) else {
            continue;
        };
        let resolved_manifest = loaded
            .get(&locked.id)
            .or_else(|| lock_manifests.get(&locked.id));
        let Some(resolved) = resolved_manifest else {
            continue;
        };

        if !scheduled_keys.contains(k) {
            // Retained (non-planned) existing lock row in ANY workspace root:
            // 1. Exact catalog identity parity (strict SemVer, manifest_sha256, provenance, mode,
            //    owner, members, features).
            let can_coordinate_upgrade = is_strictly_newer_coordinated_candidate(locked, resolved);
            let hint = if !request.coordinate_upgrades && can_coordinate_upgrade {
                "; re-run with --coordinate-upgrades to preview an atomic coordinated upgrade across all stale workspace roots/blocks"
            } else {
                ""
            };
            for (code, reason) in validate_lock_row_identity_against_manifest(k, locked, resolved) {
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: code.into(),
                    message: format!(
                        "retained locked block '{k}' in workspace '{}' does not match active catalog manifest for '{}': {reason}{hint}",
                        locked.workspace_root, locked.id
                    ),
                });
            }

            // 2. Exact lock `files` structural integrity & on-disk existence across ALL roots
            //    (ZERO distribution bundle or network reads; preserves local edits as drift!).
            let (scanned_ws_root, row_wiring) = &wiring_by_phys[row_ws_phys];
            for (path, code, message) in validate_retained_lock_files(
                catalog,
                workspace,
                digest,
                k,
                locked,
                resolved,
                &row_wiring.workspace_package,
            )? {
                conflicts.push(InstallConflict {
                    path,
                    code: code.into(),
                    message,
                });
            }

            // 3. Full live workspace wiring structural invariants for UNTOUCHED physical roots
            //    (touched physical roots run the exact same row-level structural validator against
            //    `proposed_wiring` below).
            if !touched_roots.contains_key(row_ws_phys) {
                let mut owned_files = locked.normalized_file_paths();
                owned_files.extend(crate::validation::derive_expected_managed_file_paths(
                    locked, resolved,
                ));
                let mut untouched_issues = Vec::new();
                verify_live_workspace_wiring(
                    locked,
                    Some(resolved),
                    workspace,
                    scanned_ws_root,
                    row_ws_phys,
                    row_wiring,
                    &owned_files,
                    &mut untouched_emitted_roots,
                    &mut untouched_ancestor_counts,
                    &mut local_owners_cache,
                    &mut untouched_issues,
                )?;
                let ws_cargo = join_workspace_rel_path(row_ws_root, "Cargo.toml");
                for message in untouched_issues {
                    conflicts.push(InstallConflict {
                        path: ws_cargo.clone(),
                        code: "retained_wiring_drift".into(),
                        message: format!(
                            "retained locked block '{k}' in workspace '{}' failed wiring verification: {message}",
                            locked.workspace_root
                        ),
                    });
                }
            }
        } else if coordinated_lock_keys.contains(k) {
            // Coordinated stale lock row: MUST pass the exact structural lock-row + live
            // workspace-wiring checks shared with `verify`, AND must not downgrade
            // `[reference].package_version`!
            let (_, row_wiring) = &wiring_by_phys[row_ws_phys];
            conflicts.extend(validate_stale_row_pre_upgrade_integrity(
                catalog,
                digest,
                k,
                locked,
                resolved,
                workspace,
                row_ws_root,
                row_ws_phys,
                row_wiring,
                &mut local_owners_cache,
                "coordinated upgrade refused",
            )?);
            if let Some((code, message)) =
                validate_reference_package_not_downgraded(k, locked, resolved)
            {
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: code.into(),
                    message,
                });
            }
        } else if k == &target_lock_key {
            // Explicitly targeted primary lock row:
            // - Preserve deliberate single-target repair ONLY for same-manifest reinstalls
            //   without `--coordinate-upgrades`.
            // - Refuse silent catalog fallback ALWAYS.
            // - Under `--coordinate-upgrades`, enforce strict primary forward monotonicity (refuse
            //   block-version downgrade AND reference package_version downgrade) and refuse
            //   same-version manifest/policy mutations (`manifest_sha256` drift without bump).
            // - Before ANY genuine upgrade (direct OR coordinated) and under
            //   `--coordinate-upgrades`, run full prior lock/pin/digest/wiring pre-upgrade checks!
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
            let parsed_versions = (
                Version::parse_semver(&resolved.version),
                Version::parse_semver(&locked.version),
            );
            let is_version_upgrade = matches!(
                &parsed_versions,
                (Ok(resolved_ver), Ok(locked_ver)) if resolved_ver > locked_ver
            );
            let is_version_downgrade = matches!(
                &parsed_versions,
                (Ok(resolved_ver), Ok(locked_ver)) if resolved_ver < locked_ver
            );
            let is_same_version = matches!(
                &parsed_versions,
                (Ok(resolved_ver), Ok(locked_ver)) if resolved_ver == locked_ver
            );
            let is_same_manifest_primary_repair = !request.coordinate_upgrades
                && !manifest_hash_changed
                && is_valid_sha256_hex(&locked.manifest_sha256);

            if request.coordinate_upgrades {
                if is_version_downgrade {
                    conflicts.push(InstallConflict {
                        path: LOCK_REL_PATH.into(),
                        code: "version_downgrade".into(),
                        message: format!(
                            "coordinated upgrade refused: primary block '{k}' catalog version '{}' is older than locked version '{}'",
                            resolved.version, locked.version
                        ),
                    });
                } else if is_same_version && manifest_hash_changed {
                    conflicts.push(InstallConflict {
                        path: LOCK_REL_PATH.into(),
                        code: "catalog_manifest_mismatch".into(),
                        message: format!(
                            "coordinated upgrade refused: primary block '{k}' version '{}' is unchanged while catalog manifest_sha256 changed ('{}' -> '{}'); refusing silent same-version manifest mutation",
                            resolved.version, locked.manifest_sha256, resolved.manifest_sha256
                        ),
                    });
                }
            }

            if request.coordinate_upgrades
                || is_version_upgrade
                || (!is_same_manifest_primary_repair && manifest_hash_changed)
            {
                let (_, row_wiring) = &wiring_by_phys[row_ws_phys];
                let prefix = if request.coordinate_upgrades {
                    "coordinated upgrade refused"
                } else {
                    "upgrade refused"
                };
                conflicts.extend(validate_stale_row_pre_upgrade_integrity(
                    catalog,
                    digest,
                    k,
                    locked,
                    resolved,
                    workspace,
                    row_ws_root,
                    row_ws_phys,
                    row_wiring,
                    &mut local_owners_cache,
                    prefix,
                )?);
            }
            if !is_same_manifest_primary_repair
                && let Some((code, message)) =
                    validate_reference_package_not_downgraded(k, locked, resolved)
            {
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: code.into(),
                    message,
                });
            }
        } else {
            // Already-locked transitive dependency in primary closure:
            let mut transitive_ok = true;
            if locked.manifest_sha256.is_empty() || !is_valid_sha256_hex(&locked.manifest_sha256) {
                transitive_ok = false;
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
                    transitive_ok = false;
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
                    transitive_ok = false;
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
                    transitive_ok = false;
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
                        transitive_ok = false;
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
            if transitive_ok {
                let (_, row_wiring) = &wiring_by_phys[row_ws_phys];
                conflicts.extend(validate_stale_row_pre_upgrade_integrity(
                    catalog,
                    digest,
                    k,
                    locked,
                    resolved,
                    workspace,
                    row_ws_root,
                    row_ws_phys,
                    row_wiring,
                    &mut local_owners_cache,
                    "upgrade refused",
                )?);
                if let Some((code, message)) =
                    validate_reference_package_not_downgraded(k, locked, resolved)
                {
                    conflicts.push(InstallConflict {
                        path: LOCK_REL_PATH.into(),
                        code: code.into(),
                        message,
                    });
                }
            }
        }
    }

    // Fail closed BEFORE planning if any touched workspace root has malformed manifests or cycles.
    let mut touched_phys_ordered: Vec<PhysicalPathKey> = touched_roots.keys().cloned().collect();
    touched_phys_ordered.sort_by(|a, b| {
        touched_roots[a]
            .ws_root
            .cmp(&touched_roots[b].ws_root)
            .then_with(|| a.cmp(b))
    });

    for ws_phys in &touched_phys_ordered {
        let ws_root = &touched_roots[ws_phys].ws_root;
        let ws_cargo_path = join_workspace_rel_path(ws_root, "Cargo.toml");
        let (_, existing_wiring) = &wiring_by_phys[ws_phys];
        if !existing_wiring.malformed_manifests.is_empty() {
            for malformed in &existing_wiring.malformed_manifests {
                conflicts.push(InstallConflict {
                    path: ws_cargo_path.clone(),
                    code: "malformed_manifest".into(),
                    message: format!("malformed or unreadable workspace manifest: {malformed}"),
                });
            }
            continue;
        }
        let mut preflight_cycles = Vec::new();
        verify_workspace_dependency_cycles(ws_root, existing_wiring, &mut preflight_cycles);
        for message in preflight_cycles {
            conflicts.push(InstallConflict {
                path: ws_cargo_path.clone(),
                code: "dependency_cycle".into(),
                message,
            });
        }
    }

    if !conflicts.is_empty() {
        return Ok(finalize_install_plan(
            BlockInstallPlan {
                target: request.target.clone(),
                workspace_root: primary_ws_root,
                requested_block: request.block_id.clone(),
                catalog_snapshot: index.index_sha256,
                coordinated_lock_keys,
                plan_sha256: String::new(),
                resolved_packages,
                summary: Default::default(),
                operations,
                read_preconditions: Vec::new(),
                conflicts,
                warnings,
            },
            digest,
            request.expected_plan_sha256.as_deref(),
        ));
    }

    // Phase 3: Plan each block task in deterministic topological order across all touched roots.
    let mut any_preflight_blocked = false;

    for task in &planned_tasks {
        let block = &loaded[&task.block_id];
        let ws_root = task.ws_root.as_str();
        let ws_cargo_path = join_workspace_rel_path(ws_root, "Cargo.toml");
        let (_, existing_wiring) = &wiring_by_phys[&task.ws_phys];
        let replaced_for_root = &touched_roots[&task.ws_phys].replaced_members;

        validate_block_compatibility(
            block,
            &task.target,
            request,
            existing_wiring,
            ws_root,
            replaced_for_root,
        )?;

        if block.language != "rust" {
            return Err(HachiError::InvalidArgument(format!(
                "Rust pilot installer supports language 'rust' only (got '{}' for '{}')",
                block.language, block.id
            )));
        }

        let local_cache_key = (task.ws_phys.clone(), task.target.clone());
        if !local_owners_cache.contains_key(&local_cache_key) {
            let scanned = workspace.scan_local_owners_in_workspace(&task.target, ws_root)?;
            local_owners_cache.insert(local_cache_key.clone(), scanned);
        }
        let local_view_owners = local_owners_cache[&local_cache_key].owners.clone();

        let slot = block.slot_for_target(&task.target);
        let owner_key = format!("{slot}-{}", block.layer);
        let lock_key = BlocksLock::key(&task.target, &block.id);

        // Exact mode resolution:
        // - Primary requested block honors exact `request.mode`.
        // - Coordinated sibling row or already-installed transitive dependency preserves its
        //   locked mode when supported.
        // - Newly installed transitive dependency in primary closure inherits `request.mode`
        //   only when supported by its manifest (else its `default_mode`).
        // - Newly needed transitive dependency of a coordinated row uses its `default_mode`.
        let requested_mode_for_block = if task.is_primary_requested {
            request.mode
        } else if let Some(prev) = existing_lock.blocks.get(&lock_key)
            && workspace
                .resolve_physical_path_key(&normalize_workspace_root(&prev.workspace_root))?
                .same_target(&task.ws_phys)
            && block.supported_modes.contains(&prev.mode)
        {
            Some(prev.mode)
        } else if task.is_primary_closure {
            request.mode.filter(|m| block.supported_modes.contains(m))
        } else {
            None
        };
        let mode = block
            .resolve_mode(requested_mode_for_block)
            .map_err(HachiError::InvalidArgument)?;

        let mut preflight_blocked = false;
        if let Some(prev) = existing_lock.blocks.get(&lock_key) {
            if normalize_workspace_root(&prev.workspace_root) != ws_root {
                preflight_blocked = true;
                conflicts.push(InstallConflict {
                    path: LOCK_REL_PATH.into(),
                    code: "workspace_root_conflict".into(),
                    message: format!(
                        "block '{}' for target '{}' is already installed under workspace_root '{}'; refusing silent reassignment to '{}' (remove or migrate '{}' first rather than orphaning its generated files and Cargo wiring)",
                        block.id, task.target, prev.workspace_root, ws_root, prev.workspace_root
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
                        task.target,
                        prev.mode.as_str(),
                        mode.as_str()
                    ),
                });
            }
        }

        let kernel_decision =
            evaluate_kernel_port_for_block(workspace, ws_root, existing_wiring, block)?;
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
                    block.id, task.target, prev.used_kernel_port
                ),
            });
        }

        for message in validate_workspace_package_edition(ws_root, &block.id, existing_wiring) {
            preflight_blocked = true;
            conflicts.push(InstallConflict {
                path: ws_cargo_path.clone(),
                code: "unsupported_workspace_edition".into(),
                message,
            });
        }

        let mut planned_crate_paths = BTreeSet::new();
        if !use_kernel_port && !block.port_copy_files.is_empty() {
            planned_crate_paths.insert(block.rust_crate_rel_dir(ws_root, &slot, "domain"));
        }
        planned_crate_paths.insert(block.rust_crate_rel_dir(ws_root, &slot, &block.layer));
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

        let own_member = format!("crates/shared/{slot}/{}", block.layer);
        for (conflict_path, message) in validate_incompatible_external_owners(
            ws_root,
            &task.target,
            &slot,
            &own_member,
            &block.id,
            &block.incompatible_external_owners,
            &local_view_owners,
            existing_wiring,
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

        for (conflict_path, code, message) in
            validate_generated_crate_file_mappings(ws_root, block, &slot, mode, use_kernel_port)
        {
            conflicts.push(InstallConflict {
                path: conflict_path,
                code,
                message,
            });
        }

        let notice_sha256 =
            resolve_expected_notice_sha256(block).map_err(HachiError::InvalidManifest)?;

        let root_plan = touched_roots
            .get_mut(&task.ws_phys)
            .expect("touched root initialized");
        let mut block_installed_members: Vec<String> = Vec::new();
        let mut block_locked_files: Vec<LockedFile> = Vec::new();
        let mut planned_files: BTreeMap<String, String> = BTreeMap::new();
        let mut managed_crates: Vec<(String, String)> = Vec::new();

        // 1. Domain port crate (when not reusing `shared-kernel-domain`).
        let domain_pkg_name = if use_kernel_port {
            let domain_member = format!("crates/shared/{slot}/domain");
            let domain_pkg = BlockManifest::rust_package_name(&slot, "domain");
            for (conflict_path, message) in validate_kernel_reuse_no_duplicate_local_domain(
                ws_root,
                &domain_member,
                &domain_pkg,
                &block.id,
                existing_wiring,
            ) {
                conflicts.push(InstallConflict {
                    path: conflict_path,
                    code: "duplicate_local_domain".into(),
                    message,
                });
            }
            if !existing_wiring
                .workspace_dep_keys
                .contains_key(CANONICAL_KERNEL_PKG)
            {
                root_plan.new_ws_deps.push(WorkspaceDepSpec::LocalPath {
                    name: CANONICAL_KERNEL_PKG.to_string(),
                    rel_path: relative_path_to_canonical_kernel(ws_root),
                });
            }
            CANONICAL_KERNEL_PKG.to_string()
        } else {
            let domain_member = format!("crates/shared/{slot}/domain");
            let domain_dir = block.rust_crate_rel_dir(ws_root, &slot, "domain");
            let domain_pkg = BlockManifest::rust_package_name(&slot, "domain");
            let domain_lib = BlockManifest::rust_lib_name(&slot, "domain");

            if !block.port_copy_files.is_empty() {
                if let Some(existing_ws_dep) = existing_wiring.workspace_dep_keys.get(&domain_pkg) {
                    for message in validate_local_workspace_dep(
                        ws_root,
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

                root_plan.new_members.push(domain_member.clone());
                block_installed_members.push(domain_member.clone());
                root_plan.planned_crate_packages.insert(
                    domain_member.clone(),
                    projected_generated_crate_package(
                        &domain_pkg,
                        &existing_wiring.workspace_package,
                        &block.msrv,
                    ),
                );
                root_plan
                    .planned_crate_dep_edges
                    .insert(domain_member.clone(), Vec::new());
                root_plan.new_ws_deps.push(WorkspaceDepSpec::LocalPath {
                    name: domain_pkg.clone(),
                    rel_path: domain_member,
                });
            }
            domain_pkg
        };
        let domain_crate_ident = domain_pkg_name.replace('-', "_");

        // 2. Infrastructure/presentation owning crate (`crates/shared/<slot>/<layer>/`).
        let infra_member = format!("crates/shared/{slot}/{}", block.layer);
        let infra_dir = block.rust_crate_rel_dir(ws_root, &slot, &block.layer);
        let infra_pkg = BlockManifest::rust_package_name(&slot, &block.layer);
        let infra_lib = BlockManifest::rust_lib_name(&slot, &block.layer);

        if let Some(existing_ws_dep) = existing_wiring.workspace_dep_keys.get(&infra_pkg) {
            for message in validate_local_workspace_dep(
                ws_root,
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
            ws_root,
            &managed_refs,
            use_kernel_port,
            &block.id,
            existing_wiring,
        ) {
            conflicts.push(InstallConflict {
                path: conflict_path,
                code: "duplicate_package_name".into(),
                message,
            });
        }
        root_plan
            .planned_managed_crates_by_block
            .push(PlannedBlockManagedCrates {
                block_id: block.id.clone(),
                crates: managed_crates,
                use_kernel_port,
            });

        root_plan.new_members.push(infra_member.clone());
        block_installed_members.push(infra_member.clone());
        root_plan.planned_crate_packages.insert(
            infra_member.clone(),
            projected_generated_crate_package(
                &infra_pkg,
                &existing_wiring.workspace_package,
                &block.msrv,
            ),
        );
        root_plan.new_ws_deps.push(WorkspaceDepSpec::LocalPath {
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

        // Scope caller-requested `--feature` strictly to the primary requested block
        // (never propagating to transitive dependencies or coordinated sibling rows).
        let block_requested_features: &[String] = if task.is_primary_requested {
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

                for feat in block_requested_features {
                    if !spec.declares_feature(feat) {
                        return Err(HachiError::InvalidArgument(format!(
                            "block '{}' does not declare optional feature '{feat}' (available: [{}])",
                            block.id,
                            spec.declared_features().join(", ")
                        )));
                    }
                }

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

                // Flag scope:
                // - `--reference-source` applies to the primary requested block AND newly installed
                //   (not already locked) transitive reference dependencies in the primary closure.
                // - Already-installed transitive dependencies and coordinated rows ALWAYS preserve
                //   their own locked source pin.
                // - Newly installed transitive reference dependencies in secondary coordinated
                //   roots inherit that secondary root parent's reference source style (`version`
                //   vs `git-rev`) via `task.inherited_reference_source`, NEVER inheriting
                //   primary-only `--reference-source`, `--reference-git-url`, or `--feature`!
                // - `--reference-git-url` applies strictly to the primary requested block.
                let is_fresh_primary_transitive = task.is_primary_closure
                    && !task.is_primary_requested
                    && !existing_lock.blocks.contains_key(&lock_key);
                let explicit_reference_source =
                    if task.is_primary_requested || is_fresh_primary_transitive {
                        request.reference_source
                    } else {
                        None
                    };
                let explicit_git_override = if task.is_primary_requested {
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
                } else if let Some(prev) = prev_ref {
                    if prev.reference_source_kind.as_deref() == Some("version") {
                        ReferenceSourceMode::VersionPin
                    } else {
                        ReferenceSourceMode::GitRev
                    }
                } else {
                    task.inherited_reference_source
                        .unwrap_or(ReferenceSourceMode::GitRev)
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
                    let prev_ver_owned: Option<String> = prev_ref
                        .filter(|p| p.reference_source_kind.as_deref() == Some("version"))
                        .and_then(|prev| {
                            prev.reference_version.as_deref().map(|v| format!("={v}"))
                        });
                    let prev_locked_pin =
                        prev_ref.and_then(|prev| match prev.reference_source_kind.as_deref() {
                            Some("version") => prev_ver_owned
                                .as_deref()
                                .map(|v| ExpectedReferencePin::Version { version: v }),
                            Some("git-rev") => prev.reference_git_url.as_deref().map(|pg| {
                                ExpectedReferencePin::GitRev {
                                    git: pg,
                                    rev: prev.rev.as_str(),
                                }
                            }),
                            _ => None,
                        });
                    let prev_locked_df = prev_ref.and_then(|p| p.reference_default_features);
                    for message in validate_reference_workspace_dep(
                        ws_root,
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

                // When upgrading a previously locked reference wrapper whose generated `Cargo.toml`
                // is pristine (`on_disk_sha256 == locked.base_sha256`), validate its prior on-disk
                // edges against the PRIOR trusted lock (still rejecting any foreign/unauthorized
                // edges!) so features migrating between `optional_features` and
                // `target_gated_features` regenerate cleanly and are validated post-regeneration
                // against `proposed_wiring`.
                let infra_cargo_path = format!("{infra_dir}/Cargo.toml");
                let pristine_prior_ref = prev_ref
                    .filter(|prev| {
                        prev.reference_package.as_deref() == Some(spec.package_name.as_str())
                            && prev.owner_crate_path == infra_member
                    })
                    .and_then(|prev| {
                        let (_, base_sha) = existing_lock
                            .find_file_base_sha256_for_key(&lock_key, &infra_cargo_path)?;
                        if !is_valid_sha256_hex(base_sha) {
                            return None;
                        }
                        let on_disk = workspace.read_file(&infra_cargo_path).ok().flatten()?;
                        let actual_sha = digest.sha256_hex(on_disk.as_bytes());
                        (actual_sha == base_sha).then_some(prev)
                    });

                let (check_normal_set, check_target_set) = if let Some(prev) = pristine_prior_ref {
                    // Reject any foreign crate edges in the prior owning `Cargo.toml` even if
                    // `base_sha256` matched on disk.
                    let prior_port_pkg: Option<String> = if prev.used_kernel_port {
                        Some(CANONICAL_KERNEL_PKG.to_string())
                    } else if prev
                        .installed_members
                        .iter()
                        .any(|m| m.ends_with("/domain"))
                    {
                        Some(BlockManifest::rust_package_name(&prev.slot, "domain"))
                    } else {
                        None
                    };
                    if let Some(existing_owner_edges) =
                        existing_wiring.crate_dep_edges.get(&infra_member)
                    {
                        for edge in existing_owner_edges {
                            let is_clean_prior_port =
                                prior_port_pkg.as_deref().is_some_and(|p| edge.key == p)
                                    && edge.kind == CrateDepKind::Normal
                                    && edge.workspace
                                    && edge.target_cfg.is_none()
                                    && edge.optional != Some(true)
                                    && edge.version.is_none()
                                    && edge.git.is_none()
                                    && edge.rev.is_none()
                                    && edge.branch.is_none()
                                    && edge.tag.is_none()
                                    && edge.path.is_none()
                                    && edge.registry.is_none()
                                    && edge.registry_index.is_none()
                                    && edge.package_alias.is_none()
                                    && edge.default_features.is_none()
                                    && edge.features.is_empty()
                                    && edge.extra_keys.is_empty()
                                    && edge.invalid_keys.is_empty();
                            let is_ref_edge =
                                edge.kind == CrateDepKind::Normal && edge.key == spec.package_name;
                            if !is_clean_prior_port && !is_ref_edge {
                                conflicts.push(InstallConflict {
                                    path: infra_cargo_path.clone(),
                                    code: "reference_edge_conflict".into(),
                                    message: format!(
                                        "{infra_cargo_path} declares unauthorized foreign dependency edge '{}' prior to upgrade",
                                        crate::validation::format_dep_edge(edge)
                                    ),
                                });
                            }
                        }
                    }
                    let prior_normal: BTreeSet<String> = prev
                        .reference_features
                        .iter()
                        .filter(|f| !prev.target_gated_features.contains_key(*f))
                        .cloned()
                        .collect();
                    let mut prior_by_cfg: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
                    for (feat, cfg) in &prev.target_gated_features {
                        prior_by_cfg
                            .entry(cfg.clone())
                            .or_default()
                            .insert(feat.clone());
                    }
                    (prior_normal, prior_by_cfg)
                } else {
                    let expected_normal_set: BTreeSet<String> =
                        normal_feats.iter().cloned().collect();
                    let expected_target_set: BTreeMap<String, BTreeSet<String>> = target_feats
                        .iter()
                        .map(|(cfg, fs)| (cfg.clone(), fs.iter().cloned().collect()))
                        .collect();
                    (expected_normal_set, expected_target_set)
                };

                for (conflict_path, message) in validate_reference_crate_edges(
                    ws_root,
                    &infra_member,
                    &spec.package_name,
                    &check_normal_set,
                    &check_target_set,
                    false,
                    existing_wiring,
                ) {
                    conflicts.push(InstallConflict {
                        path: conflict_path,
                        code: "reference_edge_conflict".into(),
                        message,
                    });
                }

                root_plan
                    .new_ws_deps
                    .push(WorkspaceDepSpec::ExternalPinned {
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
                if let Some(bad_feat) = block_requested_features.first() {
                    return Err(HachiError::InvalidArgument(format!(
                        "block '{}' in copy mode does not accept Cargo feature '{bad_feat}'; use reference mode for optional Cargo features",
                        block.id
                    )));
                }
                if let Some(spec) = block.reference.as_ref() {
                    for (conflict_path, message) in validate_copy_mode_no_stale_external_pin(
                        ws_root,
                        &infra_member,
                        &spec.package_name,
                        &block.id,
                        existing_wiring,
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

        let expected_owns_set: BTreeSet<String> = owns_external.iter().cloned().collect();
        for (conflict_path, code, message) in validate_owner_registry_conflicts(
            ws_root,
            &block.id,
            &owner_key,
            &infra_member,
            &infra_pkg,
            mode.as_str(),
            &expected_owns_set,
            &block.incompatible_external_owners,
            ref_pkg_name.as_deref(),
            notice_sha256.as_deref(),
            existing_wiring,
            OwnerRegistryMode::PreInstall,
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
        root_plan
            .planned_crate_dep_edges
            .insert(infra_member.clone(), observed_infra_edges);
        let infra_cargo = workspace.render_canonical_crate_cargo_toml(
            &infra_pkg,
            &infra_lib,
            &existing_wiring.workspace_package,
            &block.msrv,
            &infra_edges,
        )?;
        planned_files.insert(format!("{infra_dir}/Cargo.toml"), infra_cargo);

        // 3. Detect orphan artifacts, cross-lock path overlaps, local edits, and untracked files.
        let planned_file_paths: BTreeSet<String> = planned_files
            .keys()
            .map(|p| normalize_repo_rel_path(p))
            .collect();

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
                        task.target,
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
                        block.id, task.target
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
                        block.id, task.target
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
                    let repair_corrupted_digest_noop = task.is_primary_requested
                        && !is_valid_sha256_hex(base_sha)
                        && existing_text == content;
                    if actual_sha != base_sha && !repair_corrupted_digest_noop {
                        conflicts.push(InstallConflict {
                            path: repo_path.clone(),
                            code: "locally_modified".into(),
                            message: format!(
                                "refusing to overwrite locally edited file '{repo_path}' (installed by '{}'; expected base_sha256 {base_sha}, found {actual_sha})",
                                owner_block.id
                            ),
                        });
                    }
                } else if task.is_coordinated_upgrade {
                    conflicts.push(InstallConflict {
                        path: repo_path.clone(),
                        code: "untracked_existing_file".into(),
                        message: format!(
                            "coordinated upgrade refused: existing file '{repo_path}' for '{lock_key}' is missing from .hachi/blocks.lock.toml"
                        ),
                    });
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

            root_plan.planned_op_paths.push(repo_path.clone());
            operations.push(PlannedOp {
                path: repo_path.clone(),
                action,
                owner_target: task.target.clone(),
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
                actual_sha256: None,
            });
        }

        root_plan.new_owners.push(OwnerEntrySpec {
            owner_key: owner_key.clone(),
            crate_path: infra_member.clone(),
            package_name: infra_pkg.clone(),
            block_id: block.id.clone(),
            mode: mode.as_str().to_string(),
            owns_external,
            notice_sha256: notice_sha256.clone(),
        });
        root_plan.new_owner_slots.push((
            owner_key.clone(),
            task.target.clone(),
            slot.clone(),
            block.layer.clone(),
        ));
        root_plan.resolved_ids.push(block.id.clone());

        resolved_packages.push(ResolvedPackagePin {
            target: task.target.clone(),
            workspace_root: ws_root.to_string(),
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
                target: task.target.clone(),
                workspace_root: ws_root.to_string(),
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

    // Phase 4: For EVERY touched physical workspace root, project the full post-install
    // workspace state (`proposed_wiring`) and run the EXACT unified validation pipeline
    // matching `verify` across ALL rows (planned AND retained) BEFORE emitting workspace patches!
    let mut reexpanded_inspected_digests: BTreeMap<String, String> = BTreeMap::new();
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

        for ws_phys in &touched_phys_ordered {
            let root_plan = &touched_roots[ws_phys];
            let ws_root = root_plan.ws_root.as_str();
            let ws_cargo_path = join_workspace_rel_path(ws_root, "Cargo.toml");
            let (_, existing_wiring) = &wiring_by_phys[ws_phys];

            let needs_reexpansion = !root_plan.new_members.is_empty()
                && (!existing_wiring.workspace_excludes.is_empty()
                    || !existing_wiring.workspace_member_globs.is_empty()
                    || !existing_wiring.workspace_default_member_globs.is_empty());

            let reexpanded_wiring_opt = if needs_reexpansion {
                let reexpanded = workspace.inspect_workspace_wiring_with_planned_members(
                    ws_root,
                    &root_plan.new_members,
                )?;
                for (path, sha) in &reexpanded.inspected_manifest_digests {
                    reexpanded_inspected_digests
                        .entry(path.clone())
                        .or_insert_with(|| sha.clone());
                }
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
            let base_wiring = reexpanded_wiring_opt.as_ref().unwrap_or(existing_wiring);

            // Reject duplicate owner keys within the same touched root.
            let mut closure_owner_keys: BTreeMap<&str, &str> = BTreeMap::new();
            for spec in &root_plan.new_owners {
                if let Some(&prev_block) = closure_owner_keys.get(spec.owner_key.as_str())
                    && prev_block != spec.block_id.as_str()
                {
                    let owners_path = join_workspace_rel_path(ws_root, "dependency-owners.toml");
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

            // Reject conflicting final `[workspace.dependencies]` keys in this root.
            let mut planned_local_dep_names: BTreeMap<String, String> = BTreeMap::new();
            for (row_key, row_locked) in &updated_lock.blocks {
                let row_ws_root = normalize_workspace_root(&row_locked.workspace_root);
                let row_ws_phys = workspace.resolve_physical_path_key(&row_ws_root)?;
                if !row_ws_phys.same_target(ws_phys) {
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
                        CANONICAL_KERNEL_PKG.to_string(),
                        format!("reused '{CANONICAL_KERNEL_PKG}' ({row_key})"),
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
            for spec in &root_plan.new_ws_deps {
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
                if !row_ws_phys.same_target(ws_phys) {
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
                &root_plan.replaced_members,
                &root_plan.new_members,
                &root_plan.new_ws_deps,
                &root_plan.planned_crate_packages,
                &root_plan.planned_crate_dep_edges,
                &root_plan.new_owners,
            );

            // Build proposed local owners per target hosted in this physical root.
            let mut proposed_owners_by_target: BTreeMap<String, Vec<LocalOwner>> = BTreeMap::new();
            for target in &root_plan.owner_targets {
                let cache_key = (ws_phys.clone(), target.clone());
                let base_owners = local_owners_cache
                    .get(&cache_key)
                    .map(|v| v.owners.clone())
                    .unwrap_or_default();
                proposed_owners_by_target.insert(target.clone(), base_owners);
            }
            for (spec, (_, target, slot, layer)) in root_plan
                .new_owners
                .iter()
                .zip(root_plan.new_owner_slots.iter())
            {
                proposed_owners_by_target
                    .entry(target.clone())
                    .or_default()
                    .push(LocalOwner {
                        target: target.clone(),
                        workspace_root: ws_root.to_string(),
                        slot: slot.clone(),
                        layer: layer.clone(),
                        crate_path: join_workspace_rel_path(ws_root, &spec.crate_path),
                        package_name: spec.package_name.clone(),
                        owns_external: spec.owns_external.clone(),
                        source: "planned".into(),
                        is_kernel_port: false,
                    });
            }

            // Unified workspace-level validation on `proposed_wiring`.
            for (conflict_path, message) in
                validate_missing_workspace_dependencies(ws_root, &proposed_wiring)
            {
                push_unique(conflict_path, "missing_workspace_dependency", message);
            }
            for (conflict_path, message) in
                validate_all_workspace_package_collisions(ws_root, &proposed_wiring)
            {
                push_unique(conflict_path, "duplicate_package_name", message);
            }
            for (conflict_path, message) in
                validate_all_workspace_inheritance(ws_root, &proposed_wiring)
            {
                push_unique(conflict_path, "missing_workspace_inheritance", message);
            }
            let mut post_cycles = Vec::new();
            verify_workspace_dependency_cycles(ws_root, &proposed_wiring, &mut post_cycles);
            for message in post_cycles {
                push_unique(ws_cargo_path.clone(), "dependency_cycle", message);
            }
            for entry in &root_plan.planned_managed_crates_by_block {
                let managed_refs: Vec<(&str, &str)> = entry
                    .crates
                    .iter()
                    .map(|(m, p)| (m.as_str(), p.as_str()))
                    .collect();
                for (conflict_path, message) in validate_managed_package_name_collisions(
                    ws_root,
                    &managed_refs,
                    entry.use_kernel_port,
                    &entry.block_id,
                    &proposed_wiring,
                ) {
                    push_unique(conflict_path, "duplicate_package_name", message);
                }
            }

            let planned_paths: Vec<&str> = root_plan
                .planned_op_paths
                .iter()
                .map(String::as_str)
                .collect();

            if !base_wiring.workspace_member_globs.is_empty() {
                if !planned_paths.is_empty() {
                    for (conflict_path, message) in validate_planned_workspace_glob_conflicts(
                        ws_root,
                        &planned_paths,
                        &root_plan.new_members,
                        |dir_rel| {
                            let rel =
                                join_workspace_rel_path(ws_root, &format!("{dir_rel}/Cargo.toml"));
                            Ok(workspace.read_file(&rel)?.is_some())
                        },
                        &request.block_id,
                        base_wiring,
                    )? {
                        push_unique(conflict_path, "workspace_glob_conflict", message);
                    }
                }
                for (conflict_path, message) in validate_unmatched_workspace_member_globs(
                    ws_root,
                    base_wiring,
                    &root_plan.new_members,
                ) {
                    push_unique(conflict_path, "workspace_glob_conflict", message);
                }
            }

            for (conflict_path, message) in validate_workspace_default_members(
                ws_root,
                &proposed_wiring,
                &planned_paths,
                &root_plan.new_members,
            ) {
                push_unique(conflict_path, "workspace_default_member_conflict", message);
            }

            let (planned_dirs_in_ws, _) =
                extract_planned_dirs_and_files(ws_root, &planned_paths, &root_plan.new_members);
            for (conflict_path, message) in validate_enclosing_ancestor_workspace_captures(
                ws_root,
                &proposed_wiring,
                &planned_dirs_in_ws,
                &request.block_id,
            ) {
                push_unique(conflict_path, "ancestor_workspace_conflict", message);
            }

            // Shared row-level structural validation against `proposed_wiring` for EVERY lock
            // row (planned, coordinated, AND retained!) hosted in this physical workspace root!
            if !resolved_packages.is_empty() {
                for row_locked in updated_lock.blocks.values() {
                    let row_ws_root = normalize_workspace_root(&row_locked.workspace_root);
                    let row_ws_phys = workspace.resolve_physical_path_key(&row_ws_root)?;
                    if !row_ws_phys.same_target(ws_phys) {
                        continue;
                    }
                    let row_manifest_opt = loaded
                        .get(&row_locked.id)
                        .or_else(|| lock_manifests.get(&row_locked.id));
                    let row_scope = row_manifest_opt
                        .map(RowWiringScope::CurrentManifest)
                        .unwrap_or(RowWiringScope::LockOnly);
                    let owners_override = proposed_owners_by_target
                        .get(&row_locked.target)
                        .map(Vec::as_slice);
                    for (conflict_path, code, message) in validate_lock_row_structural_wiring(
                        row_locked,
                        row_scope,
                        workspace,
                        ws_root,
                        ws_phys,
                        &proposed_wiring,
                        owners_override,
                        &mut local_owners_cache,
                    )? {
                        push_unique(conflict_path, &code, message);
                    }
                }
            }
        }

        // Shared projected-lock coherence check across EVERY root in the projected final lock map.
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

        // Pairwise logical + physical (canonical path / hardlink inode) managed-path overlap check
        // across EVERY pair in the entire projected final lock set (including retained/retained
        // pairs!), shared identically with `verify.rs`.
        let overlap_result = validate_lock_managed_path_overlaps(&ownership_by_key);
        for lock_key in &overlap_result.failed_keys {
            if let Some(msgs) = overlap_result.issues_by_key.get(lock_key)
                && !msgs.is_empty()
            {
                for msg in msgs {
                    push_unique(LOCK_REL_PATH.into(), "managed_path_overlap", msg.clone());
                }
            } else {
                push_unique(
                    LOCK_REL_PATH.into(),
                    "managed_path_overlap",
                    format!(
                        "managed path overlap: lock entry '{lock_key}' overlaps another lock entry in {LOCK_REL_PATH}"
                    ),
                );
            }
        }
    }

    // Phase 5: Emit non-destructive workspace patches for every touched root + unified lockfile
    // + semantic read preconditions on retained roots/files strictly when zero conflicts remain.
    let mut read_preconditions: Vec<ReadPrecondition> = Vec::new();
    if !resolved_packages.is_empty() && conflicts.is_empty() {
        let all_resolved_ids: Vec<String> = resolved_packages
            .iter()
            .map(|p| p.block_id.clone())
            .collect();

        for ws_phys in &touched_phys_ordered {
            let root_plan = &touched_roots[ws_phys];
            if root_plan.resolved_ids.is_empty() {
                continue;
            }
            let ws_root = root_plan.ws_root.as_str();
            let ws_owner_target = root_plan.effective_owner_target();
            let ws_cargo_path = join_workspace_rel_path(ws_root, "Cargo.toml");
            let (_, existing_wiring) = &wiring_by_phys[ws_phys];

            let old_ws_cargo = match &existing_wiring.raw_workspace_cargo {
                Some(raw) => raw.clone(),
                None => workspace.read_file(&ws_cargo_path)?.ok_or_else(|| {
                    HachiError::InvalidManifest(format!(
                        "consumer workspace manifest '{ws_cargo_path}' not found"
                    ))
                })?,
            };
            let new_ws_cargo = workspace.patch_cargo_workspace_non_destructive(
                &old_ws_cargo,
                &root_plan.new_members,
                &root_plan.new_ws_deps,
            )?;
            push_file_op(
                &mut operations,
                digest,
                ws_cargo_path,
                &ws_owner_target,
                Some(&old_ws_cargo),
                new_ws_cargo,
                &root_plan.resolved_ids,
            );

            let owners_path = join_workspace_rel_path(ws_root, "dependency-owners.toml");
            let old_owners = if existing_wiring.raw_owners_toml.is_some()
                || existing_wiring.raw_workspace_cargo.is_some()
            {
                existing_wiring.raw_owners_toml.clone()
            } else {
                workspace.read_file(&owners_path)?
            };
            let new_owners_text = workspace.patch_dependency_owners_non_destructive(
                old_owners.as_deref(),
                &root_plan.new_owners,
            )?;
            push_file_op(
                &mut operations,
                digest,
                owners_path,
                &ws_owner_target,
                old_owners.as_deref(),
                new_owners_text,
                &root_plan.resolved_ids,
            );
        }

        // Bind `.hachi/blocks.lock.toml` write preconditions strictly to the EXACT initial raw
        // lock snapshot read at the start of `plan_install` (zero second disk read / zero TOCTOU).
        let new_lock_text = workspace.render_lock(&updated_lock)?;
        push_file_op(
            &mut operations,
            digest,
            LOCK_REL_PATH.into(),
            "_cross_target",
            initial_lock_raw.as_deref(),
            new_lock_text,
            &all_resolved_ids,
        );

        // Bind semantic read preconditions to:
        // 1. ALL inspected read-only Cargo & owner manifests across touched AND retained roots
        //    (workspace manifests, retained managed crate Cargo.toml, unmanaged member Cargo.toml,
        //    local path-dep Cargo.toml, enclosing external/ancestor workspace Cargo.toml, and
        //    retained dependency-owners.toml) -> `ExactSha256`.
        // 2. ALL in-repo selected catalog files (index.toml, block manifests, templates, and
        //    in-repo cache files read during planning) -> `ExactSha256`.
        // 3. Reused canonical kernel manifest (`contracts/crates/shared/kernel/domain/Cargo.toml`)
        //    when applicable -> `ExactSha256`.
        // 4. Retained managed non-manifest source files (e.g. `*.rs`) -> `ExistsRegularFile`
        //    (rejecting deletion or symlink swap while preserving allowed local source edits!).
        let written_paths: BTreeSet<String> = operations
            .iter()
            .map(|op| normalize_repo_rel_path(&op.path))
            .collect();
        let mut pre_map: BTreeMap<String, ReadPreconditionKind> = BTreeMap::new();
        let insert_exact =
            |pre_map: &mut BTreeMap<String, ReadPreconditionKind>, path: String, sha: String| {
                let norm = normalize_repo_rel_path(&path);
                if norm == "."
                    || written_paths.contains(&norm)
                    || norm.contains('\\')
                    || norm.starts_with('/')
                    || norm
                        .split('/')
                        .any(|s| s == ".." || s.eq_ignore_ascii_case(".git"))
                {
                    return;
                }
                pre_map.insert(norm, ReadPreconditionKind::ExactSha256(sha));
            };

        for (_, wiring) in wiring_by_phys.values() {
            for (path, sha) in &wiring.inspected_manifest_digests {
                insert_exact(&mut pre_map, path.clone(), sha.clone());
            }
        }
        for (path, sha) in reexpanded_inspected_digests {
            let norm = normalize_repo_rel_path(&path);
            if !pre_map.contains_key(&norm) {
                insert_exact(&mut pre_map, norm, sha);
            }
        }
        for (path, sha) in catalog.in_repo_read_digests() {
            insert_exact(&mut pre_map, path, sha);
        }
        if updated_lock.blocks.values().any(|b| b.used_kernel_port) {
            let kernel_cargo = "contracts/crates/shared/kernel/domain/Cargo.toml".to_string();
            if !written_paths.contains(&kernel_cargo)
                && !pre_map.contains_key(&kernel_cargo)
                && let Some(contents) = workspace.read_file(&kernel_cargo)?
            {
                let sha = digest.sha256_hex(contents.as_bytes());
                insert_exact(&mut pre_map, kernel_cargo, sha);
            }
        }

        let mut retained_ws_roots: BTreeSet<String> = BTreeSet::new();
        let is_cargo_manifest = |p: &str| p == "Cargo.toml" || p.ends_with("/Cargo.toml");

        for (k, locked) in &updated_lock.blocks {
            if scheduled_keys.contains(k) {
                continue;
            }
            retained_ws_roots.insert(normalize_workspace_root(&locked.workspace_root));
            let mut retained_paths: BTreeSet<String> = locked
                .files
                .iter()
                .map(|f| normalize_repo_rel_path(&f.path))
                .collect();
            if let Some(manifest) = loaded
                .get(&locked.id)
                .or_else(|| lock_manifests.get(&locked.id))
            {
                retained_paths.extend(derive_expected_managed_file_paths(locked, manifest));
            }
            for norm in retained_paths {
                if written_paths.contains(&norm) {
                    continue;
                }
                if is_cargo_manifest(&norm) {
                    if !pre_map.contains_key(&norm)
                        && let Some(contents) = workspace.read_file(&norm)?
                    {
                        let sha = digest.sha256_hex(contents.as_bytes());
                        insert_exact(&mut pre_map, norm, sha);
                    }
                } else {
                    pre_map
                        .entry(norm)
                        .or_insert(ReadPreconditionKind::ExistsRegularFile);
                }
            }
        }

        for ws_root in retained_ws_roots {
            for rel in ["Cargo.toml", "dependency-owners.toml"] {
                let path = normalize_repo_rel_path(&join_workspace_rel_path(&ws_root, rel));
                if written_paths.contains(&path) || pre_map.contains_key(&path) {
                    continue;
                }
                if let Some(contents) = workspace.read_file(&path)? {
                    let sha = digest.sha256_hex(contents.as_bytes());
                    insert_exact(&mut pre_map, path, sha);
                }
            }
        }

        read_preconditions = pre_map
            .into_iter()
            .map(|(path, kind)| ReadPrecondition { path, kind })
            .collect();
    }

    Ok(finalize_install_plan(
        BlockInstallPlan {
            target: request.target.clone(),
            workspace_root: primary_ws_root,
            requested_block: request.block_id.clone(),
            catalog_snapshot: index.index_sha256,
            coordinated_lock_keys,
            plan_sha256: String::new(),
            resolved_packages,
            summary: Default::default(),
            operations,
            read_preconditions,
            conflicts,
            warnings,
        },
        digest,
        request.expected_plan_sha256.as_deref(),
    ))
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
    target: &str,
    request: &InstallRequest,
    existing_wiring: &WorkspaceWiringSnapshot,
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
    if !block.targets.iter().any(|t| t == target) {
        return Err(HachiError::InvalidArgument(format!(
            "block '{}' does not support target '{}' (supported: {})",
            block.id,
            target,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{CrateDepEdgeSpec, KernelCrateApi, KernelManifestObserved};
    use blocks_domain::model::{
        BlockProvenance, BlockRole, CatalogIndexEntry, CatalogSnapshot, CopyMapping, FileDigest,
        UpdatePolicy,
    };
    use std::cell::{Cell, RefCell};

    struct TestDigest;
    impl DigestPort for TestDigest {
        fn sha256_hex(&self, bytes: &[u8]) -> String {
            let mut h1: u128 = 0x6a09e667f3bcc908bb67ae8584caa73b;
            let mut h2: u128 = 0x3c6ef372fe94f82ba54ff53a5f1d36f1;
            for &b in bytes {
                h1 = h1.wrapping_mul(1_099_511_628_211).wrapping_add(b as u128);
                h2 = h2
                    .wrapping_mul(1_099_511_628_233)
                    .wrapping_add((b ^ 0x5a) as u128);
            }
            format!("{h1:032x}{h2:032x}")
        }
    }

    struct SingleBlockCatalog {
        manifest: BlockManifest,
        dist_lib: Vec<u8>,
        in_repo_reads: BTreeMap<String, String>,
    }

    impl CatalogStore for SingleBlockCatalog {
        fn load_index(&self) -> Result<CatalogSnapshot> {
            Ok(CatalogSnapshot {
                catalog_id: "test".into(),
                catalog_version: "0.1.0".into(),
                index_sha256: "1".repeat(64),
                entries: vec![CatalogIndexEntry {
                    source_kind: self.manifest.provenance.source_kind,
                    source_root: None,
                    id: self.manifest.id.clone(),
                    version: self.manifest.version.clone(),
                    manifest_path: "blocks/test-clock.toml".into(),
                    manifest_sha256: self.manifest.manifest_sha256.clone(),
                    title: self.manifest.title.clone(),
                    summary: self.manifest.summary.clone(),
                    category: self.manifest.category.clone(),
                    capability: self.manifest.capability.clone(),
                    language: self.manifest.language.clone(),
                    layer: self.manifest.layer.clone(),
                    role: self.manifest.role,
                    provider: self.manifest.provider.clone(),
                    targets: self.manifest.targets.clone(),
                    msrv: self.manifest.msrv.clone(),
                    license: self.manifest.license.clone(),
                    availability: self.manifest.availability,
                    features: vec![],
                    tags: vec![],
                    requires_blocks: vec![],
                    wraps_external: vec![],
                    supported_modes: self.manifest.supported_modes.clone(),
                    default_mode: self.manifest.default_mode,
                    reuse_kernel_port: false,
                }],
                warnings: vec![],
            })
        }
        fn load_manifest(&self, id: &str) -> Result<BlockManifest> {
            assert_eq!(id, self.manifest.id);
            Ok(self.manifest.clone())
        }
        fn read_template_file(&self, _: &BlockManifest, _: &str) -> Result<Vec<u8>> {
            unreachable!()
        }
        fn has_distribution_bundle(&self, _: &BlockManifest) -> Result<bool> {
            Ok(true)
        }
        fn read_distribution_file(&self, _: &BlockManifest, _: &str) -> Result<Vec<u8>> {
            Ok(self.dist_lib.clone())
        }
        fn in_repo_read_digests(&self) -> BTreeMap<String, String> {
            self.in_repo_reads.clone()
        }
    }

    struct ConcurrentMutationSpyWorkspace {
        lock_reads: Cell<usize>,
        direct_lock_file_reads: Cell<usize>,
        initial_lock_raw: String,
        mutated_lock_raw: RefCell<String>,
        ws_cargo_raw: String,
    }

    impl WorkspaceStore for ConcurrentMutationSpyWorkspace {
        fn read_file(&self, rel_path: &str) -> Result<Option<String>> {
            if rel_path == LOCK_REL_PATH {
                self.direct_lock_file_reads
                    .set(self.direct_lock_file_reads.get() + 1);
                return Ok(Some(self.mutated_lock_raw.borrow().clone()));
            }
            if rel_path == "sdk/Cargo.toml" {
                return Ok(Some(self.ws_cargo_raw.clone()));
            }
            Ok(None)
        }

        fn read_lock_with_raw(&self) -> Result<(BlocksLock, Option<String>)> {
            self.lock_reads.set(self.lock_reads.get() + 1);
            // Simulate a concurrent install writing a brand-new lock immediately after the
            // initial snapshot was read by `plan_install`.
            *self.mutated_lock_raw.borrow_mut() =
                "# concurrently written by another installer\nschema_version = 1\n".into();
            Ok((BlocksLock::new(), Some(self.initial_lock_raw.clone())))
        }

        fn render_lock(&self, _: &BlocksLock) -> Result<String> {
            Ok("# rendered lock\nschema_version = 1\n".into())
        }

        fn scan_local_owners(&self, _: Option<&str>) -> Result<WorkspaceLocalView> {
            Ok(WorkspaceLocalView::default())
        }

        fn scan_local_owners_in_workspace(&self, _: &str, _: &str) -> Result<WorkspaceLocalView> {
            Ok(WorkspaceLocalView::default())
        }

        fn patch_cargo_workspace_non_destructive(
            &self,
            cargo_toml: &str,
            _: &[String],
            _: &[WorkspaceDepSpec],
        ) -> Result<String> {
            Ok(format!("{cargo_toml}\n# patched\n"))
        }

        fn render_canonical_crate_cargo_toml(
            &self,
            package_name: &str,
            lib_name: &str,
            _: &WorkspacePackageFields,
            _: &str,
            _: &[CrateDepEdgeSpec],
        ) -> Result<String> {
            Ok(format!(
                "[package]\nname = \"{package_name}\"\nedition = \"2024\"\n\n[lib]\nname = \"{lib_name}\"\n"
            ))
        }

        fn patch_dependency_owners_non_destructive(
            &self,
            _: Option<&str>,
            _: &[OwnerEntrySpec],
        ) -> Result<String> {
            Ok("[owners]\n".into())
        }

        fn inspect_workspace_wiring(&self, _: &str) -> Result<WorkspaceWiringSnapshot> {
            let mut digests = BTreeMap::new();
            digests.insert(
                "sdk/Cargo.toml".into(),
                TestDigest.sha256_hex(self.ws_cargo_raw.as_bytes()),
            );
            digests.insert(
                "sdk/app/Cargo.toml".into(),
                TestDigest.sha256_hex(b"[package]\nname = \"app\"\n"),
            );
            Ok(WorkspaceWiringSnapshot {
                workspace_package: WorkspacePackageFields {
                    has_version: true,
                    has_edition: true,
                    edition: Some("2024".into()),
                    has_rust_version: true,
                    rust_version: Some("1.89".into()),
                    has_license: true,
                    ..Default::default()
                },
                raw_workspace_cargo: Some(self.ws_cargo_raw.clone()),
                inspected_manifest_digests: digests,
                ..Default::default()
            })
        }

        fn inspect_workspace_wiring_with_planned_members(
            &self,
            ws_root: &str,
            _: &[String],
        ) -> Result<WorkspaceWiringSnapshot> {
            self.inspect_workspace_wiring(ws_root)
        }

        fn resolve_physical_path_key(&self, repo_rel_path: &str) -> Result<PhysicalPathKey> {
            Ok(PhysicalPathKey {
                canonical_path: format!("/virtual/{repo_rel_path}"),
                file_id: None,
            })
        }

        fn inspect_canonical_kernel_manifest(&self) -> Result<Option<KernelManifestObserved>> {
            Ok(None)
        }

        fn inspect_canonical_kernel_api(
            &self,
            _: &str,
        ) -> Result<std::result::Result<KernelCrateApi, String>> {
            Ok(Err("no kernel".into()))
        }
    }

    #[test]
    fn plan_install_reads_lock_once_and_binds_pre_sha256_to_initial_snapshot() {
        let dist_lib = b"pub fn now() -> i64 { 0 }\n".to_vec();
        let dist_lib_sha = TestDigest.sha256_hex(&dist_lib);
        let dist_tree = TestDigest.sha256_hex(
            canonical_tree_manifest(vec![("src/lib.rs".into(), dist_lib_sha.clone())]).as_bytes(),
        );
        let catalog_manifest_sha = TestDigest.sha256_hex(b"id = 'test-clock'\n");
        let mut in_repo_reads = BTreeMap::new();
        in_repo_reads.insert(
            ".hachi/product/catalog/blocks/test-clock.toml".into(),
            catalog_manifest_sha.clone(),
        );
        let catalog = SingleBlockCatalog {
            manifest: BlockManifest {
                schema_version: 1,
                id: "test-clock".into(),
                version: "0.1.0".into(),
                manifest_sha256: catalog_manifest_sha.clone(),
                title: "Test Clock".into(),
                summary: "Test".into(),
                category: "core".into(),
                capability: "clock".into(),
                language: "rust".into(),
                layer: "infrastructure".into(),
                role: BlockRole::Adapter,
                provider: "test".into(),
                targets: vec!["rust-sdk".into()],
                msrv: "1.89".into(),
                license: "Apache-2.0".into(),
                availability: BlockAvailability::Installable,
                features: vec![],
                tags: vec![],
                requires_blocks: vec![],
                wraps_external: vec![],
                incompatible_external_owners: vec![],
                supported_modes: vec![InstallMode::Copy],
                default_mode: InstallMode::Copy,
                reuse_kernel_port: false,
                target_slots: BTreeMap::new(),
                provenance: BlockProvenance {
                    source_kind: CatalogSourceKind::ProjectLocal,
                    source_root: None,
                    repo: "https://example.com/clock.git".into(),
                    subdir: ".".into(),
                    tag: "v0.1.0".into(),
                    rev: "1".repeat(40),
                    distribution_tree_sha256: dist_tree,
                    templates_dir: String::new(),
                    templates_tree_sha256: String::new(),
                    notice_path: String::new(),
                    update_policy: UpdatePolicy::Pinned,
                },
                reference: None,
                port_copy_files: vec![CopyMapping {
                    from: CopySource::Distribution,
                    source: "src/lib.rs".into(),
                    dest: "src/lib.rs".into(),
                }],
                copy_files: vec![CopyMapping {
                    from: CopySource::Distribution,
                    source: "src/lib.rs".into(),
                    dest: "src/lib.rs".into(),
                }],
                kernel_copy_files: vec![],
                template_files: vec![],
                distribution_files: vec![FileDigest {
                    path: "src/lib.rs".into(),
                    sha256: dist_lib_sha,
                }],
            },
            dist_lib,
            in_repo_reads,
        };

        let initial_lock_raw = "# initial lock snapshot\nschema_version = 1\n".to_string();
        let expected_pre_sha = TestDigest.sha256_hex(initial_lock_raw.as_bytes());
        let workspace = ConcurrentMutationSpyWorkspace {
            lock_reads: Cell::new(0),
            direct_lock_file_reads: Cell::new(0),
            initial_lock_raw,
            mutated_lock_raw: RefCell::new(String::new()),
            ws_cargo_raw: "[workspace]\nmembers = [\"app\"]\n".into(),
        };

        let req = InstallRequest {
            block_id: "test-clock".into(),
            target: "rust-sdk".into(),
            workspace_root: Some("sdk".into()),
            mode: Some(InstallMode::Copy),
            reference_source: None,
            reference_git_override: None,
            requested_features: vec![],
            msrv: None,
            license_allowlist: vec![],
            coordinate_upgrades: false,
            expected_plan_sha256: None,
        };
        let plan = plan_install(&catalog, &workspace, &TestDigest, &req).unwrap();
        assert!(plan.conflicts.is_empty(), "{:?}", plan.conflicts);

        // Lock MUST be read exactly once via `read_lock_with_raw`, NEVER re-read via `read_file`.
        assert_eq!(workspace.lock_reads.get(), 1);
        assert_eq!(workspace.direct_lock_file_reads.get(), 0);

        let lock_op = plan
            .operations
            .iter()
            .find(|op| op.path == LOCK_REL_PATH)
            .expect("lock operation emitted");
        assert_eq!(
            lock_op.pre_sha256.as_deref(),
            Some(expected_pre_sha.as_str())
        );
        assert_eq!(
            lock_op.base_sha256.as_deref(),
            Some(expected_pre_sha.as_str())
        );

        // Unmanaged member Cargo.toml + in-repo selected catalog manifest MUST be in read_preconditions.
        assert!(plan.read_preconditions.iter().any(|p| {
            p.path == "sdk/app/Cargo.toml" && matches!(p.kind, ReadPreconditionKind::ExactSha256(_))
        }));
        assert!(plan.read_preconditions.iter().any(|p| {
            p.path == ".hachi/product/catalog/blocks/test-clock.toml"
                && p.kind == ReadPreconditionKind::ExactSha256(catalog_manifest_sha.clone())
        }));
        // Written `sdk/Cargo.toml` MUST NOT be duplicated in `read_preconditions`.
        assert!(
            !plan
                .read_preconditions
                .iter()
                .any(|p| p.path == "sdk/Cargo.toml")
        );
    }
}
