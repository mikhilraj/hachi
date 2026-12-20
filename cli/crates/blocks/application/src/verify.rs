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
    CatalogStore, CrateDepEdgeSpec, CrateDepKind, CrateDepObserved, DigestPort,
    WorkspacePackageFields, WorkspaceStore, WorkspaceWiringSnapshot,
};
use blocks_domain::model::{BlockManifest, CopyMapping, CopySource, InstallMode, LockedBlock};
use blocks_domain::semver::msrv_compatible;
use shared_kernel_domain::error::Result;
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
    let mut ok = true;

    for locked in lock.blocks.values() {
        let mut wiring_issues = Vec::new();

        // 1. Load authoritative catalog manifest & verify bundle integrity + lock identity parity.
        let require_dist = require_cached_distribution
            && (locked.mode == InstallMode::Copy || !locked.used_kernel_port);
        let loaded_manifest = catalog.load_manifest(&locked.id);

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
            Err(err) => (false, Some(err.to_string()), None),
        };

        // Inspect live Cargo workspace/member/path-dep wiring before deriving expected Cargo.toml
        // hashes so deterministic workspace-inheritance rendering matches `install.rs` byte-for-byte.
        let wiring = workspace.inspect_workspace_wiring(&locked.workspace_root)?;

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

        if let Some(manifest) = &manifest_opt {
            let expected_files = derive_expected_managed_files(
                catalog,
                workspace,
                digest,
                locked,
                manifest,
                &wiring.workspace_package,
            );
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
                        match workspace.read_file(expected_path)? {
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
            // Manifest unavailable: still verify every recorded lock file on disk.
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

        // 3. Strict independently-derived live Cargo.toml (workspace, local/kernel/external deps,
        //    build-dependencies, cycle graph, package inheritance, crate edges) &
        //    dependency-owners.toml verification!
        verify_live_workspace_wiring(
            locked,
            manifest_opt.as_ref(),
            workspace,
            &wiring,
            &mut wiring_issues,
        )?;

        let wiring_ok = wiring_issues.is_empty();
        if !wiring_ok {
            wiring_drift_count += wiring_issues.len();
            ok = false;
        }
        if !catalog_integrity_ok {
            ok = false;
        }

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
    match workspace.read_file(path)? {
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
    if locked.version != manifest.version {
        errs.push(format!(
            "lock version '{}' != catalog version '{}' for '{}'",
            locked.version, manifest.version, manifest.id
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

    // Independently derive expected NOTICE digest from manifest distribution files.
    let expected_notice_sha = if manifest.provenance.notice_path.is_empty() {
        None
    } else {
        manifest
            .distribution_files
            .iter()
            .find(|f| f.path == manifest.provenance.notice_path)
            .map(|f| f.sha256.clone())
    };
    if locked.notice_sha256 != expected_notice_sha {
        errs.push(format!(
            "lock notice_sha256 '{:?}' != catalog NOTICE digest '{:?}' for '{}'",
            locked.notice_sha256, expected_notice_sha, manifest.id
        ));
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
    let ws_root = &locked.workspace_root;
    let domain_pkg_name = if locked.used_kernel_port {
        "shared-kernel-domain".to_string()
    } else {
        BlockManifest::rust_package_name(&slot, "domain")
    };
    let domain_crate_ident = domain_pkg_name.replace('-', "_");

    let mut expected: BTreeMap<String, Option<String>> = BTreeMap::new();

    // 1. Domain crate files (only when not reusing shared-kernel-domain).
    if !locked.used_kernel_port && !manifest.port_copy_files.is_empty() {
        let domain_dir = manifest.rust_crate_rel_dir(ws_root, &slot, "domain");
        let domain_lib = BlockManifest::rust_lib_name(&slot, "domain");
        let expected_dom_cargo = workspace
            .render_or_patch_crate_cargo_toml(
                None,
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
            let expected_sha = manifest
                .distribution_files
                .iter()
                .find(|f| f.path == mapping.source)
                .map(|f| f.sha256.clone());
            expected.insert(format!("{domain_dir}/{}", mapping.dest), expected_sha);
        }
    }

    // 2. Infrastructure/presentation owning crate files.
    let infra_dir = manifest.rust_crate_rel_dir(ws_root, &slot, &manifest.layer);
    let infra_pkg = BlockManifest::rust_package_name(&slot, &manifest.layer);
    let infra_lib = BlockManifest::rust_lib_name(&slot, &manifest.layer);
    let mut expected_infra_edges = vec![CrateDepEdgeSpec {
        workspace_key: domain_pkg_name.clone(),
        features: vec![],
        target_cfg: None,
    }];
    if locked.mode == InstallMode::Reference
        && let Some(spec) = &manifest.reference
    {
        let sorted_features: BTreeSet<&String> = locked.reference_features.iter().collect();
        let mut normal_feats = Vec::new();
        let mut target_feats: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for feat in sorted_features {
            if let Some(cfg) = spec.target_gated_features.get(feat) {
                target_feats
                    .entry(cfg.clone())
                    .or_default()
                    .push(feat.clone());
            } else {
                normal_feats.push(feat.clone());
            }
        }
        expected_infra_edges.push(CrateDepEdgeSpec {
            workspace_key: spec.package_name.clone(),
            features: normal_feats,
            target_cfg: None,
        });
        for (cfg, feats) in target_feats {
            expected_infra_edges.push(CrateDepEdgeSpec {
                workspace_key: spec.package_name.clone(),
                features: feats,
                target_cfg: Some(cfg),
            });
        }
    }
    let expected_infra_cargo = workspace
        .render_or_patch_crate_cargo_toml(
            None,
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
        let expected_sha =
            expected_rendered_mapping_sha(catalog, digest, manifest, mapping, &domain_crate_ident);
        expected.insert(format!("{infra_dir}/{}", mapping.dest), expected_sha);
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

fn verify_live_workspace_wiring(
    locked: &LockedBlock,
    manifest_opt: Option<&BlockManifest>,
    workspace: &impl WorkspaceStore,
    wiring: &WorkspaceWiringSnapshot,
    wiring_issues: &mut Vec<String>,
) -> Result<()> {
    let ws_root = &locked.workspace_root;
    let slot = manifest_opt
        .map(|m| m.slot_for_target(&locked.target))
        .unwrap_or_else(|| locked.slot.clone());
    let layer = manifest_opt
        .map(|m| m.layer.as_str())
        .unwrap_or("infrastructure");

    for malformed in &wiring.malformed_manifests {
        wiring_issues.push(format!("malformed Cargo manifest: {malformed}"));
    }

    let has_generated_domain = manifest_opt
        .map(|m| !locked.used_kernel_port && !m.port_copy_files.is_empty())
        .unwrap_or(!locked.used_kernel_port);
    let domain_member = format!("crates/shared/{slot}/domain");
    let domain_pkg = BlockManifest::rust_package_name(&slot, "domain");
    let owner_path = format!("crates/shared/{slot}/{layer}");
    let owner_pkg = BlockManifest::rust_package_name(&slot, layer);
    let owner_key = format!("{slot}-{layer}");

    let expected_members: Vec<(String, String)> = if has_generated_domain {
        vec![
            (domain_member.clone(), domain_pkg.clone()),
            (owner_path.clone(), owner_pkg.clone()),
        ]
    } else {
        vec![(owner_path.clone(), owner_pkg.clone())]
    };

    // 1. Verify `[workspace].members`, local `[workspace.dependencies]` keys & exact paths,
    //    and `[package]` name + workspace inheritance validity for every generated crate!
    for (member, pkg_name) in &expected_members {
        if !wiring.workspace_members.iter().any(|m| m == member) {
            wiring_issues.push(format!(
                "{ws_root}/Cargo.toml [workspace].members is missing '{member}'"
            ));
        }

        // Exact local `[workspace.dependencies].<pkg_name>` check (catches wrong path, alias, git/version spoof!).
        match wiring.workspace_dep_keys.get(pkg_name) {
            None => {
                wiring_issues.push(format!(
                    "{ws_root}/Cargo.toml [workspace.dependencies] is missing generated local crate '{pkg_name}'"
                ));
            }
            Some(obs) => {
                if obs.path.as_deref() != Some(member.as_str()) {
                    wiring_issues.push(format!(
                        "{ws_root}/Cargo.toml [workspace.dependencies].{pkg_name} path '{:?}' != expected '{member}'",
                        obs.path
                    ));
                }
                if obs.git.is_some()
                    || obs.rev.is_some()
                    || obs.version.is_some()
                    || obs.package_alias.is_some()
                    || !obs.features.is_empty()
                    || obs.default_features.is_some()
                {
                    wiring_issues.push(format!(
                        "{ws_root}/Cargo.toml [workspace.dependencies].{pkg_name} has unexpected source/alias/feature override ({obs:?})"
                    ));
                }
            }
        }

        // Verify generated crate `[package]` name and workspace inheritance flags.
        match wiring.crate_packages.get(member) {
            None => {
                wiring_issues.push(format!(
                    "{ws_root}/{member}/Cargo.toml is missing or unreadable [package] metadata"
                ));
            }
            Some(pkg) => {
                if pkg.name.as_deref() != Some(pkg_name.as_str()) {
                    wiring_issues.push(format!(
                        "{ws_root}/{member}/Cargo.toml [package].name '{:?}' != expected '{pkg_name}'",
                        pkg.name
                    ));
                }
                if pkg.version_workspace && !wiring.workspace_package.has_version {
                    wiring_issues.push(format!(
                        "{ws_root}/{member}/Cargo.toml inherits version.workspace=true but {ws_root}/Cargo.toml [workspace.package] lacks version"
                    ));
                }
                if pkg.edition_workspace && !wiring.workspace_package.has_edition {
                    wiring_issues.push(format!(
                        "{ws_root}/{member}/Cargo.toml inherits edition.workspace=true but {ws_root}/Cargo.toml [workspace.package] lacks edition"
                    ));
                }
                if pkg.rust_version_workspace && !wiring.workspace_package.has_rust_version {
                    wiring_issues.push(format!(
                        "{ws_root}/{member}/Cargo.toml inherits rust-version.workspace=true but {ws_root}/Cargo.toml [workspace.package] lacks rust-version"
                    ));
                }
                let required_msrv = manifest_opt
                    .map(|m| m.msrv.as_str())
                    .unwrap_or(locked.msrv.as_str());
                let effective_member_msrv = if pkg.rust_version_workspace {
                    wiring.workspace_package.rust_version.as_deref()
                } else {
                    pkg.rust_version.as_deref()
                };
                if let Some(effective_msrv) = effective_member_msrv {
                    match msrv_compatible(required_msrv, effective_msrv) {
                        Ok(true) => {}
                        Ok(false) => wiring_issues.push(format!(
                            "{ws_root}/{member}/Cargo.toml effective rust-version '{effective_msrv}' is lower than block '{}' required MSRV '{required_msrv}'",
                            locked.id
                        )),
                        Err(err) => wiring_issues.push(format!(
                            "{ws_root}/{member}/Cargo.toml effective rust-version '{effective_msrv}' could not be compared against MSRV '{required_msrv}': {err}"
                        )),
                    }
                }
                if pkg.license_workspace && !wiring.workspace_package.has_license {
                    wiring_issues.push(format!(
                        "{ws_root}/{member}/Cargo.toml inherits license.workspace=true but {ws_root}/Cargo.toml [workspace.package] lacks license"
                    ));
                }
            }
        }
    }

    // 2. Verify reused `shared-kernel-domain` wiring when `used_kernel_port == true`, OR pure
    //    zero-dep domain crate (no dependencies, build-dependencies, target build-dependencies,
    //    or dev-dependencies) when a local domain port was generated.
    if locked.used_kernel_port {
        if wiring.workspace_members.iter().any(|m| m == &domain_member)
            || wiring.workspace_dep_keys.contains_key(&domain_pkg)
        {
            wiring_issues.push(format!(
                "{ws_root}/Cargo.toml declares duplicate local domain crate '{domain_pkg}' while '{}' is locked to reuse shared-kernel-domain",
                locked.id
            ));
        }
        if !wiring.workspace_dep_keys.contains_key(CANONICAL_KERNEL_PKG) {
            wiring_issues.push(format!(
                "{ws_root}/Cargo.toml [workspace.dependencies] is missing reused '{CANONICAL_KERNEL_PKG}'"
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
                        "{ws_root}/Cargo.toml [workspace.dependencies].{CANONICAL_KERNEL_PKG} path '{:?}' does not resolve to '{CANONICAL_KERNEL_DIR}'",
                        obs.path
                    ));
                }
                if obs.git.is_some()
                    || obs.rev.is_some()
                    || obs.version.is_some()
                    || obs.package_alias.is_some()
                    || !obs.features.is_empty()
                {
                    wiring_issues.push(format!(
                        "{ws_root}/Cargo.toml [workspace.dependencies].{CANONICAL_KERNEL_PKG} has unexpected source/alias/feature override ({obs:?})"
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
                "{ws_root}/{domain_member}/Cargo.toml pure domain crate has unexpected dependencies: {:?}",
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
            "{ws_root}/{owner_path}/Cargo.toml has unexpected build-dependencies: {owner_build_edges:?}"
        ));
    }
    if let Some(port_pkg) = expected_port_pkg {
        let port_edges: Vec<_> = owner_edges
            .iter()
            .filter(|e| e.kind == CrateDepKind::Normal && e.key == port_pkg)
            .collect();
        if port_edges.len() != 1 {
            wiring_issues.push(format!(
                "{ws_root}/{owner_path}/Cargo.toml must declare exactly one dependency edge on '{port_pkg}' (found {})",
                port_edges.len()
            ));
        } else {
            let e = port_edges[0];
            if !e.workspace
                || e.target_cfg.is_some()
                || e.version.is_some()
                || e.git.is_some()
                || e.rev.is_some()
                || e.path.is_some()
                || e.package_alias.is_some()
                || !e.features.is_empty()
            {
                wiring_issues.push(format!(
                    "{ws_root}/{owner_path}/Cargo.toml port dependency '{port_pkg}' must inherit cleanly via `workspace = true` without overrides"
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
        if let Some(ref_pkg) = &manifest_ref_pkg {
            match wiring.workspace_dep_keys.get(ref_pkg) {
                None => {
                    wiring_issues.push(format!(
                        "{ws_root}/Cargo.toml [workspace.dependencies] is missing pinned package '{ref_pkg}'"
                    ));
                }
                Some(obs) => {
                    if obs.package_alias.is_some() {
                        wiring_issues.push(format!(
                            "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} has unexpected package alias '{:?}'",
                            obs.package_alias
                        ));
                    }
                    if obs.path.is_some() {
                        wiring_issues.push(format!(
                            "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} must not override pinned source with local path '{:?}'",
                            obs.path
                        ));
                    }
                    if !obs.features.is_empty() {
                        wiring_issues.push(format!(
                            "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} must not enable features workspace-wide ({:?})",
                            obs.features
                        ));
                    }
                    let expect_default_false = manifest_opt
                        .and_then(|m| m.reference.as_ref().map(|r| !r.default_features))
                        .unwrap_or(locked.reference_default_features == Some(false));
                    if expect_default_false && obs.default_features != Some(false) {
                        wiring_issues.push(format!(
                            "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} must explicitly set default-features = false"
                        ));
                    }
                    match locked.reference_source_kind.as_deref() {
                        Some("version") => {
                            let expected_ver = manifest_opt
                                .and_then(|m| {
                                    m.reference
                                        .as_ref()
                                        .map(|r| format!("={}", r.package_version))
                                })
                                .or_else(|| {
                                    locked.reference_version.as_deref().map(|v| format!("={v}"))
                                });
                            if obs.version != expected_ver {
                                wiring_issues.push(format!(
                                    "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} version '{:?}' != expected '{:?}'",
                                    obs.version, expected_ver
                                ));
                            }
                            if obs.git.is_some() || obs.rev.is_some() {
                                wiring_issues.push(format!(
                                    "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} declares git/rev while locked as version pin"
                                ));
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
                            if obs.git.as_deref() != Some(expected_git) {
                                wiring_issues.push(format!(
                                    "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} git '{:?}' != locked '{expected_git}'",
                                    obs.git
                                ));
                            }
                            if obs.rev.as_deref() != Some(expected_rev) {
                                wiring_issues.push(format!(
                                    "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} rev '{:?}' != expected '{expected_rev}'",
                                    obs.rev
                                ));
                            }
                            if obs.version.is_some() {
                                wiring_issues.push(format!(
                                    "{ws_root}/Cargo.toml [workspace.dependencies].{ref_pkg} declares version '{:?}' while locked as git-rev pin",
                                    obs.version
                                ));
                            }
                        }
                    }
                }
            }

            let matching_edges: Vec<_> = owner_edges
                .iter()
                .filter(|e| e.kind == CrateDepKind::Normal && e.key == *ref_pkg)
                .collect();
            if matching_edges.is_empty() {
                wiring_issues.push(format!(
                    "{ws_root}/{owner_path}/Cargo.toml is missing dependency edge on '{ref_pkg}'"
                ));
            } else {
                for edge in &matching_edges {
                    if !edge.workspace
                        || edge.version.is_some()
                        || edge.git.is_some()
                        || edge.rev.is_some()
                        || edge.path.is_some()
                        || edge.package_alias.is_some()
                    {
                        wiring_issues.push(format!(
                            "{ws_root}/{owner_path}/Cargo.toml edge '{ref_pkg}' must inherit strictly via `workspace = true` without direct source/alias overrides"
                        ));
                    }
                }

                let expected_normal: BTreeSet<String> = locked
                    .reference_features
                    .iter()
                    .filter(|f| !locked.target_gated_features.contains_key(*f))
                    .cloned()
                    .collect();
                let observed_normal: BTreeSet<String> = matching_edges
                    .iter()
                    .filter(|e| e.target_cfg.is_none())
                    .flat_map(|e| e.features.iter().cloned())
                    .collect();
                if observed_normal != expected_normal {
                    wiring_issues.push(format!(
                        "{ws_root}/{owner_path}/Cargo.toml normal features for '{ref_pkg}' ({observed_normal:?}) != locked ({expected_normal:?})"
                    ));
                }

                let mut expected_by_cfg: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
                for (feat, cfg) in &locked.target_gated_features {
                    expected_by_cfg
                        .entry(cfg.clone())
                        .or_default()
                        .insert(feat.clone());
                }
                let mut observed_by_cfg: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
                for edge in matching_edges.iter().filter(|e| e.target_cfg.is_some()) {
                    let cfg = edge.target_cfg.clone().unwrap();
                    observed_by_cfg
                        .entry(cfg)
                        .or_default()
                        .extend(edge.features.iter().cloned());
                }
                if observed_by_cfg != expected_by_cfg {
                    wiring_issues.push(format!(
                        "{ws_root}/{owner_path}/Cargo.toml target-gated features for '{ref_pkg}' ({observed_by_cfg:?}) != locked ({expected_by_cfg:?})"
                    ));
                }
            }

            // Reject non-owner normal/build/dev edges AND owner build/dev edges on `ref_pkg`
            // (a dev-dependency anywhere in the workspace can unify optional Cargo features during
            // `cargo test --workspace` and breaches single-owner isolation).
            let ref_pkg_norm = ref_pkg.replace('_', "-");
            for (member, edges) in &wiring.crate_dep_edges {
                let member_manifest = if member == "." {
                    format!("{ws_root}/Cargo.toml")
                } else {
                    format!("{ws_root}/{member}/Cargo.toml")
                };
                for edge in edges {
                    let resolved = resolve_verify_edge_crate_name(edge, wiring);
                    if resolved != ref_pkg_norm {
                        continue;
                    }
                    if member == &owner_path {
                        if edge.kind != CrateDepKind::Normal {
                            wiring_issues.push(format!(
                                "{member_manifest} must not declare {} edge on pinned reference crate '{ref_pkg}' (only normal single-owner edges are permitted)",
                                format_dep_edge(edge)
                            ));
                        }
                    } else {
                        wiring_issues.push(format!(
                            "non-owner crate {member_manifest} must not depend on single-owner reference crate '{ref_pkg}' via '{}'",
                            format_dep_edge(edge)
                        ));
                    }
                }
            }
        }
    } else if locked.mode == InstallMode::Copy
        && let Some(ref_pkg) = &manifest_ref_pkg
    {
        if wiring.workspace_dep_keys.contains_key(ref_pkg) {
            wiring_issues.push(format!(
                "{ws_root}/Cargo.toml [workspace.dependencies] still contains stale external dependency '{ref_pkg}' while block '{}' is locked in copy mode",
                locked.id
            ));
        }
        for edge in owner_edges
            .iter()
            .filter(|e| e.key == *ref_pkg || e.package_alias.as_deref() == Some(ref_pkg.as_str()))
        {
            wiring_issues.push(format!(
                "{ws_root}/{owner_path}/Cargo.toml still depends on external package '{ref_pkg}' via '{}' while block '{}' is locked in copy mode",
                format_dep_edge(edge),
                locked.id
            ));
        }
    }

    // 5. Detect any Cargo dependency cycle across `[dependencies]`, `[build-dependencies]`,
    //    `[target.<cfg>.dependencies]`, and `[target.<cfg>.build-dependencies]` across the
    //    workspace members and referenced local path crates (including `shared-kernel-domain`).
    verify_workspace_dependency_cycles(ws_root, wiring, wiring_issues);

    // 6. Verify exact `[owners.<owner_key>]` entry in `<ws>/dependency-owners.toml` with
    //    exact normalized managed `owns_external` (preserving all unrelated `[owners.*]` entries!).
    match wiring.owner_entries.get(&owner_key) {
        None => {
            wiring_issues.push(format!(
                "{ws_root}/dependency-owners.toml is missing [owners.{owner_key}]"
            ));
        }
        Some(owner) => {
            if owner.crate_path.as_deref() != Some(owner_path.as_str()) {
                wiring_issues.push(format!(
                    "{ws_root}/dependency-owners.toml [owners.{owner_key}].crate_path '{:?}' != expected '{owner_path}'",
                    owner.crate_path
                ));
            }
            if owner.package.as_deref() != Some(owner_pkg.as_str()) {
                wiring_issues.push(format!(
                    "{ws_root}/dependency-owners.toml [owners.{owner_key}].package '{:?}' != expected '{owner_pkg}'",
                    owner.package
                ));
            }
            if owner.block_id.as_deref() != Some(locked.id.as_str()) {
                wiring_issues.push(format!(
                    "{ws_root}/dependency-owners.toml [owners.{owner_key}].block_id '{:?}' != expected '{}'",
                    owner.block_id, locked.id
                ));
            }
            if owner.mode.as_deref() != Some(locked.mode.as_str()) {
                wiring_issues.push(format!(
                    "{ws_root}/dependency-owners.toml [owners.{owner_key}].mode '{:?}' != expected '{}'",
                    owner.mode,
                    locked.mode.as_str()
                ));
            }

            let mut expected_owns: BTreeSet<String> = manifest_opt
                .map(|m| m.wraps_external.iter().cloned().collect())
                .unwrap_or_default();
            if locked.mode == InstallMode::Reference
                && let Some(ref_pkg) = &manifest_ref_pkg
            {
                expected_owns.insert(ref_pkg.clone());
            }
            let observed_owns: BTreeSet<String> = owner.owns_external.iter().cloned().collect();
            if owner.owns_external.len() != observed_owns.len() || observed_owns != expected_owns {
                wiring_issues.push(format!(
                    "{ws_root}/dependency-owners.toml [owners.{owner_key}].owns_external ({:?}) != expected managed set ({:?})",
                    owner.owns_external, expected_owns
                ));
            }
        }
    }

    // 7. Verify workspace-level effective MSRV compatibility (even when generated crates do not
    //    inherit rust-version.workspace = true) and reuse normalized incompatible_external_owners
    //    detection across both physical shared owners and all workspace member edges!
    let required_msrv = manifest_opt
        .map(|m| m.msrv.as_str())
        .unwrap_or(locked.msrv.as_str());
    if let Some(ws_msrv) = wiring.workspace_package.rust_version.as_deref() {
        match msrv_compatible(required_msrv, ws_msrv) {
            Ok(true) => {}
            Ok(false) => wiring_issues.push(format!(
                "{ws_root}/Cargo.toml [workspace.package].rust-version '{ws_msrv}' is lower than block '{}' required MSRV '{required_msrv}'",
                locked.id
            )),
            Err(err) => wiring_issues.push(format!(
                "{ws_root}/Cargo.toml [workspace.package].rust-version '{ws_msrv}' could not be compared against MSRV '{required_msrv}': {err}"
            )),
        }
    }
    if let Some(manifest) = manifest_opt
        && !manifest.incompatible_external_owners.is_empty()
    {
        let local_view = workspace.scan_local_owners(Some(&locked.target))?;
        let mut reported: BTreeSet<(String, String)> = BTreeSet::new();
        for forbidden in &manifest.incompatible_external_owners {
            let forbidden_norm = forbidden.replace('_', "-");
            for existing in &local_view.owners {
                if existing.target == locked.target
                    && existing.slot != locked.slot
                    && existing
                        .owns_external
                        .iter()
                        .any(|e| e.replace('_', "-") == forbidden_norm)
                    && reported.insert((forbidden_norm.clone(), existing.crate_path.clone()))
                {
                    wiring_issues.push(format!(
                        "incompatible external owner: crate '{forbidden}' is owned by '{}' ({}) alongside installed block '{}'",
                        existing.crate_path, existing.package_name, locked.id
                    ));
                }
            }
            for (member, edges) in &wiring.crate_dep_edges {
                if member == &owner_path {
                    continue;
                }
                let member_dir = if member == "." {
                    ws_root.to_string()
                } else {
                    format!("{ws_root}/{member}")
                };
                for edge in edges {
                    let resolved = resolve_verify_edge_crate_name(edge, wiring);
                    if resolved == forbidden_norm
                        && reported.insert((forbidden_norm.clone(), member_dir.clone()))
                    {
                        wiring_issues.push(format!(
                            "incompatible external owner: '{member_dir}/Cargo.toml' depends on '{forbidden}' via '{}' alongside installed block '{}'",
                            format_dep_edge(edge),
                            locked.id
                        ));
                    }
                }
            }
        }
    }

    Ok(())
}

fn resolve_verify_edge_crate_name(
    edge: &CrateDepObserved,
    wiring: &WorkspaceWiringSnapshot,
) -> String {
    if let Some(alias) = edge.package_alias.as_deref() {
        return alias.replace('_', "-");
    }
    if edge.workspace
        && let Some(ws_dep) = wiring.workspace_dep_keys.get(&edge.key)
        && let Some(alias) = ws_dep.package_alias.as_deref()
    {
        return alias.replace('_', "-");
    }
    edge.key.replace('_', "-")
}

fn format_dep_edge(edge: &CrateDepObserved) -> String {
    match &edge.target_cfg {
        Some(cfg) => format!("target.'{cfg}'.{}:{}", edge.kind.as_str(), edge.key),
        None => format!("{}:{}", edge.kind.as_str(), edge.key),
    }
}

/// Checks the workspace + referenced local path crate graph for any directed cycle across
/// `dependencies` and `build-dependencies` (including all `[target.<cfg>.*]` sections),
/// matching Cargo's acyclic Normal+Build metadata invariant.
fn verify_workspace_dependency_cycles(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
    wiring_issues: &mut Vec<String>,
) {
    let mut pkg_by_dir: BTreeMap<String, String> = BTreeMap::new();
    let mut dir_by_pkg: BTreeMap<String, String> = BTreeMap::new();
    let mut raw_crates: Vec<(String, String, &[CrateDepObserved])> = Vec::new();

    for (member, pkg) in &wiring.crate_packages {
        if let Some(name) = pkg.name.as_deref()
            && let Some(norm_dir) = normalize_joined_rel_path(ws_root, member)
        {
            pkg_by_dir.insert(norm_dir.clone(), name.to_string());
            dir_by_pkg.insert(name.to_string(), norm_dir.clone());
            let edges = wiring
                .crate_dep_edges
                .get(member)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            raw_crates.push((norm_dir, name.to_string(), edges));
        }
    }
    for (norm_dir, local) in &wiring.path_dep_crates {
        if let Some(name) = local.package.name.as_deref() {
            pkg_by_dir.insert(norm_dir.clone(), name.to_string());
            dir_by_pkg.insert(name.to_string(), norm_dir.clone());
            raw_crates.push((norm_dir.clone(), name.to_string(), local.edges.as_slice()));
        }
    }

    let mut adj: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (src_dir, src_pkg, edges) in raw_crates {
        let entry = adj.entry(src_pkg).or_default();
        for edge in edges {
            if !matches!(edge.kind, CrateDepKind::Normal | CrateDepKind::Build) {
                continue;
            }
            let target_pkg = if let Some(rel) = edge.path.as_deref() {
                normalize_joined_rel_path(&src_dir, rel)
                    .and_then(|dir| pkg_by_dir.get(&dir).cloned())
            } else if edge.workspace {
                wiring.workspace_dep_keys.get(&edge.key).and_then(|obs| {
                    if let Some(rel) = obs.path.as_deref() {
                        normalize_joined_rel_path(ws_root, rel)
                            .and_then(|dir| pkg_by_dir.get(&dir).cloned())
                    } else if let Some(alias) = obs.package_alias.as_deref() {
                        dir_by_pkg.contains_key(alias).then(|| alias.to_string())
                    } else {
                        dir_by_pkg.contains_key(&edge.key).then(|| edge.key.clone())
                    }
                })
            } else {
                let candidate = edge.package_alias.as_deref().unwrap_or(edge.key.as_str());
                dir_by_pkg
                    .contains_key(candidate)
                    .then(|| candidate.to_string())
            };

            if let Some(dst_pkg) = target_pkg {
                entry.push((dst_pkg, format_dep_edge(edge)));
            }
        }
    }

    // 3-color DFS (0 = unvisited, 1 = on stack, 2 = visited) for deterministic cycle reporting.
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
            dfs(
                node,
                &adj,
                &mut state,
                &mut stack,
                &mut reported,
                wiring_issues,
            );
            stack.pop();
        }
    }
}
