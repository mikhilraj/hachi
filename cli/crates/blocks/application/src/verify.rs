//! Verify locked files, catalog provenance, AND exact live Cargo/crate/owner dependency wiring.
//!
//! Never trusts `.hachi/blocks.lock.toml` completeness or self-reported identity: independently
//! derives expected manifest identity, pins, workspace members, local/kernel/external Cargo
//! edges, managed `dependency-owners.toml` ownership, and exact managed file inventory from the
//! authoritative catalog manifest.

use crate::install::verify_block_integrity;
use crate::kernel::{
    CANONICAL_KERNEL_DIR, CANONICAL_KERNEL_PKG, KernelPortDecision, evaluate_kernel_port_for_block,
    normalize_joined_rel_path,
};
use crate::ports::{
    CatalogStore, CrateDepKind, CrateDepObserved, DigestPort, PhysicalPathKey,
    WorkspacePackageFields, WorkspaceStore, WorkspaceWiringSnapshot,
};
use crate::validation::{
    ExpectedReferencePin, LockOwnership, canonical_infra_dep_edges, extract_planned_dirs_and_files,
    format_dep_edge, is_canonical_local_workspace_dep, is_supported_generated_edition,
    resolve_expected_notice_sha256, validate_all_workspace_inheritance,
    validate_all_workspace_package_collisions, validate_cargo_git_url,
    validate_copy_mode_no_stale_external_pin, validate_effective_workspace_msrv,
    validate_enclosing_ancestor_workspace_captures_scoped, validate_generated_crate_file_mappings,
    validate_incompatible_external_owners, validate_kernel_reuse_no_duplicate_local_domain,
    validate_local_workspace_dep, validate_lock_managed_path_overlaps,
    validate_managed_package_name_collisions, validate_missing_workspace_dependencies,
    validate_owner_registry_conflicts, validate_reference_crate_edges,
    validate_reference_workspace_dep, validate_unmatched_workspace_member_globs,
    validate_workspace_default_members, validate_workspace_package_edition,
};
use blocks_domain::model::{
    BlockManifest, BlocksLock, CopyMapping, CopySource, InstallMode, LockedBlock,
    WorkspaceLocalView, check_path_component_hygiene, join_workspace_rel_path,
    normalize_repo_rel_path, normalize_workspace_root,
};
use blocks_domain::semver::Version;
use shared_kernel_domain::error::Result;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileDriftStatus {
    Clean,
    LocallyModified,
    Missing,
}

impl FileDriftStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::LocallyModified => "locally_modified",
            Self::Missing => "missing",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifyFileReport {
    pub path: String,
    pub status: FileDriftStatus,
    pub expected_sha256: String,
    pub actual_sha256: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifyBlockReport {
    pub id: String,
    pub version: String,
    pub target: String,
    pub slot: String,
    pub mode: String,
    pub used_kernel_port: bool,
    pub update_policy: String,
    pub catalog_integrity_ok: bool,
    pub catalog_note: Option<String>,
    pub wiring_ok: bool,
    pub wiring_issues: Vec<String>,
    pub files: Vec<VerifyFileReport>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifyReport {
    pub ok: bool,
    pub installed_blocks: usize,
    pub clean_files: usize,
    pub modified_files: usize,
    pub missing_files: usize,
    pub wiring_drift_count: usize,
    pub blocks: Vec<VerifyBlockReport>,
}

/// Verify locked files, catalog bundle digests, actual `Cargo.toml` workspace/crate/target edges,
/// and `dependency-owners.toml` single-owner registration (zero false greens).
pub fn verify_workspace(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    digest: &impl DigestPort,
) -> Result<VerifyReport> {
    verify_workspace_with_options(catalog, workspace, digest, true)
}

/// Like [`verify_workspace`], allowing callers without custom cache-dir arguments (e.g. guided
/// workflow verification) to check manifest/template digests, cached distribution bundles when
/// present, locked file hashes, and live Cargo/owner wiring without failing solely on an absent
/// out-of-band distribution cache directory.
pub fn verify_workspace_with_options(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    digest: &impl DigestPort,
    require_cached_distribution: bool,
) -> Result<VerifyReport> {
    let lock = workspace.read_lock()?;

    let mut clean_files = 0usize;
    let mut modified_files = 0usize;
    let mut missing_files = 0usize;
    let mut wiring_drift_count = 0usize;
    let mut blocks = Vec::new();
    let mut block_keys: Vec<String> = Vec::new();
    let mut lock_ownership_map: BTreeMap<String, LockOwnership> = BTreeMap::new();
    let mut wiring_cache: BTreeMap<PhysicalPathKey, (String, WorkspaceWiringSnapshot)> =
        BTreeMap::new();
    let mut shared_ws_emitted_roots: BTreeSet<PhysicalPathKey> = BTreeSet::new();
    let mut shared_ws_ancestor_root_issue_counts: BTreeMap<PhysicalPathKey, usize> =
        BTreeMap::new();
    let mut local_owners_cache: BTreeMap<(PhysicalPathKey, String), WorkspaceLocalView> =
        BTreeMap::new();
    let mut manifest_cache: BTreeMap<String, std::result::Result<BlockManifest, String>> =
        BTreeMap::new();
    let mut ok = true;

    for (lock_key, locked) in &lock.blocks {
        let mut wiring_issues = Vec::new();
        let mut owned_crates = locked.normalized_crate_paths();
        let mut owned_files = locked.normalized_file_paths();

        // Fail closed on ambiguous whitespace / control characters / traversal in ANY locked path!
        // Validate `workspace_root` BEFORE resolving `PhysicalPathKey` or touching `wiring_cache`
        // so an invalid empty root `""` NEVER poisons the cache slot for valid root `"."`.
        let mut ws_root_valid = true;
        if locked.workspace_root.is_empty() {
            ws_root_valid = false;
            wiring_issues.push(format!(
                "blocks.lock.toml entry '{lock_key}' has empty workspace_root"
            ));
        } else if let Err(reason) = check_path_component_hygiene(&locked.workspace_root) {
            ws_root_valid = false;
            wiring_issues.push(format!(
                "blocks.lock.toml entry '{lock_key}' workspace_root '{}' is invalid: {reason}",
                locked.workspace_root
            ));
        } else if locked.workspace_root.contains('\\')
            || locked.workspace_root.starts_with('/')
            || locked.workspace_root.split('/').any(|s| s == "..")
        {
            ws_root_valid = false;
            wiring_issues.push(format!(
                "blocks.lock.toml entry '{lock_key}' workspace_root '{}' contains disallowed backslash, absolute root, or '..' traversal",
                locked.workspace_root
            ));
        }
        if !locked.owner_crate_path.is_empty()
            && let Err(reason) = check_path_component_hygiene(&locked.owner_crate_path)
        {
            wiring_issues.push(format!(
                "blocks.lock.toml entry '{lock_key}' owner_crate_path '{}' is invalid: {reason}",
                locked.owner_crate_path
            ));
        }
        for member in &locked.installed_members {
            if let Err(reason) = check_path_component_hygiene(member) {
                wiring_issues.push(format!(
                    "blocks.lock.toml entry '{lock_key}' installed_members entry '{member}' is invalid: {reason}"
                ));
            }
        }
        for f in &locked.files {
            if let Err(reason) = check_path_component_hygiene(&f.path) {
                wiring_issues.push(format!(
                    "blocks.lock.toml entry '{lock_key}' file path '{}' is invalid: {reason}",
                    f.path
                ));
            }
        }

        // 1. Load authoritative catalog manifest & verify bundle integrity + lock identity parity.
        let require_dist = require_cached_distribution
            && (locked.mode == InstallMode::Copy || !locked.used_kernel_port);
        if !manifest_cache.contains_key(&locked.id) {
            let res = catalog.load_manifest(&locked.id).map_err(|e| e.to_string());
            manifest_cache.insert(locked.id.clone(), res);
        }
        let loaded_manifest = manifest_cache
            .get(&locked.id)
            .expect("manifest cached above")
            .clone();

        let (catalog_integrity_ok, catalog_note, manifest_opt) = match loaded_manifest {
            Ok(manifest) => {
                match verify_block_integrity(catalog, digest, &manifest, require_dist) {
                    Ok(()) => {
                        let identity_mismatches =
                            verify_lock_identity_against_manifest(locked, &manifest)?;
                        if identity_mismatches.is_empty() {
                            (true, None, Some(manifest))
                        } else {
                            (false, Some(identity_mismatches.join("; ")), Some(manifest))
                        }
                    }
                    Err(err) => (false, Some(err.to_string()), Some(manifest)),
                }
            }
            Err(err) => {
                if locked.manifest_sha256.is_empty() {
                    wiring_issues.push(format!(
                        "unbound_manifest_digest: blocks.lock.toml entry '{lock_key}' is missing manifest_sha256"
                    ));
                }
                (false, Some(err), None)
            }
        };

        // Reuse ONE scanned workspace snapshot per valid physical workspace root.
        // Never resolve or cache an invalid `workspace_root` (e.g. `""`) into `wiring_cache`.
        let valid_ws_info: Option<(String, PhysicalPathKey)> = if ws_root_valid {
            let ws_root = normalize_workspace_root(&locked.workspace_root);
            let ws_phys = workspace.resolve_physical_path_key(&ws_root)?;
            if !wiring_cache.contains_key(&ws_phys) {
                let scanned = workspace.inspect_workspace_wiring(&ws_root)?;
                wiring_cache.insert(ws_phys.clone(), (ws_root.clone(), scanned));
            }
            Some((ws_root, ws_phys))
        } else {
            None
        };
        let empty_wiring = WorkspaceWiringSnapshot::default();
        let (scanned_ws_root, wiring) = match &valid_ws_info {
            Some((_, ws_phys)) => {
                let (sr, w) = wiring_cache
                    .get(ws_phys)
                    .expect("workspace snapshot inserted above");
                (sr.as_str(), w)
            }
            None => ("", &empty_wiring),
        };

        // 2. Independently derive expected managed file inventory & verify every locked file.
        let mut file_reports = Vec::new();
        let mut locked_by_path: BTreeMap<String, String> = BTreeMap::new();
        for f in &locked.files {
            if !is_valid_sha256_hex(&f.base_sha256) {
                wiring_issues.push(format!(
                    "blocks.lock.toml file '{}' for '{}' has invalid base_sha256 '{}'",
                    f.path, locked.id, f.base_sha256
                ));
            }
            if locked_by_path
                .insert(f.path.clone(), f.base_sha256.clone())
                .is_some()
            {
                wiring_issues.push(format!(
                    "blocks.lock.toml contains duplicate managed file entry '{}' for '{}'",
                    f.path, locked.id
                ));
            }
        }

        if let (Some(manifest), Some((ws_root, _))) = (&manifest_opt, &valid_ws_info) {
            for member in derive_expected_members(locked, manifest) {
                owned_crates.insert(join_workspace_rel_path(ws_root, &member));
            }
            let expected_files = derive_expected_managed_files(
                catalog,
                workspace,
                digest,
                locked,
                manifest,
                &wiring.workspace_package,
            );
            for path in expected_files.keys() {
                owned_files.insert(normalize_repo_rel_path(path));
            }
            for path in locked_by_path.keys() {
                if !expected_files.contains_key(path) {
                    wiring_issues.push(format!(
                        "blocks.lock.toml lists unexpected managed file '{}' not derived from manifest '{}'",
                        path, manifest.id
                    ));
                }
            }
            for (expected_path, expected_source_sha) in &expected_files {
                match locked_by_path.get(expected_path) {
                    None => {
                        wiring_issues.push(format!(
                            "blocks.lock.toml is missing required managed file entry '{}' for '{}'",
                            expected_path, manifest.id
                        ));
                        // Still inspect disk so missing files are also surfaced in file reports.
                        let disk_content = if check_path_component_hygiene(expected_path).is_ok()
                            && !expected_path.contains('\\')
                            && !expected_path.starts_with('/')
                            && !expected_path.split('/').any(|s| s == "..")
                        {
                            workspace.read_file(expected_path)?
                        } else {
                            None
                        };
                        match disk_content {
                            None => {
                                missing_files += 1;
                                ok = false;
                                file_reports.push(VerifyFileReport {
                                    path: expected_path.clone(),
                                    status: FileDriftStatus::Missing,
                                    expected_sha256: expected_source_sha
                                        .clone()
                                        .unwrap_or_default(),
                                    actual_sha256: None,
                                });
                            }
                            Some(content) => {
                                let actual = digest.sha256_hex(content.as_bytes());
                                file_reports.push(VerifyFileReport {
                                    path: expected_path.clone(),
                                    status: FileDriftStatus::LocallyModified,
                                    expected_sha256: expected_source_sha
                                        .clone()
                                        .unwrap_or_default(),
                                    actual_sha256: Some(actual),
                                });
                            }
                        }
                    }
                    Some(locked_sha) => {
                        if let Some(authoritative_sha) = expected_source_sha
                            && locked_sha != authoritative_sha
                        {
                            wiring_issues.push(format!(
                                "blocks.lock.toml base_sha256 for '{}' ({locked_sha}) does not match authoritative catalog source ({authoritative_sha})",
                                expected_path
                            ));
                        }
                        check_locked_file_on_disk(
                            workspace,
                            digest,
                            expected_path,
                            locked_sha,
                            &mut clean_files,
                            &mut modified_files,
                            &mut missing_files,
                            &mut ok,
                            &mut file_reports,
                        )?;
                    }
                }
            }
        } else {
            // Manifest unavailable or invalid workspace_root: still verify every recorded lock file on disk.
            for (path, locked_sha) in &locked_by_path {
                check_locked_file_on_disk(
                    workspace,
                    digest,
                    path,
                    locked_sha,
                    &mut clean_files,
                    &mut modified_files,
                    &mut missing_files,
                    &mut ok,
                    &mut file_reports,
                )?;
            }
        }

        // 2b. Verify every transitively required `requires_blocks` dependency exists in
        //     `.hachi/blocks.lock.toml` with the SAME `target` AND the SAME physical
        //     `workspace_root`.
        if let Some(manifest) = &manifest_opt
            && !manifest.requires_blocks.is_empty()
        {
            let mut visited_reqs: BTreeSet<String> = BTreeSet::new();
            visited_reqs.insert(manifest.id.clone());
            let mut req_queue: std::collections::VecDeque<String> =
                manifest.requires_blocks.iter().cloned().collect();
            while let Some(req_id) = req_queue.pop_front() {
                if !visited_reqs.insert(req_id.clone()) {
                    continue;
                }
                let req_key = BlocksLock::key(&locked.target, &req_id);
                match lock.blocks.get(&req_key) {
                    None => {
                        wiring_issues.push(format!(
                            "blocks.lock.toml is missing required dependency block '{req_id}' (key '{req_key}') transitively required by '{}' for target '{}'",
                            locked.id, locked.target
                        ));
                    }
                    Some(req_locked) => {
                        if req_locked.target != locked.target {
                            wiring_issues.push(format!(
                                "required dependency block '{req_id}' ('{req_key}') has target '{}' != expected '{}'",
                                req_locked.target, locked.target
                            ));
                        }
                        if let Some((_, ws_phys)) = &valid_ws_info {
                            let req_ws_valid = !req_locked.workspace_root.is_empty()
                                && check_path_component_hygiene(&req_locked.workspace_root).is_ok()
                                && !req_locked.workspace_root.contains('\\')
                                && !req_locked.workspace_root.starts_with('/')
                                && !req_locked.workspace_root.split('/').any(|seg| seg == "..");
                            if !req_ws_valid {
                                wiring_issues.push(format!(
                                    "required dependency block '{req_id}' ('{req_key}') has invalid workspace_root '{}'",
                                    req_locked.workspace_root
                                ));
                            } else {
                                let req_ws_norm =
                                    normalize_workspace_root(&req_locked.workspace_root);
                                let req_ws_phys =
                                    workspace.resolve_physical_path_key(&req_ws_norm)?;
                                if !req_ws_phys.same_target(ws_phys) {
                                    wiring_issues.push(format!(
                                        "required dependency block '{req_id}' ('{req_key}') is bound to workspace_root '{}' which does not match '{}' physical workspace_root '{}'",
                                        req_locked.workspace_root,
                                        locked.id,
                                        locked.workspace_root
                                    ));
                                }
                            }
                        }
                    }
                }
                if !manifest_cache.contains_key(&req_id) {
                    let res = catalog.load_manifest(&req_id).map_err(|e| e.to_string());
                    manifest_cache.insert(req_id.clone(), res);
                }
                match manifest_cache.get(&req_id) {
                    Some(Ok(req_manifest)) => {
                        for transitive in &req_manifest.requires_blocks {
                            if !visited_reqs.contains(transitive) {
                                req_queue.push_back(transitive.clone());
                            }
                        }
                    }
                    Some(Err(err)) => {
                        wiring_issues.push(format!(
                            "unable to load catalog manifest for required dependency block '{req_id}' of '{}': {err}",
                            locked.id
                        ));
                    }
                    None => {}
                }
            }
        }

        // 3. Strict independently-derived live Cargo.toml (workspace, local/kernel/external deps,
        //    build-dependencies, cycle graph, package inheritance, crate edges) &
        //    dependency-owners.toml verification (strictly for valid workspace roots)!
        if let Some((_, ws_phys)) = &valid_ws_info {
            verify_live_workspace_wiring(
                locked,
                manifest_opt.as_ref(),
                workspace,
                scanned_ws_root,
                ws_phys,
                wiring,
                &owned_files,
                &mut shared_ws_emitted_roots,
                &mut shared_ws_ancestor_root_issue_counts,
                &mut local_owners_cache,
                &mut wiring_issues,
            )?;
        }

        let wiring_ok = wiring_issues.is_empty();
        if !wiring_ok {
            wiring_drift_count += wiring_issues.len();
            ok = false;
        }
        if !catalog_integrity_ok {
            ok = false;
        }

        if valid_ws_info.is_some() {
            let lock_ownership =
                LockOwnership::from_raw_with_workspace(&owned_crates, &owned_files, workspace)?;
            lock_ownership_map.insert(lock_key.clone(), lock_ownership);
        }
        block_keys.push(lock_key.clone());
        blocks.push(VerifyBlockReport {
            id: locked.id.clone(),
            version: locked.version.clone(),
            target: locked.target.clone(),
            slot: locked.slot.clone(),
            mode: locked.mode.as_str().to_string(),
            used_kernel_port: locked.used_kernel_port,
            update_policy: locked.update_policy.as_str().to_string(),
            catalog_integrity_ok,
            catalog_note,
            wiring_ok,
            wiring_issues,
            files: file_reports,
        });
    }

    // Fail closed if ANY two distinct lock keys claim overlapping logical OR physical managed
    // crates or managed files (including case-insensitive/symlink aliases), keeping every
    // colliding row marked failed independently of the hard 24 KiB diagnostic byte cap.
    let mut overlap_result = validate_lock_managed_path_overlaps(&lock_ownership_map);
    for (idx, lock_key) in block_keys.iter().enumerate() {
        if overlap_result.failed_keys.contains(lock_key) {
            if let Some(overlap_issues) = overlap_result.issues_by_key.remove(lock_key)
                && !overlap_issues.is_empty()
            {
                wiring_drift_count += overlap_issues.len();
                blocks[idx].wiring_issues.extend(overlap_issues);
            } else {
                wiring_drift_count += 1;
            }
            blocks[idx].wiring_ok = false;
            ok = false;
        }
    }

    Ok(VerifyReport {
        ok,
        installed_blocks: blocks.len(),
        clean_files,
        modified_files,
        missing_files,
        wiring_drift_count,
        blocks,
    })
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[allow(clippy::too_many_arguments)]
fn check_locked_file_on_disk(
    workspace: &impl WorkspaceStore,
    digest: &impl DigestPort,
    path: &str,
    locked_sha: &str,
    clean_files: &mut usize,
    modified_files: &mut usize,
    missing_files: &mut usize,
    ok: &mut bool,
    file_reports: &mut Vec<VerifyFileReport>,
) -> Result<()> {
    let disk_content = if check_path_component_hygiene(path).is_ok()
        && !path.contains('\\')
        && !path.starts_with('/')
        && !path.split('/').any(|s| s == "..")
    {
        workspace.read_file(path)?
    } else {
        None
    };
    match disk_content {
        None => {
            *missing_files += 1;
            *ok = false;
            file_reports.push(VerifyFileReport {
                path: path.to_string(),
                status: FileDriftStatus::Missing,
                expected_sha256: locked_sha.to_string(),
                actual_sha256: None,
            });
        }
        Some(content) => {
            let actual = digest.sha256_hex(content.as_bytes());
            if actual == locked_sha {
                *clean_files += 1;
                file_reports.push(VerifyFileReport {
                    path: path.to_string(),
                    status: FileDriftStatus::Clean,
                    expected_sha256: locked_sha.to_string(),
                    actual_sha256: Some(actual),
                });
            } else {
                *modified_files += 1;
                file_reports.push(VerifyFileReport {
                    path: path.to_string(),
                    status: FileDriftStatus::LocallyModified,
                    expected_sha256: locked_sha.to_string(),
                    actual_sha256: Some(actual),
                });
            }
        }
    }
    Ok(())
}

/// Independently validates every identity, provenance, pin, member, and owner field of
/// `locked` against the authoritative catalog `manifest` (never trusting lock self-reports).
fn verify_lock_identity_against_manifest(
    locked: &LockedBlock,
    manifest: &BlockManifest,
) -> Result<Vec<String>> {
    let mut errs = Vec::new();
    if locked.id != manifest.id {
        errs.push(format!(
            "lock id '{}' != catalog id '{}'",
            locked.id, manifest.id
        ));
    }
    if let Err(err) = Version::parse_semver(&locked.version) {
        errs.push(format!(
            "lock version '{}' for '{}' is not a valid SemVer 2.0.0 version: {err}",
            locked.version, manifest.id
        ));
    }
    if let Err(err) = Version::parse_semver(&manifest.version) {
        errs.push(format!(
            "catalog version '{}' for '{}' is not a valid SemVer 2.0.0 version: {err}",
            manifest.version, manifest.id
        ));
    }
    if locked.version != manifest.version {
        errs.push(format!(
            "lock version '{}' != catalog version '{}' for '{}'",
            locked.version, manifest.version, manifest.id
        ));
    }
    if locked.manifest_sha256.is_empty() {
        errs.push(format!(
            "unbound_manifest_digest: lock entry for '{}' is missing manifest_sha256; reinstall or rebind explicitly against the active catalog",
            manifest.id
        ));
    } else if !is_valid_sha256_hex(&locked.manifest_sha256) {
        errs.push(format!(
            "lock manifest_sha256 '{}' for '{}' is not a valid SHA-256 hex digest",
            locked.manifest_sha256, manifest.id
        ));
    } else if locked.manifest_sha256 != manifest.manifest_sha256 {
        errs.push(format!(
            "lock manifest_sha256 '{}' != catalog manifest_sha256 '{}' for '{}' (catalog manifest changed or mismatched overlay)",
            locked.manifest_sha256, manifest.manifest_sha256, manifest.id
        ));
    }
    if locked.capability != manifest.capability {
        errs.push(format!(
            "lock capability '{}' != catalog capability '{}' for '{}'",
            locked.capability, manifest.capability, manifest.id
        ));
    }
    if locked.license != manifest.license {
        errs.push(format!(
            "lock license '{}' != catalog license '{}' for '{}'",
            locked.license, manifest.license, manifest.id
        ));
    }
    if locked.msrv != manifest.msrv {
        errs.push(format!(
            "lock msrv '{}' != catalog msrv '{}' for '{}'",
            locked.msrv, manifest.msrv, manifest.id
        ));
    }
    if locked.repo != manifest.provenance.repo {
        errs.push(format!(
            "lock repo '{}' != catalog repo '{}' for '{}'",
            locked.repo, manifest.provenance.repo, manifest.id
        ));
    }
    if locked.tag != manifest.provenance.tag {
        errs.push(format!(
            "lock tag '{}' != catalog tag '{}' for '{}'",
            locked.tag, manifest.provenance.tag, manifest.id
        ));
    }
    if locked.rev != manifest.provenance.rev {
        errs.push(format!(
            "lock rev '{}' != catalog rev '{}' for '{}'",
            locked.rev, manifest.provenance.rev, manifest.id
        ));
    }
    if locked.distribution_tree_sha256 != manifest.provenance.distribution_tree_sha256 {
        errs.push(format!(
            "lock distribution_tree_sha256 '{}' != catalog '{}'",
            locked.distribution_tree_sha256, manifest.provenance.distribution_tree_sha256
        ));
    }
    if locked.templates_tree_sha256 != manifest.provenance.templates_tree_sha256 {
        errs.push(format!(
            "lock templates_tree_sha256 '{}' != catalog '{}'",
            locked.templates_tree_sha256, manifest.provenance.templates_tree_sha256
        ));
    }
    if locked.update_policy != manifest.provenance.update_policy {
        errs.push(format!(
            "lock update_policy '{}' != catalog '{}'",
            locked.update_policy.as_str(),
            manifest.provenance.update_policy.as_str()
        ));
    }

    // Independently derive expected normalized NOTICE digest from manifest distribution files.
    match resolve_expected_notice_sha256(manifest) {
        Ok(expected_notice_sha) => {
            if locked.notice_sha256 != expected_notice_sha {
                errs.push(format!(
                    "lock notice_sha256 '{:?}' != catalog NOTICE digest '{:?}' for '{}'",
                    locked.notice_sha256, expected_notice_sha, manifest.id
                ));
            }
        }
        Err(reason) => errs.push(reason),
    }

    if !manifest.targets.iter().any(|t| t == &locked.target) {
        errs.push(format!(
            "lock target '{}' is not supported by catalog block '{}'",
            locked.target, manifest.id
        ));
    }
    let expected_slot = manifest.slot_for_target(&locked.target);
    if locked.slot != expected_slot {
        errs.push(format!(
            "lock slot '{}' != expected slot '{}' for target '{}'",
            locked.slot, expected_slot, locked.target
        ));
    }
    if !manifest.supported_modes.contains(&locked.mode) {
        errs.push(format!(
            "lock mode '{}' is not supported by catalog block '{}'",
            locked.mode.as_str(),
            manifest.id
        ));
    }
    if locked.used_kernel_port && !manifest.reuse_kernel_port {
        errs.push(format!(
            "lock claims used_kernel_port=true but catalog block '{}' has reuse_kernel_port=false",
            manifest.id
        ));
    }

    let expected_owner_key = format!("{expected_slot}-{}", manifest.layer);
    let expected_owner_path = format!("crates/shared/{expected_slot}/{}", manifest.layer);
    let expected_owner_pkg = BlockManifest::rust_package_name(&expected_slot, &manifest.layer);
    if locked.owner_key != expected_owner_key {
        errs.push(format!(
            "lock owner_key '{}' != expected '{expected_owner_key}'",
            locked.owner_key
        ));
    }
    if locked.owner_crate_path != expected_owner_path {
        errs.push(format!(
            "lock owner_crate_path '{}' != expected '{expected_owner_path}'",
            locked.owner_crate_path
        ));
    }
    if locked.owner_package != expected_owner_pkg {
        errs.push(format!(
            "lock owner_package '{}' != expected '{expected_owner_pkg}'",
            locked.owner_package
        ));
    }

    let expected_members = derive_expected_members(locked, manifest);
    let locked_members_set: BTreeSet<String> = locked.installed_members.iter().cloned().collect();
    if locked.installed_members.len() != locked_members_set.len()
        || locked_members_set != expected_members
    {
        errs.push(format!(
            "lock installed_members ({:?}) != expected ({:?})",
            locked.installed_members, expected_members
        ));
    }

    match locked.mode {
        InstallMode::Reference => match &manifest.reference {
            None => errs.push(format!(
                "lock uses reference mode but catalog block '{}' has no [reference] spec",
                manifest.id
            )),
            Some(spec) => {
                if locked.reference_package.as_deref() != Some(spec.package_name.as_str()) {
                    errs.push(format!(
                        "lock reference_package '{:?}' != catalog '{}'",
                        locked.reference_package, spec.package_name
                    ));
                }
                if let Err(err) = Version::parse_semver(&spec.package_version) {
                    errs.push(format!(
                        "catalog [reference].package_version '{}' for '{}' is not valid SemVer 2.0.0: {err}",
                        spec.package_version, manifest.id
                    ));
                }
                if let Some(lv) = locked.reference_version.as_deref()
                    && let Err(err) = Version::parse_semver(lv)
                {
                    errs.push(format!(
                        "lock reference_version '{lv}' for '{}' is not valid SemVer 2.0.0: {err}",
                        manifest.id
                    ));
                }
                if locked.reference_version.as_deref() != Some(spec.package_version.as_str()) {
                    errs.push(format!(
                        "lock reference_version '{:?}' != catalog '{}'",
                        locked.reference_version, spec.package_version
                    ));
                }
                if locked.reference_default_features != Some(spec.default_features) {
                    errs.push(format!(
                        "lock reference_default_features '{:?}' != catalog '{}'",
                        locked.reference_default_features, spec.default_features
                    ));
                }
                if !matches!(
                    locked.reference_source_kind.as_deref(),
                    Some("git-rev") | Some("version")
                ) {
                    errs.push(format!(
                        "lock reference_source_kind '{:?}' must be 'git-rev' or 'version'",
                        locked.reference_source_kind
                    ));
                }
                match locked.reference_source_kind.as_deref() {
                    Some("version") => {
                        if let Some(stale_git) = locked.reference_git_url.as_deref() {
                            errs.push(format!(
                                "lock reference_git_url '{stale_git}' is unexpected for version-pinned block '{}'",
                                manifest.id
                            ));
                        }
                    }
                    _ => {
                        let effective_git = locked
                            .reference_git_url
                            .as_deref()
                            .unwrap_or(manifest.provenance.repo.as_str());
                        if let Err(reason) = validate_cargo_git_url(effective_git) {
                            errs.push(format!(
                                "lock reference_git_url '{effective_git}' for '{}' is not a valid Cargo Git URL: {reason}",
                                manifest.id
                            ));
                        }
                    }
                }
                let mut seen_feats = BTreeSet::new();
                let mut expected_gated = BTreeMap::new();
                for feat in &locked.reference_features {
                    if !seen_feats.insert(feat.as_str()) {
                        errs.push(format!(
                            "lock reference_features contains duplicate feature '{feat}'"
                        ));
                    }
                    if !spec.optional_features.contains(feat) {
                        errs.push(format!(
                            "lock reference_features lists undeclared feature '{feat}' for '{}'",
                            manifest.id
                        ));
                    }
                    if let Some(cfg) = spec.target_gated_features.get(feat) {
                        expected_gated.insert(feat.clone(), cfg.clone());
                    }
                }
                if locked.target_gated_features != expected_gated {
                    errs.push(format!(
                        "lock target_gated_features ({:?}) != expected ({:?})",
                        locked.target_gated_features, expected_gated
                    ));
                }
            }
        },
        InstallMode::Copy => {
            if locked.reference_package.is_some()
                || locked.reference_version.is_some()
                || locked.reference_source_kind.is_some()
                || locked.reference_git_url.is_some()
                || locked.reference_default_features.is_some()
                || !locked.reference_features.is_empty()
                || !locked.target_gated_features.is_empty()
            {
                errs.push(format!(
                    "lock for copy-mode block '{}' carries stale reference-mode pin fields",
                    manifest.id
                ));
            }
        }
        InstallMode::Create => {
            errs.push(format!(
                "lock for '{}' cannot use 'create' mode",
                manifest.id
            ));
        }
    }

    Ok(errs)
}

fn derive_expected_members(locked: &LockedBlock, manifest: &BlockManifest) -> BTreeSet<String> {
    let slot = manifest.slot_for_target(&locked.target);
    let mut members = BTreeSet::new();
    if !locked.used_kernel_port && !manifest.port_copy_files.is_empty() {
        members.insert(format!("crates/shared/{slot}/domain"));
    }
    members.insert(format!("crates/shared/{slot}/{}", manifest.layer));
    members
}

/// Independently derives the exact set of managed file paths and their authoritative source
/// SHA-256 digests (including deterministically rendered `Cargo.toml` manifests using the
/// workspace's `[workspace.package]` inheritance, plus template/distribution-sourced files).
fn derive_expected_managed_files(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    digest: &impl DigestPort,
    locked: &LockedBlock,
    manifest: &BlockManifest,
    ws_package: &WorkspacePackageFields,
) -> BTreeMap<String, Option<String>> {
    let slot = manifest.slot_for_target(&locked.target);
    let ws_root = normalize_workspace_root(&locked.workspace_root);
    let domain_pkg_name = if locked.used_kernel_port {
        "shared-kernel-domain".to_string()
    } else {
        BlockManifest::rust_package_name(&slot, "domain")
    };
    let domain_crate_ident = domain_pkg_name.replace('-', "_");

    let mut expected: BTreeMap<String, Option<String>> = BTreeMap::new();

    // 1. Domain crate files (only when not reusing shared-kernel-domain).
    if !locked.used_kernel_port && !manifest.port_copy_files.is_empty() {
        let domain_dir = manifest.rust_crate_rel_dir(&ws_root, &slot, "domain");
        let domain_lib = BlockManifest::rust_lib_name(&slot, "domain");
        let expected_dom_cargo = workspace
            .render_canonical_crate_cargo_toml(
                &domain_pkg_name,
                &domain_lib,
                ws_package,
                &manifest.msrv,
                &[],
            )
            .ok()
            .map(|rendered| digest.sha256_hex(rendered.as_bytes()));
        expected.insert(format!("{domain_dir}/Cargo.toml"), expected_dom_cargo);
        for mapping in &manifest.port_copy_files {
            let norm_dest = normalize_repo_rel_path(&mapping.dest);
            if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
                continue;
            }
            let expected_sha = manifest
                .distribution_files
                .iter()
                .find(|f| f.path == mapping.source)
                .map(|f| f.sha256.clone());
            expected.insert(format!("{domain_dir}/{norm_dest}"), expected_sha);
        }
    }

    // 2. Infrastructure/presentation owning crate files.
    let infra_dir = manifest.rust_crate_rel_dir(&ws_root, &slot, &manifest.layer);
    let infra_pkg = BlockManifest::rust_package_name(&slot, &manifest.layer);
    let infra_lib = BlockManifest::rust_lib_name(&slot, &manifest.layer);
    let feature_set: BTreeSet<String> = locked.reference_features.iter().cloned().collect();
    let expected_infra_edges = canonical_infra_dep_edges(
        &domain_pkg_name,
        locked.mode,
        manifest.reference.as_ref(),
        &feature_set,
    );
    let expected_infra_cargo = workspace
        .render_canonical_crate_cargo_toml(
            &infra_pkg,
            &infra_lib,
            ws_package,
            &manifest.msrv,
            &expected_infra_edges,
        )
        .ok()
        .map(|rendered| digest.sha256_hex(rendered.as_bytes()));
    expected.insert(format!("{infra_dir}/Cargo.toml"), expected_infra_cargo);

    let mappings: &[CopyMapping] = match locked.mode {
        InstallMode::Reference => manifest
            .reference
            .as_ref()
            .map(|spec| {
                if locked.used_kernel_port && !spec.kernel_facade_files.is_empty() {
                    spec.kernel_facade_files.as_slice()
                } else {
                    spec.facade_files.as_slice()
                }
            })
            .unwrap_or(&[]),
        InstallMode::Copy => {
            if locked.used_kernel_port && !manifest.kernel_copy_files.is_empty() {
                manifest.kernel_copy_files.as_slice()
            } else {
                manifest.copy_files.as_slice()
            }
        }
        InstallMode::Create => &[],
    };

    for mapping in mappings {
        let norm_dest = normalize_repo_rel_path(&mapping.dest);
        if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
            continue;
        }
        let expected_sha =
            expected_rendered_mapping_sha(catalog, digest, manifest, mapping, &domain_crate_ident);
        expected.insert(format!("{infra_dir}/{norm_dest}"), expected_sha);
    }

    expected
}

fn expected_rendered_mapping_sha(
    catalog: &impl CatalogStore,
    digest: &impl DigestPort,
    manifest: &BlockManifest,
    mapping: &CopyMapping,
    domain_crate_ident: &str,
) -> Option<String> {
    match mapping.from {
        CopySource::Template => {
            if let Ok(bytes) = catalog.read_template_file(manifest, &mapping.source)
                && let Ok(raw) = String::from_utf8(bytes)
            {
                let rendered = raw.replace("{{domain_crate}}", domain_crate_ident);
                return Some(digest.sha256_hex(rendered.as_bytes()));
            }
            manifest
                .template_files
                .iter()
                .find(|f| f.path == mapping.source)
                .map(|f| f.sha256.clone())
        }
        CopySource::Distribution => {
            if let Ok(bytes) = catalog.read_distribution_file(manifest, &mapping.source)
                && let Ok(raw) = String::from_utf8(bytes)
            {
                let rendered = raw.replace("{{domain_crate}}", domain_crate_ident);
                return Some(digest.sha256_hex(rendered.as_bytes()));
            }
            manifest
                .distribution_files
                .iter()
                .find(|f| f.path == mapping.source)
                .map(|f| f.sha256.clone())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn verify_live_workspace_wiring(
    locked: &LockedBlock,
    manifest_opt: Option<&BlockManifest>,
    workspace: &impl WorkspaceStore,
    scanned_ws_root: &str,
    ws_phys: &PhysicalPathKey,
    wiring: &WorkspaceWiringSnapshot,
    owned_files: &BTreeSet<String>,
    shared_ws_emitted_roots: &mut BTreeSet<PhysicalPathKey>,
    shared_ws_ancestor_root_issue_counts: &mut BTreeMap<PhysicalPathKey, usize>,
    local_owners_cache: &mut BTreeMap<(PhysicalPathKey, String), WorkspaceLocalView>,
    wiring_issues: &mut Vec<String>,
) -> Result<()> {
    let ws_root_owned = normalize_workspace_root(&locked.workspace_root);
    let ws_root = ws_root_owned.as_str();
    let ws_cargo = join_workspace_rel_path(ws_root, "Cargo.toml");
    let slot = manifest_opt
        .map(|m| m.slot_for_target(&locked.target))
        .unwrap_or_else(|| locked.slot.clone());
    let layer = manifest_opt
        .map(|m| m.layer.as_str())
        .unwrap_or("infrastructure");

    let first_row_for_ws = shared_ws_emitted_roots.insert(ws_phys.clone());

    if !wiring.malformed_manifests.is_empty() {
        if first_row_for_ws {
            for malformed in &wiring.malformed_manifests {
                wiring_issues.push(format!("malformed Cargo manifest: {malformed}"));
            }
        } else {
            let first = truncate_utf8_label(&wiring.malformed_manifests[0], 160);
            wiring_issues.push(format!(
                "malformed Cargo manifest in shared workspace '{ws_root}' ({} diagnostic(s) reported above; first: {first})",
                wiring.malformed_manifests.len()
            ));
        }
    }
    let missing_ws_deps = validate_missing_workspace_dependencies(ws_root, wiring);
    if !missing_ws_deps.is_empty() {
        if first_row_for_ws {
            for (_, message) in missing_ws_deps {
                wiring_issues.push(message);
            }
        } else {
            wiring_issues.push(format!(
                "missing inherited [workspace.dependencies] in shared workspace '{ws_root}' ({} diagnostic(s) reported above)",
                missing_ws_deps.len()
            ));
        }
    }
    wiring_issues.extend(validate_workspace_package_edition(
        ws_root, &locked.id, wiring,
    ));
    let unmatched_globs = validate_unmatched_workspace_member_globs(ws_root, wiring, &[]);
    if !unmatched_globs.is_empty() {
        if first_row_for_ws {
            for (_, message) in unmatched_globs {
                wiring_issues.push(message);
            }
        } else {
            wiring_issues.push(format!(
                "unmatched [workspace].members glob(s) in shared workspace '{ws_root}' ({} diagnostic(s) reported above)",
                unmatched_globs.len()
            ));
        }
    }

    // Shared workspace-wide validators emitted in full ONCE per physical workspace root,
    // with concise single-line references on additional rows sharing that physical root.
    let dm_issues = validate_workspace_default_members(ws_root, wiring, &[], &[]);
    if !dm_issues.is_empty() {
        if first_row_for_ws {
            for (_, message) in dm_issues {
                wiring_issues.push(message);
            }
        } else {
            wiring_issues.push(format!(
                "[workspace].default-members invalid in shared workspace '{ws_root}' ({} diagnostic(s) reported above)",
                dm_issues.len()
            ));
        }
    }

    let pkg_collisions = validate_all_workspace_package_collisions(ws_root, wiring);
    if !pkg_collisions.is_empty() {
        if first_row_for_ws {
            for (_, message) in pkg_collisions {
                wiring_issues.push(message);
            }
        } else {
            wiring_issues.push(format!(
                "duplicate workspace package name(s) in shared workspace '{ws_root}' ({} diagnostic(s) reported above)",
                pkg_collisions.len()
            ));
        }
    }

    let inh_issues = validate_all_workspace_inheritance(ws_root, wiring);
    if !inh_issues.is_empty() {
        if first_row_for_ws {
            for (_, message) in inh_issues {
                wiring_issues.push(message);
            }
        } else {
            wiring_issues.push(format!(
                "invalid workspace inheritance in shared workspace '{ws_root}' ({} diagnostic(s) reported above)",
                inh_issues.len()
            ));
        }
    }

    if let Some(manifest) = manifest_opt {
        for (_, _, message) in validate_generated_crate_file_mappings(
            ws_root,
            manifest,
            &slot,
            locked.mode,
            locked.used_kernel_port,
        ) {
            wiring_issues.push(message);
        }
    }

    let has_generated_domain = manifest_opt
        .map(|m| !locked.used_kernel_port && !m.port_copy_files.is_empty())
        .unwrap_or(!locked.used_kernel_port);
    let domain_member = format!("crates/shared/{slot}/domain");
    let domain_pkg = BlockManifest::rust_package_name(&slot, "domain");
    let owner_path = format!("crates/shared/{slot}/{layer}");
    let owner_pkg = BlockManifest::rust_package_name(&slot, layer);
    let owner_key = format!("{slot}-{layer}");
    let domain_cargo = join_workspace_rel_path(ws_root, &format!("{domain_member}/Cargo.toml"));
    let owner_cargo = join_workspace_rel_path(ws_root, &format!("{owner_path}/Cargo.toml"));

    let expected_members: Vec<(String, String)> = if has_generated_domain {
        vec![
            (domain_member.clone(), domain_pkg.clone()),
            (owner_path.clone(), owner_pkg.clone()),
        ]
    } else {
        vec![(owner_path.clone(), owner_pkg.clone())]
    };

    // Fail closed if any managed directory, managed file parent (e.g. `.../src`), or generated
    // crate under independent child `ws_root` is captured by an enclosing ancestor
    // `[workspace].members` or `[workspace].default-members` (or unparsed ancestor patterns /
    // symlink aliases).
    if !wiring.ancestor_workspaces.is_empty() {
        if first_row_for_ws {
            let ws_level_issues = validate_enclosing_ancestor_workspace_captures_scoped(
                ws_root,
                wiring,
                &BTreeSet::new(),
                &locked.id,
                true,
            );
            if !ws_level_issues.is_empty() {
                shared_ws_ancestor_root_issue_counts.insert(ws_phys.clone(), ws_level_issues.len());
                for (_, message) in ws_level_issues {
                    wiring_issues.push(message);
                }
            }
        } else if let Some(&ws_level_count) = shared_ws_ancestor_root_issue_counts.get(ws_phys)
            && ws_level_count > 0
        {
            wiring_issues.push(format!(
                "enclosing ancestor workspace conflict in shared workspace '{ws_root}' ({ws_level_count} diagnostic(s) reported above)"
            ));
        }

        let mut managed_member_paths: Vec<String> = expected_members
            .iter()
            .map(|(m, _)| m.clone())
            .chain(locked.installed_members.iter().cloned())
            .collect();
        if !locked.owner_crate_path.is_empty() {
            managed_member_paths.push(locked.owner_crate_path.clone());
        }
        let managed_file_paths: Vec<&str> = owned_files.iter().map(String::as_str).collect();
        let (managed_dirs_in_ws, _) =
            extract_planned_dirs_and_files(ws_root, &managed_file_paths, &managed_member_paths);
        for (_, message) in validate_enclosing_ancestor_workspace_captures_scoped(
            ws_root,
            wiring,
            &managed_dirs_in_ws,
            &locked.id,
            false,
        ) {
            wiring_issues.push(message);
        }
    }

    // 1. Verify `[workspace].members`, local `[workspace.dependencies]` keys & exact paths,
    //    and `[package]` name + explicit edition validity for every generated crate!
    for (member, pkg_name) in &expected_members {
        let member_cargo = join_workspace_rel_path(ws_root, &format!("{member}/Cargo.toml"));
        if !wiring.workspace_members.iter().any(|m| m == member) {
            wiring_issues.push(format!(
                "{ws_cargo} [workspace].members is missing '{member}'"
            ));
        }

        // Exact local `[workspace.dependencies].<pkg_name>` check (catches wrong path, alias, git/version spoof, features = []).
        match wiring.workspace_dep_keys.get(pkg_name) {
            None => {
                wiring_issues.push(format!(
                    "{ws_cargo} [workspace.dependencies] is missing generated local crate '{pkg_name}'"
                ));
            }
            Some(obs) => {
                wiring_issues.extend(validate_local_workspace_dep(
                    ws_root, pkg_name, member, &locked.id, obs,
                ));
            }
        }

        // Verify generated crate `[package]` name and non-inherited edition validity
        // (workspace inheritance across all fields & `[lints]` is checked uniformly above).
        match wiring.crate_packages.get(member) {
            None => {
                wiring_issues.push(format!(
                    "{member_cargo} is missing or unreadable [package] metadata"
                ));
            }
            Some(pkg) => {
                if pkg.name.is_none() {
                    wiring_issues.push(format!(
                        "{member_cargo} [package].name 'None' != expected '{pkg_name}'"
                    ));
                }
                if !pkg.edition_workspace
                    && (pkg.invalid_edition
                        || !pkg
                            .edition
                            .as_deref()
                            .is_some_and(is_supported_generated_edition))
                {
                    wiring_issues.push(format!(
                        "{member_cargo} [package].edition '{:?}' is missing or unsupported for generated crate (expected '2018', '2021', or '2024')",
                        pkg.edition
                    ));
                }
            }
        }
    }

    // Reject duplicate managed package names across ALL effective workspace members (and
    // wrong `[package].name` on the managed crates themselves).
    let managed_refs: Vec<(&str, &str)> = expected_members
        .iter()
        .map(|(m, p)| (m.as_str(), p.as_str()))
        .collect();
    for (_, message) in validate_managed_package_name_collisions(
        ws_root,
        &managed_refs,
        locked.used_kernel_port,
        &locked.id,
        wiring,
    ) {
        wiring_issues.push(message);
    }

    // 2. Verify reused `shared-kernel-domain` wiring when `used_kernel_port == true`, OR pure
    //    zero-dep domain crate (no dependencies, build-dependencies, target build-dependencies,
    //    or dev-dependencies) when a local domain port was generated.
    if locked.used_kernel_port {
        for (_, message) in validate_kernel_reuse_no_duplicate_local_domain(
            ws_root,
            &domain_member,
            &domain_pkg,
            &locked.id,
            wiring,
        ) {
            wiring_issues.push(message);
        }
        if !wiring.workspace_dep_keys.contains_key(CANONICAL_KERNEL_PKG) {
            wiring_issues.push(format!(
                "{ws_cargo} [workspace.dependencies] is missing reused '{CANONICAL_KERNEL_PKG}'"
            ));
        }
        if let Some(manifest) = manifest_opt {
            match evaluate_kernel_port_for_block(workspace, ws_root, wiring, manifest)? {
                KernelPortDecision::Compatible => {}
                KernelPortDecision::Absent => {
                    wiring_issues.push(format!(
                        "reused canonical '{CANONICAL_KERNEL_DIR}/Cargo.toml' is missing for '{}'",
                        locked.id
                    ));
                }
                KernelPortDecision::NotApplicable => {
                    wiring_issues.push(format!(
                        "lock claims used_kernel_port=true but catalog block '{}' does not support kernel reuse",
                        locked.id
                    ));
                }
                KernelPortDecision::InvalidConfig { message, .. }
                | KernelPortDecision::IncompatiblePort { message, .. } => {
                    wiring_issues.push(message);
                }
            }
        } else {
            // Manifest unavailable: still enforce canonical path, package name, and zero build-deps.
            if let Some(obs) = wiring.workspace_dep_keys.get(CANONICAL_KERNEL_PKG) {
                let resolved = obs
                    .path
                    .as_deref()
                    .and_then(|p| normalize_joined_rel_path(ws_root, p));
                if resolved.as_deref() != Some(CANONICAL_KERNEL_DIR) {
                    wiring_issues.push(format!(
                        "{ws_cargo} [workspace.dependencies].{CANONICAL_KERNEL_PKG} path '{:?}' does not resolve to '{CANONICAL_KERNEL_DIR}'",
                        obs.path
                    ));
                }
                let raw_path = obs.path.as_deref().unwrap_or_default();
                if !is_canonical_local_workspace_dep(obs, raw_path) {
                    wiring_issues.push(format!(
                        "{ws_cargo} [workspace.dependencies].{CANONICAL_KERNEL_PKG} has unexpected source/alias/feature override ({obs:?})"
                    ));
                }
            }
            match workspace.inspect_canonical_kernel_manifest()? {
                None => wiring_issues.push(format!(
                    "reused '{CANONICAL_KERNEL_DIR}/Cargo.toml' is missing"
                )),
                Some(km) => {
                    if let Some(err) = km.parse_error {
                        wiring_issues.push(format!(
                            "malformed canonical kernel manifest '{CANONICAL_KERNEL_DIR}/Cargo.toml': {err}"
                        ));
                    } else if km.package_name.as_deref() != Some(CANONICAL_KERNEL_PKG) {
                        wiring_issues.push(format!(
                            "'{CANONICAL_KERNEL_DIR}/Cargo.toml' [package].name '{:?}' != expected '{CANONICAL_KERNEL_PKG}'",
                            km.package_name
                        ));
                    }
                    if km.has_build_deps {
                        wiring_issues.push(format!(
                            "'{CANONICAL_KERNEL_DIR}/Cargo.toml' pure kernel domain crate has forbidden build-dependencies: {:?}",
                            km.build_dep_labels
                        ));
                    }
                }
            }
        }
    } else if has_generated_domain {
        let dom_edges = wiring
            .crate_dep_edges
            .get(&domain_member)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if !dom_edges.is_empty() {
            wiring_issues.push(format!(
                "{domain_cargo} pure domain crate has unexpected dependencies: {:?}",
                dom_edges.iter().map(format_dep_edge).collect::<Vec<_>>()
            ));
        }
    }

    // 3. Verify owning crate has zero build-dependencies (including target-specific) and depends
    //    strictly via `workspace = true` on its port crate (`shared-kernel-domain` or
    //    `shared-<slot>-domain`).
    let expected_port_pkg: Option<&str> = if locked.used_kernel_port {
        Some("shared-kernel-domain")
    } else if has_generated_domain {
        Some(domain_pkg.as_str())
    } else {
        None
    };
    let owner_edges = wiring
        .crate_dep_edges
        .get(&owner_path)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let owner_build_edges: Vec<String> = owner_edges
        .iter()
        .filter(|e| e.kind == CrateDepKind::Build)
        .map(format_dep_edge)
        .collect();
    if !owner_build_edges.is_empty() {
        wiring_issues.push(format!(
            "{owner_cargo} has unexpected build-dependencies: {owner_build_edges:?}"
        ));
    }
    if let Some(port_pkg) = expected_port_pkg {
        let port_edges: Vec<_> = owner_edges
            .iter()
            .filter(|e| e.kind == CrateDepKind::Normal && e.key == port_pkg)
            .collect();
        if port_edges.len() != 1 {
            wiring_issues.push(format!(
                "{owner_cargo} must declare exactly one dependency edge on '{port_pkg}' (found {})",
                port_edges.len()
            ));
        } else {
            let e = port_edges[0];
            if !e.workspace
                || e.target_cfg.is_some()
                || e.optional == Some(true)
                || e.version.is_some()
                || e.git.is_some()
                || e.rev.is_some()
                || e.branch.is_some()
                || e.tag.is_some()
                || e.path.is_some()
                || e.registry.is_some()
                || e.registry_index.is_some()
                || e.package_alias.is_some()
                || e.default_features.is_some()
                || !e.features.is_empty()
                || !e.extra_keys.is_empty()
                || !e.invalid_keys.is_empty()
            {
                wiring_issues.push(format!(
                    "{owner_cargo} port dependency '{port_pkg}' must inherit cleanly via required `workspace = true` without optional/source/alias/default-features/extra overrides"
                ));
            }
        }
    }

    // 4. Verify external reference pin & crate feature edges (Reference mode) OR absence of stale
    //    external edges (Copy mode).
    let manifest_ref_pkg = manifest_opt
        .and_then(|m| m.reference.as_ref().map(|r| r.package_name.clone()))
        .or_else(|| locked.reference_package.clone());

    if locked.mode == InstallMode::Reference {
        if let Some(lock_git) = locked.reference_git_url.as_deref()
            && let Err(reason) = validate_cargo_git_url(lock_git)
        {
            wiring_issues.push(format!(
                "blocks.lock.toml reference_git_url '{lock_git}' for '{}' is not a valid Cargo Git URL: {reason}",
                locked.id
            ));
        }
        if let Some(ref_pkg) = &manifest_ref_pkg {
            match wiring.workspace_dep_keys.get(ref_pkg) {
                None => {
                    wiring_issues.push(format!(
                        "{ws_cargo} [workspace.dependencies] is missing pinned package '{ref_pkg}'"
                    ));
                }
                Some(obs) => {
                    let expected_default_features = manifest_opt
                        .and_then(|m| m.reference.as_ref().map(|r| r.default_features))
                        .unwrap_or_else(|| locked.reference_default_features.unwrap_or(true));
                    let expected_ver_owned: Option<String>;
                    let expected_pin = match locked.reference_source_kind.as_deref() {
                        Some("version") => {
                            expected_ver_owned = manifest_opt
                                .and_then(|m| {
                                    m.reference
                                        .as_ref()
                                        .map(|r| format!("={}", r.package_version))
                                })
                                .or_else(|| {
                                    locked.reference_version.as_deref().map(|v| format!("={v}"))
                                });
                            ExpectedReferencePin::Version {
                                version: expected_ver_owned.as_deref().unwrap_or(""),
                            }
                        }
                        _ => {
                            let expected_git = locked.reference_git_url.as_deref().unwrap_or(
                                manifest_opt
                                    .map(|m| m.provenance.repo.as_str())
                                    .unwrap_or(locked.repo.as_str()),
                            );
                            let expected_rev = manifest_opt
                                .map(|m| m.provenance.rev.as_str())
                                .unwrap_or(locked.rev.as_str());
                            ExpectedReferencePin::GitRev {
                                git: expected_git,
                                rev: expected_rev,
                            }
                        }
                    };
                    wiring_issues.extend(validate_reference_workspace_dep(
                        ws_root,
                        ref_pkg,
                        &locked.id,
                        expected_pin,
                        None,
                        expected_default_features,
                        None,
                        obs,
                    ));
                }
            }

            let expected_normal: BTreeSet<String> = locked
                .reference_features
                .iter()
                .filter(|f| !locked.target_gated_features.contains_key(*f))
                .cloned()
                .collect();
            let mut expected_by_cfg: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for (feat, cfg) in &locked.target_gated_features {
                expected_by_cfg
                    .entry(cfg.clone())
                    .or_default()
                    .insert(feat.clone());
            }

            // Shared single-owner reference-edge validation across ALL effective workspace members
            // (explicit, glob-expanded, and implicit local path-dep members).
            for (_, message) in validate_reference_crate_edges(
                ws_root,
                &owner_path,
                ref_pkg,
                &expected_normal,
                &expected_by_cfg,
                true,
                wiring,
            ) {
                wiring_issues.push(message);
            }
        }
    } else if locked.mode == InstallMode::Copy
        && let Some(ref_pkg) = &manifest_ref_pkg
    {
        for (_, message) in validate_copy_mode_no_stale_external_pin(
            ws_root,
            &owner_path,
            ref_pkg,
            &locked.id,
            wiring,
        ) {
            wiring_issues.push(message);
        }
    }

    // 5. Detect any Cargo dependency cycle across `[dependencies]`, `[build-dependencies]`,
    //    `[target.<cfg>.dependencies]`, and `[target.<cfg>.build-dependencies]` across the
    //    workspace members and referenced local path crates (including `shared-kernel-domain`).
    verify_workspace_dependency_cycles(scanned_ws_root, wiring, wiring_issues);

    // 6. Verify exact `[owners.<owner_key>]` entry in `<ws_root>/dependency-owners.toml` with
    //    exact normalized managed `owns_external`, matching crate_path/package/block_id/mode,
    //    notice_sha256, no conflicting legacy `external` key, and no conflicting ownership in
    //    other `[owners.*]`.
    let mut expected_owns: BTreeSet<String> = manifest_opt
        .map(|m| m.wraps_external.iter().cloned().collect())
        .unwrap_or_default();
    if locked.mode == InstallMode::Reference
        && let Some(ref_pkg) = &manifest_ref_pkg
    {
        expected_owns.insert(ref_pkg.clone());
    }
    let incompatible_slice: &[String] = manifest_opt
        .map(|m| m.incompatible_external_owners.as_slice())
        .unwrap_or(&[]);
    let owner_ref_pkg = if locked.mode == InstallMode::Reference {
        manifest_ref_pkg.as_deref()
    } else {
        None
    };
    let expected_notice_sha: Option<String> = manifest_opt
        .map(|m| resolve_expected_notice_sha256(m).ok().flatten())
        .unwrap_or_else(|| locked.notice_sha256.clone());
    for (_, _, message) in validate_owner_registry_conflicts(
        ws_root,
        &locked.id,
        &owner_key,
        &owner_path,
        &owner_pkg,
        locked.mode.as_str(),
        &expected_owns,
        incompatible_slice,
        owner_ref_pkg,
        expected_notice_sha.as_deref(),
        wiring,
        true,
    ) {
        wiring_issues.push(message);
    }

    // 7. Shared effective workspace MSRV compatibility (covering `[workspace.package]`, root
    //    `[package]`, and EVERY effective workspace member) AND incompatible external owners
    //    strictly scoped to `locked.workspace_root`!
    let required_msrv = manifest_opt
        .map(|m| m.msrv.as_str())
        .unwrap_or(locked.msrv.as_str());
    wiring_issues.extend(validate_effective_workspace_msrv(
        ws_root,
        &locked.id,
        required_msrv,
        wiring,
    ));

    if let Some(manifest) = manifest_opt
        && !manifest.incompatible_external_owners.is_empty()
    {
        let cache_key = (ws_phys.clone(), locked.target.clone());
        if !local_owners_cache.contains_key(&cache_key) {
            let scanned = workspace.scan_local_owners_in_workspace(&locked.target, ws_root)?;
            local_owners_cache.insert(cache_key.clone(), scanned);
        }
        let local_view = local_owners_cache
            .get(&cache_key)
            .expect("local owners inserted above");
        for (_, message) in validate_incompatible_external_owners(
            ws_root,
            &locked.target,
            &locked.slot,
            &owner_path,
            &locked.id,
            &manifest.incompatible_external_owners,
            &local_view.owners,
            wiring,
        ) {
            wiring_issues.push(message);
        }
    }

    Ok(())
}

/// Checks the workspace + referenced local path crate graph for any directed cycle across
/// `dependencies` and `build-dependencies` (including all `[target.<cfg>.*]` sections),
/// matching Cargo's acyclic Normal+Build metadata invariant.
///
/// Graph nodes are keyed strictly by actual normalized local crate directory path (`norm_dir`),
/// and adjacency edges come ONLY from resolved local `path` dependencies (direct `path = "..."`
/// or inherited `workspace = true` pointing to a `[workspace.dependencies]` entry with a `path`),
/// so registry/git dependencies sharing a name with a local crate never trigger false cycles.
pub(crate) fn verify_workspace_dependency_cycles(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
    wiring_issues: &mut Vec<String>,
) {
    struct CycleCrateNode<'a> {
        src_dir: String,
        is_ws_member: bool,
        edges: &'a [CrateDepObserved],
        inherited_targets: Option<&'a BTreeMap<String, String>>,
    }

    let mut name_by_dir: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut raw_crates: Vec<CycleCrateNode<'_>> = Vec::new();
    let mut ws_members_seen: BTreeSet<String> = BTreeSet::new();

    for member in wiring
        .crate_packages
        .keys()
        .chain(wiring.crate_dep_edges.keys())
    {
        if !ws_members_seen.insert(member.clone()) {
            continue;
        }
        let Some(norm_dir) = normalize_joined_rel_path(ws_root, member) else {
            continue;
        };
        let pkg_name = wiring
            .crate_packages
            .get(member)
            .and_then(|p| p.name.clone());
        name_by_dir.insert(norm_dir.clone(), pkg_name);
        let edges = wiring
            .crate_dep_edges
            .get(member)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        raw_crates.push(CycleCrateNode {
            src_dir: norm_dir,
            is_ws_member: true,
            edges,
            inherited_targets: None,
        });
    }
    for (norm_dir, local) in &wiring.path_dep_crates {
        if !name_by_dir.contains_key(norm_dir) {
            name_by_dir.insert(norm_dir.clone(), local.package.name.clone());
            raw_crates.push(CycleCrateNode {
                src_dir: norm_dir.clone(),
                is_ws_member: false,
                edges: local.edges.as_slice(),
                inherited_targets: Some(&local.inherited_path_targets),
            });
        }
    }

    let mut name_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in name_by_dir.values().flatten() {
        *name_counts.entry(name.as_str()).or_insert(0) += 1;
    }
    let mut display_by_dir: BTreeMap<String, String> = BTreeMap::new();
    for (dir, name_opt) in &name_by_dir {
        let label = match name_opt.as_deref() {
            Some(name) if name_counts.get(name).copied().unwrap_or(0) == 1 => name.to_string(),
            Some(name) => format!("{name} ({dir})"),
            None => dir.clone(),
        };
        display_by_dir.insert(dir.clone(), label);
    }

    let mut adj: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for CycleCrateNode {
        src_dir,
        is_ws_member,
        edges,
        inherited_targets,
    } in raw_crates
    {
        let entry = adj.entry(src_dir.clone()).or_default();
        for edge in edges {
            if !matches!(edge.kind, CrateDepKind::Normal | CrateDepKind::Build) {
                continue;
            }
            // Cargo ignores member-level `path` when `workspace = true` is set, resolving
            // strictly from the enclosing `[workspace.dependencies.<key>]`.
            let target_dir = if edge.workspace {
                if is_ws_member {
                    wiring
                        .workspace_dep_keys
                        .get(&edge.key)
                        .and_then(|obs| obs.path.as_deref())
                        .and_then(|rel| normalize_joined_rel_path(ws_root, rel))
                        .filter(|dir| name_by_dir.contains_key(dir))
                } else {
                    inherited_targets
                        .and_then(|map| map.get(&edge.key))
                        .cloned()
                        .filter(|dir| name_by_dir.contains_key(dir))
                }
            } else if let Some(rel) = edge.path.as_deref() {
                normalize_joined_rel_path(&src_dir, rel).filter(|dir| name_by_dir.contains_key(dir))
            } else {
                None
            };

            if let Some(dst_dir) = target_dir {
                entry.push((dst_dir, format_dep_edge(edge)));
            }
        }
    }

    detect_dependency_cycles_with_labels(&adj, Some(&display_by_dir), wiring_issues);
}

const MAX_REPORTED_CYCLES: usize = 64;
const MAX_CYCLE_DIAGNOSTIC_BYTES: usize = 16 * 1024;
const MAX_CYCLE_LABEL_BYTES: usize = 256;
const TRUNCATION_NOTICE_RESERVE: usize = 256;
const CYCLE_BODY_BUDGET: usize = MAX_CYCLE_DIAGNOSTIC_BYTES - TRUNCATION_NOTICE_RESERVE;
const MAX_OVERSIZED_CYCLE_PREVIEW_NODES: usize = 4;

struct DfsFrame<'a> {
    node: &'a str,
    incoming: Option<&'a str>,
    neighbors: &'a [(String, String)],
    next_idx: usize,
}

fn truncate_utf8_label(label: &str, max_bytes: usize) -> Cow<'_, str> {
    if label.len() <= max_bytes {
        return Cow::Borrowed(label);
    }
    if max_bytes <= 3 {
        let mut end = max_bytes;
        while end > 0 && !label.is_char_boundary(end) {
            end -= 1;
        }
        return Cow::Borrowed(&label[..end]);
    }
    let mut end = max_bytes - 3;
    while end > 0 && !label.is_char_boundary(end) {
        end -= 1;
    }
    Cow::Owned(format!("{}...", &label[..end]))
}

fn bounded_node_label<'a>(
    node: &'a str,
    labels: Option<&'a BTreeMap<String, String>>,
) -> Cow<'a, str> {
    let raw = labels
        .and_then(|map| map.get(node).map(String::as_str))
        .unwrap_or(node);
    truncate_utf8_label(raw, MAX_CYCLE_LABEL_BYTES)
}

#[cfg(test)]
fn detect_dependency_cycles(
    adj: &BTreeMap<String, Vec<(String, String)>>,
    issues: &mut Vec<String>,
) {
    detect_dependency_cycles_with_labels(adj, None, issues);
}

/// Iterative 3-color DFS (0 = unvisited, 1 = on stack, 2 = visited) over borrowed `&'a str`
/// frames with zero per-edge string clones, preserving exact ordered cycle diagnostics while
/// bounding individual labels, total emitted cycle count, and aggregate diagnostic bytes
/// strictly `<= MAX_CYCLE_DIAGNOSTIC_BYTES` against pathological dense or oversized graphs.
fn detect_dependency_cycles_with_labels<'a>(
    adj: &'a BTreeMap<String, Vec<(String, String)>>,
    labels: Option<&'a BTreeMap<String, String>>,
    issues: &mut Vec<String>,
) {
    let mut state: BTreeMap<&'a str, u8> = BTreeMap::new();
    let mut stack: Vec<DfsFrame<'a>> = Vec::new();
    let mut reported: BTreeSet<String> = BTreeSet::new();
    let mut emitted_cycles = 0usize;
    let mut emitted_bytes = 0usize;
    let mut truncated_cycles = 0usize;

    for (start_node, start_neighbors) in adj {
        if state.get(start_node.as_str()).copied().unwrap_or(0) != 0 {
            continue;
        }
        state.insert(start_node.as_str(), 1);
        stack.push(DfsFrame {
            node: start_node.as_str(),
            incoming: None,
            neighbors: start_neighbors.as_slice(),
            next_idx: 0,
        });

        while !stack.is_empty() {
            let top = stack.len() - 1;
            if stack[top].next_idx < stack[top].neighbors.len() {
                let edge_idx = stack[top].next_idx;
                stack[top].next_idx += 1;
                let (next_str, edge_label_str) = &stack[top].neighbors[edge_idx];
                let next = next_str.as_str();
                let edge_label = edge_label_str.as_str();

                match state.get(next).copied().unwrap_or(0) {
                    1 => {
                        if emitted_cycles >= MAX_REPORTED_CYCLES
                            || emitted_bytes >= CYCLE_BODY_BUDGET
                        {
                            truncated_cycles = truncated_cycles.saturating_add(1);
                            continue;
                        }
                        if let Some(pos) = stack.iter().position(|f| f.node == next) {
                            let cycle_slice = &stack[pos..];
                            let est_len =
                                estimate_cycle_message_len(cycle_slice, edge_label, next, labels);
                            if emitted_bytes.saturating_add(est_len) <= CYCLE_BODY_BUDGET {
                                let cycle_desc =
                                    format_cycle_desc(cycle_slice, edge_label, next, labels);
                                if reported.insert(cycle_desc.clone()) {
                                    let msg = format!(
                                        "Cargo workspace dependency cycle detected: {cycle_desc}"
                                    );
                                    let remaining = CYCLE_BODY_BUDGET.saturating_sub(emitted_bytes);
                                    let bounded = truncate_utf8_label(&msg, remaining).into_owned();
                                    emitted_bytes = emitted_bytes.saturating_add(bounded.len());
                                    emitted_cycles += 1;
                                    issues.push(bounded);
                                }
                            } else if emitted_cycles == 0 {
                                // Even a single very long cycle (e.g. 16,384 nodes) must emit a
                                // bounded diagnostic summary strictly within the byte budget.
                                let summary = format_bounded_long_cycle(
                                    cycle_slice,
                                    edge_label,
                                    next,
                                    labels,
                                );
                                let msg =
                                    format!("Cargo workspace dependency cycle detected: {summary}");
                                let bounded =
                                    truncate_utf8_label(&msg, CYCLE_BODY_BUDGET).into_owned();
                                emitted_bytes = CYCLE_BODY_BUDGET;
                                emitted_cycles = 1;
                                issues.push(bounded);
                            } else {
                                truncated_cycles = truncated_cycles.saturating_add(1);
                                emitted_bytes = CYCLE_BODY_BUDGET;
                            }
                        }
                    }
                    0 => {
                        let next_neighbors = adj.get(next).map(Vec::as_slice).unwrap_or(&[]);
                        state.insert(next, 1);
                        stack.push(DfsFrame {
                            node: next,
                            incoming: Some(edge_label),
                            neighbors: next_neighbors,
                            next_idx: 0,
                        });
                    }
                    _ => {}
                }
            } else {
                let finished = stack.pop().unwrap();
                state.insert(finished.node, 2);
            }
        }
    }

    if truncated_cycles > 0 {
        let notice = format!(
            "Cargo workspace dependency cycle diagnostics truncated after {emitted_cycles} cycle(s) ({truncated_cycles} additional cycle edge(s) omitted; byte budget {MAX_CYCLE_DIAGNOSTIC_BYTES})"
        );
        let remaining = MAX_CYCLE_DIAGNOSTIC_BYTES.saturating_sub(emitted_bytes);
        issues.push(truncate_utf8_label(&notice, remaining).into_owned());
    }
}

fn estimate_cycle_message_len(
    cycle_slice: &[DfsFrame<'_>],
    edge_label: &str,
    next: &str,
    labels: Option<&BTreeMap<String, String>>,
) -> usize {
    let mut len = "Cargo workspace dependency cycle detected: ".len();
    for (idx, frame) in cycle_slice.iter().enumerate() {
        if idx > 0 {
            len = len.saturating_add(1);
            if let Some(lbl) = frame.incoming {
                len = len
                    .saturating_add(8)
                    .saturating_add(lbl.len().min(MAX_CYCLE_LABEL_BYTES));
            }
        }
        let raw_node_len = labels
            .and_then(|map| map.get(frame.node).map(String::len))
            .unwrap_or(frame.node.len());
        len = len.saturating_add(raw_node_len.min(MAX_CYCLE_LABEL_BYTES));
    }
    let raw_next_len = labels
        .and_then(|map| map.get(next).map(String::len))
        .unwrap_or(next.len());
    len.saturating_add(9)
        .saturating_add(edge_label.len().min(MAX_CYCLE_LABEL_BYTES))
        .saturating_add(raw_next_len.min(MAX_CYCLE_LABEL_BYTES))
}

fn format_cycle_desc(
    cycle_slice: &[DfsFrame<'_>],
    edge_label: &str,
    next: &str,
    labels: Option<&BTreeMap<String, String>>,
) -> String {
    let mut out = String::new();
    for (idx, frame) in cycle_slice.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
            if let Some(lbl) = frame.incoming {
                let bounded_lbl = truncate_utf8_label(lbl, MAX_CYCLE_LABEL_BYTES);
                out.push_str("--[");
                out.push_str(&bounded_lbl);
                out.push_str("]--> ");
            }
        }
        let bounded_node = bounded_node_label(frame.node, labels);
        out.push_str(&bounded_node);
    }
    let bounded_edge = truncate_utf8_label(edge_label, MAX_CYCLE_LABEL_BYTES);
    let bounded_next = bounded_node_label(next, labels);
    out.push_str(" --[");
    out.push_str(&bounded_edge);
    out.push_str("]--> ");
    out.push_str(&bounded_next);
    out
}

fn format_bounded_long_cycle(
    cycle_slice: &[DfsFrame<'_>],
    edge_label: &str,
    next: &str,
    labels: Option<&BTreeMap<String, String>>,
) -> String {
    let total_nodes = cycle_slice.len();
    let head_count = total_nodes.min(MAX_OVERSIZED_CYCLE_PREVIEW_NODES);
    let mut out = String::new();
    for (idx, frame) in cycle_slice[..head_count].iter().enumerate() {
        if idx > 0 {
            out.push(' ');
            if let Some(lbl) = frame.incoming {
                let bounded_lbl = truncate_utf8_label(lbl, MAX_CYCLE_LABEL_BYTES);
                out.push_str("--[");
                out.push_str(&bounded_lbl);
                out.push_str("]--> ");
            }
        }
        let bounded_node = bounded_node_label(frame.node, labels);
        out.push_str(&bounded_node);
    }
    if total_nodes > head_count + 1 {
        let omitted = total_nodes - head_count - 1;
        let last = &cycle_slice[total_nodes - 1];
        let noun = if omitted == 1 { "node" } else { "nodes" };
        out.push_str(&format!(" ... ({omitted} {noun} omitted) ... "));
        out.push_str(&bounded_node_label(last.node, labels));
    } else if total_nodes == head_count + 1 {
        let last = &cycle_slice[total_nodes - 1];
        out.push(' ');
        if let Some(lbl) = last.incoming {
            let bounded_lbl = truncate_utf8_label(lbl, MAX_CYCLE_LABEL_BYTES);
            out.push_str("--[");
            out.push_str(&bounded_lbl);
            out.push_str("]--> ");
        }
        out.push_str(&bounded_node_label(last.node, labels));
    }
    let bounded_edge = truncate_utf8_label(edge_label, MAX_CYCLE_LABEL_BYTES);
    let bounded_next = bounded_node_label(next, labels);
    out.push_str(" --[");
    out.push_str(&bounded_edge);
    out.push_str("]--> ");
    out.push_str(&bounded_next);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference recursive 3-color DFS matching the original verify implementation, used strictly
    /// in unit tests to prove exact diagnostic parity across all 512 directed 3-node graphs.
    fn reference_recursive_cycles(
        adj: &BTreeMap<String, Vec<(String, String)>>,
        issues: &mut Vec<String>,
    ) {
        let mut state: BTreeMap<String, u8> = BTreeMap::new();
        let mut stack: Vec<(String, Option<String>)> = Vec::new();
        let mut reported: BTreeSet<String> = BTreeSet::new();

        fn dfs(
            node: &str,
            adj: &BTreeMap<String, Vec<(String, String)>>,
            state: &mut BTreeMap<String, u8>,
            stack: &mut Vec<(String, Option<String>)>,
            reported: &mut BTreeSet<String>,
            issues: &mut Vec<String>,
        ) {
            state.insert(node.to_string(), 1);
            if let Some(neighbors) = adj.get(node) {
                for (next, edge_label) in neighbors {
                    match state.get(next).copied().unwrap_or(0) {
                        1 => {
                            if let Some(pos) = stack.iter().position(|(n, _)| n == next) {
                                let mut parts: Vec<String> = Vec::new();
                                for (idx, (pkg, incoming)) in stack[pos..].iter().enumerate() {
                                    if idx > 0
                                        && let Some(lbl) = incoming
                                    {
                                        parts.push(format!("--[{lbl}]-->"));
                                    }
                                    parts.push(pkg.clone());
                                }
                                parts.push(format!("--[{edge_label}]-->"));
                                parts.push(next.clone());
                                let cycle_desc = parts.join(" ");
                                if reported.insert(cycle_desc.clone()) {
                                    issues.push(format!(
                                        "Cargo workspace dependency cycle detected: {cycle_desc}"
                                    ));
                                }
                            }
                        }
                        0 => {
                            stack.push((next.clone(), Some(edge_label.clone())));
                            dfs(next, adj, state, stack, reported, issues);
                            stack.pop();
                        }
                        _ => {}
                    }
                }
            }
            state.insert(node.to_string(), 2);
        }

        for node in adj.keys() {
            if state.get(node).copied().unwrap_or(0) == 0 {
                stack.push((node.clone(), None));
                dfs(node, adj, &mut state, &mut stack, &mut reported, issues);
                stack.pop();
            }
        }
    }

    #[test]
    fn iterative_cycle_dfs_matches_recursive_reference_across_all_512_three_node_graphs() {
        let nodes = ["a", "b", "c"];
        for mask in 0u16..512 {
            let mut adj: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
            for &n in &nodes {
                adj.insert(n.to_string(), Vec::new());
            }
            for i in 0..3 {
                for j in 0..3 {
                    let bit = i * 3 + j;
                    if (mask & (1u16 << bit)) != 0 {
                        adj.get_mut(nodes[i])
                            .unwrap()
                            .push((nodes[j].to_string(), format!("dependencies:{}", nodes[j])));
                    }
                }
            }

            let mut expected = Vec::new();
            let mut actual = Vec::new();
            reference_recursive_cycles(&adj, &mut expected);
            detect_dependency_cycles(&adj, &mut actual);
            assert_eq!(
                actual, expected,
                "mismatch for 3-node directed graph mask={mask:#05x}"
            );
        }
    }

    #[test]
    fn iterative_cycle_dfs_matches_reference_on_mixed_chains_and_disconnected_cycles() {
        let mut adj: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        adj.insert("c0".into(), vec![("c1".into(), "dependencies:c1".into())]);
        adj.insert(
            "c1".into(),
            vec![
                ("c2".into(), "build-dependencies:c2".into()),
                ("leaf".into(), "dependencies:leaf".into()),
            ],
        );
        adj.insert("c2".into(), vec![("c0".into(), "dependencies:c0".into())]);
        adj.insert("m0".into(), vec![("m1".into(), "dependencies:m1".into())]);
        adj.insert("m1".into(), vec![("m0".into(), "dependencies:m0".into())]);
        // Note: "leaf" intentionally omitted from adj keys to verify sink handling parity.

        let mut expected = Vec::new();
        let mut actual = Vec::new();
        reference_recursive_cycles(&adj, &mut expected);
        detect_dependency_cycles(&adj, &mut actual);
        assert_eq!(actual, expected);
        assert_eq!(actual.len(), 2);
    }

    #[test]
    fn iterative_cycle_dfs_handles_16384_node_chain_and_cycle_on_128kib_stack() {
        let handle = std::thread::Builder::new()
            .name("verify-dfs-small-stack".into())
            .stack_size(128 * 1024)
            .spawn(|| {
                const N: usize = 16_384;
                let mut adj: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
                for i in 0..N {
                    let node = format!("n{i:05}");
                    let mut edges = Vec::new();
                    if i + 1 < N {
                        let next = format!("n{:05}", i + 1);
                        edges.push((next.clone(), format!("dependencies:{next}")));
                    }
                    adj.insert(node, edges);
                }

                // 1. 16,384-node acyclic chain -> 0 issues, no stack overflow!
                let mut chain_issues = Vec::new();
                detect_dependency_cycles(&adj, &mut chain_issues);
                assert!(chain_issues.is_empty(), "{chain_issues:?}");

                // 2. Close into a 16,384-node cycle -> detected with bounded diagnostic size!
                adj.get_mut(&format!("n{:05}", N - 1))
                    .unwrap()
                    .push(("n00000".into(), "dependencies:n00000".into()));
                let mut cycle_issues = Vec::new();
                detect_dependency_cycles(&adj, &mut cycle_issues);
                assert_eq!(cycle_issues.len(), 1, "{cycle_issues:?}");
                assert!(
                    cycle_issues[0].contains("Cargo workspace dependency cycle detected:"),
                    "{}",
                    cycle_issues[0]
                );
                // 4 preview head nodes (n00000..n00003) + 1 displayed tail node (n16383)
                // => exactly 16384 - 4 - 1 = 16379 nodes omitted (never double-counting n16383!).
                assert!(
                    cycle_issues[0].contains("(16379 nodes omitted)"),
                    "expected exact omitted count 16379 (excluding displayed closing tail node), got: {}",
                    cycle_issues[0]
                );
                assert!(
                    cycle_issues[0].len() <= 1024,
                    "oversized cycle diagnostic must stay bounded, got {} bytes",
                    cycle_issues[0].len()
                );
            })
            .unwrap();
        handle.join().unwrap();
    }

    #[test]
    fn iterative_cycle_dfs_caps_pathological_dense_cycle_diagnostics() {
        // Complete directed graph K_20 has hundreds of cycle back-edges; verify count & bytes stay bounded.
        let mut adj: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for i in 0..20usize {
            let mut edges = Vec::new();
            for j in 0..20usize {
                let target = format!("k{j:02}");
                edges.push((target.clone(), format!("dependencies:{target}")));
            }
            adj.insert(format!("k{i:02}"), edges);
        }

        let mut issues = Vec::new();
        detect_dependency_cycles(&adj, &mut issues);
        assert!(
            issues.len() <= MAX_REPORTED_CYCLES + 1,
            "too many cycle diagnostics emitted: {}",
            issues.len()
        );
        let total_bytes: usize = issues.iter().map(String::len).sum();
        assert!(
            total_bytes <= MAX_CYCLE_DIAGNOSTIC_BYTES,
            "aggregate cycle diagnostic bytes must stay strictly <= 16 KiB, got {total_bytes}"
        );
        assert!(
            issues
                .last()
                .unwrap()
                .contains("cycle diagnostics truncated"),
            "expected truncation summary, got: {:?}",
            issues.last()
        );
    }

    #[test]
    fn self_cycle_with_32768_byte_edge_label_stays_within_16kib_and_utf8_safe() {
        for (label, huge_edge) in [
            ("ascii-32k", "x".repeat(32_768)),
            ("utf8-32k", "🔥".repeat(8_192)),
        ] {
            let mut adj: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
            adj.insert(
                "self_node".into(),
                vec![("self_node".into(), format!("dependencies:{huge_edge}"))],
            );
            let mut issues = Vec::new();
            detect_dependency_cycles(&adj, &mut issues);
            assert_eq!(issues.len(), 1, "{label}: {issues:?}");
            let total_bytes: usize = issues.iter().map(String::len).sum();
            assert!(
                total_bytes <= MAX_CYCLE_DIAGNOSTIC_BYTES,
                "{label}: emitted {total_bytes} bytes > MAX_CYCLE_DIAGNOSTIC_BYTES ({MAX_CYCLE_DIAGNOSTIC_BYTES})"
            );
            assert!(
                issues[0].contains("..."),
                "{label}: expected truncated edge label marker: {}",
                issues[0]
            );
        }
    }

    #[test]
    fn bounded_long_cycle_omitted_node_count_never_double_counts_tail_node() {
        // Build a 10-node cycle (`n0..n9` -> `n0`): head displays 4 (`n0..n3`), tail displays `n9` (1),
        // so omitted nodes are `n4, n5, n6, n7, n8` = exactly 5 (NOT 6!).
        let nodes: Vec<String> = (0..10).map(|i| format!("n{i}")).collect();
        let edges: Vec<String> = (0..10).map(|i| format!("dep:n{i}")).collect();
        let empty: Vec<(String, String)> = Vec::new();
        let frames: Vec<DfsFrame<'_>> = (0..10)
            .map(|i| DfsFrame {
                node: nodes[i].as_str(),
                incoming: if i == 0 {
                    None
                } else {
                    Some(edges[i].as_str())
                },
                neighbors: empty.as_slice(),
                next_idx: 0,
            })
            .collect();
        let summary_10 = format_bounded_long_cycle(&frames, "dep:n0", "n0", None);
        assert!(
            summary_10.contains("(5 nodes omitted)"),
            "10-node cycle must omit exactly 5 nodes, got: {summary_10}"
        );
        assert!(summary_10.contains("n9 --[dep:n0]--> n0"), "{summary_10}");

        // 6-node cycle (`n0..n5`): head displays `n0..n3` (4), tail displays `n5` (1) -> 1 node omitted (`n4`).
        let summary_6 = format_bounded_long_cycle(&frames[..6], "dep:n0", "n0", None);
        assert!(
            summary_6.contains("(1 node omitted)"),
            "6-node cycle must omit exactly 1 node, got: {summary_6}"
        );

        // 5-node cycle (`n0..n4`): head displays `n0..n3` (4), tail displays `n4` (1) -> 0 omitted!
        let summary_5 = format_bounded_long_cycle(&frames[..5], "dep:n0", "n0", None);
        assert!(
            !summary_5.contains("omitted"),
            "5-node cycle displays all 5 nodes with 0 omitted, got: {summary_5}"
        );
        assert!(summary_5.contains("n4 --[dep:n0]--> n0"), "{summary_5}");
    }

    #[test]
    fn path_based_cycle_check_ignores_registry_dep_sharing_local_crate_name() {
        use crate::ports::{CratePackageObserved, WorkspaceDepObserved};

        let mut wiring = WorkspaceWiringSnapshot::default();
        wiring.workspace_members.push("crates/log".into());
        wiring.crate_packages.insert(
            "crates/log".into(),
            CratePackageObserved {
                name: Some("log".into()),
                ..Default::default()
            },
        );
        wiring.workspace_dep_keys.insert(
            "ws-log".into(),
            WorkspaceDepObserved {
                version: Some("0.4".into()),
                package_alias: Some("log".into()),
                ..Default::default()
            },
        );
        wiring.crate_dep_edges.insert(
            "crates/log".into(),
            vec![
                CrateDepObserved {
                    key: "real-log".into(),
                    kind: CrateDepKind::Normal,
                    version: Some("0.4".into()),
                    package_alias: Some("log".into()),
                    ..Default::default()
                },
                CrateDepObserved {
                    key: "ws-log".into(),
                    kind: CrateDepKind::Normal,
                    workspace: true,
                    ..Default::default()
                },
            ],
        );

        let mut issues = Vec::new();
        verify_workspace_dependency_cycles("runtime", &wiring, &mut issues);
        assert!(
            issues.is_empty(),
            "registry/workspace non-path deps named 'log' must NOT cause false self-cycle: {issues:?}"
        );

        // Adding an actual local path self-edge MUST still detect the cycle!
        wiring
            .crate_dep_edges
            .get_mut("crates/log")
            .unwrap()
            .push(CrateDepObserved {
                key: "self-log".into(),
                kind: CrateDepKind::Normal,
                path: Some(".".into()),
                ..Default::default()
            });
        verify_workspace_dependency_cycles("runtime", &wiring, &mut issues);
        assert_eq!(
            issues.len(),
            1,
            "real local path self-cycle must be caught: {issues:?}"
        );
    }
}
