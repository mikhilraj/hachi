//! Verify locked files, catalog provenance, AND exact live Cargo/crate/owner dependency wiring.

use crate::install::verify_block_integrity;
use crate::ports::{CatalogStore, DigestPort, WorkspaceStore};
use blocks_domain::model::InstallMode;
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
        // 1. Catalog source & digest verification.
        let require_dist = require_cached_distribution
            && (locked.mode == InstallMode::Copy || !locked.used_kernel_port);
        let loaded_manifest = catalog.load_manifest(&locked.id);
        let manifest_ref_pkg = loaded_manifest
            .as_ref()
            .ok()
            .and_then(|m| m.reference.as_ref().map(|r| r.package_name.clone()));

        let (catalog_integrity_ok, catalog_note) = match loaded_manifest {
            Ok(manifest) => {
                match verify_block_integrity(catalog, digest, &manifest, require_dist) {
                    Ok(())
                        if manifest.provenance.distribution_tree_sha256
                            == locked.distribution_tree_sha256
                            && manifest.provenance.templates_tree_sha256
                                == locked.templates_tree_sha256 =>
                    {
                        (true, None)
                    }
                    Ok(()) => (
                        false,
                        Some(format!(
                            "catalog block '{}' digest changed (lock dist={}, catalog dist={})",
                            locked.id,
                            locked.distribution_tree_sha256,
                            manifest.provenance.distribution_tree_sha256
                        )),
                    ),
                    Err(err) => (false, Some(err.to_string())),
                }
            }
            Err(err) => (false, Some(err.to_string())),
        };

        // 2. Locked file hash verification.
        let mut file_reports = Vec::new();
        for f in &locked.files {
            match workspace.read_file(&f.path)? {
                None => {
                    missing_files += 1;
                    ok = false;
                    file_reports.push(VerifyFileReport {
                        path: f.path.clone(),
                        status: FileDriftStatus::Missing,
                        expected_sha256: f.base_sha256.clone(),
                        actual_sha256: None,
                    });
                }
                Some(content) => {
                    let actual = digest.sha256_hex(content.as_bytes());
                    if actual == f.base_sha256 {
                        clean_files += 1;
                        file_reports.push(VerifyFileReport {
                            path: f.path.clone(),
                            status: FileDriftStatus::Clean,
                            expected_sha256: f.base_sha256.clone(),
                            actual_sha256: Some(actual),
                        });
                    } else {
                        modified_files += 1;
                        file_reports.push(VerifyFileReport {
                            path: f.path.clone(),
                            status: FileDriftStatus::LocallyModified,
                            expected_sha256: f.base_sha256.clone(),
                            actual_sha256: Some(actual),
                        });
                    }
                }
            }
        }

        // 3. Strict live Cargo.toml (workspace + owning crate + target edges) & dependency-owners.toml verification!
        let mut wiring_issues = Vec::new();
        let wiring = workspace.inspect_workspace_wiring(&locked.workspace_root)?;
        for member in &locked.installed_members {
            if !wiring.workspace_members.iter().any(|m| m == member) {
                wiring_issues.push(format!(
                    "{}/Cargo.toml [workspace].members is missing '{member}'",
                    locked.workspace_root
                ));
            }
        }

        let expected_owner_path = if !locked.owner_crate_path.is_empty() {
            locked.owner_crate_path.clone()
        } else {
            locked
                .installed_members
                .last()
                .cloned()
                .unwrap_or_else(|| format!("crates/shared/{}/infrastructure", locked.slot))
        };
        let expected_owner_pkg = if !locked.owner_package.is_empty() {
            locked.owner_package.clone()
        } else {
            format!("shared-{}-infrastructure", locked.slot)
        };

        if locked.mode == InstallMode::Reference {
            if let Some(ref_pkg) = &locked.reference_package {
                match wiring.workspace_dep_keys.get(ref_pkg) {
                    None => {
                        wiring_issues.push(format!(
                            "{}/Cargo.toml [workspace.dependencies] is missing pinned package '{ref_pkg}'",
                            locked.workspace_root
                        ));
                    }
                    Some(obs) => {
                        if obs.package_alias.is_some() {
                            wiring_issues.push(format!(
                                "{}/Cargo.toml [workspace.dependencies].{ref_pkg} has unexpected package alias '{:?}'",
                                locked.workspace_root, obs.package_alias
                            ));
                        }
                        if obs.path.is_some() {
                            wiring_issues.push(format!(
                                "{}/Cargo.toml [workspace.dependencies].{ref_pkg} must not override pinned source with local path '{:?}'",
                                locked.workspace_root, obs.path
                            ));
                        }
                        if !obs.features.is_empty() {
                            wiring_issues.push(format!(
                                "{}/Cargo.toml [workspace.dependencies].{ref_pkg} must not enable features workspace-wide ({:?})",
                                locked.workspace_root, obs.features
                            ));
                        }
                        let expect_default_false = locked.reference_default_features == Some(false);
                        if expect_default_false && obs.default_features != Some(false) {
                            wiring_issues.push(format!(
                                "{}/Cargo.toml [workspace.dependencies].{ref_pkg} must explicitly set default-features = false",
                                locked.workspace_root
                            ));
                        }
                        match locked.reference_source_kind.as_deref() {
                            Some("version") => {
                                let expected_ver =
                                    locked.reference_version.as_deref().map(|v| format!("={v}"));
                                if obs.version != expected_ver {
                                    wiring_issues.push(format!(
                                        "{}/Cargo.toml [workspace.dependencies].{ref_pkg} version '{:?}' != locked '{:?}'",
                                        locked.workspace_root, obs.version, expected_ver
                                    ));
                                }
                                if obs.git.is_some() || obs.rev.is_some() {
                                    wiring_issues.push(format!(
                                        "{}/Cargo.toml [workspace.dependencies].{ref_pkg} declares git/rev while locked as version pin",
                                        locked.workspace_root
                                    ));
                                }
                            }
                            _ => {
                                let expected_git = locked
                                    .reference_git_url
                                    .as_deref()
                                    .unwrap_or(locked.repo.as_str());
                                if obs.git.as_deref() != Some(expected_git) {
                                    wiring_issues.push(format!(
                                        "{}/Cargo.toml [workspace.dependencies].{ref_pkg} git '{:?}' != locked '{expected_git}'",
                                        locked.workspace_root, obs.git
                                    ));
                                }
                                if obs.rev.as_deref() != Some(locked.rev.as_str()) {
                                    wiring_issues.push(format!(
                                        "{}/Cargo.toml [workspace.dependencies].{ref_pkg} rev '{:?}' != locked '{}'",
                                        locked.workspace_root, obs.rev, locked.rev
                                    ));
                                }
                                if obs.version.is_some() {
                                    wiring_issues.push(format!(
                                        "{}/Cargo.toml [workspace.dependencies].{ref_pkg} declares version '{:?}' while locked as git-rev pin",
                                        locked.workspace_root, obs.version
                                    ));
                                }
                            }
                        }
                    }
                }

                // Verify owning crate Cargo.toml dependency edges (normal + target-gated features).
                let crate_edges = wiring
                    .crate_dep_edges
                    .get(&expected_owner_path)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let matching_edges: Vec<_> =
                    crate_edges.iter().filter(|e| e.key == *ref_pkg).collect();

                if matching_edges.is_empty() {
                    wiring_issues.push(format!(
                        "{}/{expected_owner_path}/Cargo.toml is missing dependency edge on '{ref_pkg}'",
                        locked.workspace_root
                    ));
                } else {
                    for edge in &matching_edges {
                        if !edge.workspace
                            || edge.version.is_some()
                            || edge.git.is_some()
                            || edge.path.is_some()
                            || edge.package_alias.is_some()
                        {
                            wiring_issues.push(format!(
                                "{}/{expected_owner_path}/Cargo.toml edge '{ref_pkg}' must inherit strictly via `workspace = true` without direct source/alias overrides",
                                locked.workspace_root
                            ));
                        }
                    }

                    // Compare expected normal features vs observed normal features.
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
                            "{}/{expected_owner_path}/Cargo.toml normal features for '{ref_pkg}' ({observed_normal:?}) != locked ({expected_normal:?})",
                            locked.workspace_root
                        ));
                    }

                    // Compare expected target-gated features vs observed `[target.<cfg>.dependencies]`.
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
                            "{}/{expected_owner_path}/Cargo.toml target-gated features for '{ref_pkg}' ({observed_by_cfg:?}) != locked ({expected_by_cfg:?})",
                            locked.workspace_root
                        ));
                    }
                }
            }
        } else if locked.mode == InstallMode::Copy
            && let Some(ref_pkg) = &manifest_ref_pkg
        {
            // Ensure no stale leftover reference package remains in `[workspace.dependencies]`
            // or on the owning crate in copy mode.
            if wiring.workspace_dep_keys.contains_key(ref_pkg) {
                wiring_issues.push(format!(
                    "{}/Cargo.toml [workspace.dependencies] still contains stale external dependency '{ref_pkg}' while block '{}' is locked in copy mode",
                    locked.workspace_root, locked.id
                ));
            }
            let crate_edges = wiring
                .crate_dep_edges
                .get(&expected_owner_path)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if crate_edges.iter().any(|e| e.key == *ref_pkg) {
                wiring_issues.push(format!(
                    "{}/{expected_owner_path}/Cargo.toml still depends on external package '{ref_pkg}' while block '{}' is locked in copy mode",
                    locked.workspace_root, locked.id
                ));
            }
        }

        // Verify exact `[owners.<owner_key>]` entry in `<ws>/dependency-owners.toml`.
        match wiring.owner_entries.get(&locked.owner_key) {
            None => {
                wiring_issues.push(format!(
                    "{}/dependency-owners.toml is missing [owners.{}]",
                    locked.workspace_root, locked.owner_key
                ));
            }
            Some(owner) => {
                if owner.crate_path.as_deref() != Some(expected_owner_path.as_str()) {
                    wiring_issues.push(format!(
                        "{}/dependency-owners.toml [owners.{}].crate_path '{:?}' != expected '{expected_owner_path}'",
                        locked.workspace_root, locked.owner_key, owner.crate_path
                    ));
                }
                if owner.package.as_deref() != Some(expected_owner_pkg.as_str()) {
                    wiring_issues.push(format!(
                        "{}/dependency-owners.toml [owners.{}].package '{:?}' != expected '{expected_owner_pkg}'",
                        locked.workspace_root, locked.owner_key, owner.package
                    ));
                }
                if owner.block_id.as_deref() != Some(locked.id.as_str()) {
                    wiring_issues.push(format!(
                        "{}/dependency-owners.toml [owners.{}].block_id does not match '{}'",
                        locked.workspace_root, locked.owner_key, locked.id
                    ));
                }
                if owner.mode.as_deref() != Some(locked.mode.as_str()) {
                    wiring_issues.push(format!(
                        "{}/dependency-owners.toml [owners.{}].mode does not match '{}'",
                        locked.workspace_root,
                        locked.owner_key,
                        locked.mode.as_str()
                    ));
                }
                if locked.mode == InstallMode::Reference
                    && let Some(ref_pkg) = &locked.reference_package
                    && !owner.owns_external.iter().any(|e| e == ref_pkg)
                {
                    wiring_issues.push(format!(
                        "{}/dependency-owners.toml [owners.{}].owns_external is missing '{ref_pkg}'",
                        locked.workspace_root, locked.owner_key
                    ));
                }
                if locked.mode == InstallMode::Copy
                    && let Some(ref_pkg) = &manifest_ref_pkg
                    && owner.owns_external.iter().any(|e| e == ref_pkg)
                {
                    wiring_issues.push(format!(
                        "{}/dependency-owners.toml [owners.{}].owns_external still lists external package '{ref_pkg}' while locked in copy mode",
                        locked.workspace_root, locked.owner_key
                    ));
                }
            }
        }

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
