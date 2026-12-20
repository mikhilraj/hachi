//! Verify locked files, catalog provenance, AND actual Cargo/owner dependency wiring.

use crate::install::verify_block_integrity;
use crate::ports::{CatalogStore, DigestPort, WorkspaceStore};
use blocks_domain::model::InstallMode;
use shared_kernel_domain::error::Result;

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

/// Verify locked files, catalog bundle digests, actual `Cargo.toml` workspace/crate wiring,
/// and `dependency-owners.toml` ownership alignment.
pub fn verify_workspace(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    digest: &impl DigestPort,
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
        let require_dist = locked.mode == InstallMode::Copy || !locked.used_kernel_port;
        let (catalog_integrity_ok, catalog_note) = match catalog.load_manifest(&locked.id) {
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

        // 3. Actual Cargo.toml + dependency-owners.toml wiring verification!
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

        if locked.mode == InstallMode::Reference
            && let Some(ref_pkg) = &locked.reference_package
        {
            match wiring.workspace_dep_keys.get(ref_pkg) {
                None => {
                    wiring_issues.push(format!(
                        "{}/Cargo.toml [workspace.dependencies] is missing pinned package '{ref_pkg}'",
                        locked.workspace_root
                    ));
                }
                Some(obs) => {
                    if obs.default_features == Some(true) {
                        wiring_issues.push(format!(
                            "{}/Cargo.toml [workspace.dependencies].{ref_pkg} must keep default-features = false",
                            locked.workspace_root
                        ));
                    }
                    if let Some(obs_rev) = &obs.rev
                        && obs_rev != &locked.rev
                    {
                        wiring_issues.push(format!(
                            "{}/Cargo.toml [workspace.dependencies].{ref_pkg} rev '{obs_rev}' != locked rev '{}'",
                            locked.workspace_root, locked.rev
                        ));
                    }
                }
            }
        }

        match wiring.owner_entries.get(&locked.owner_key) {
            None => {
                wiring_issues.push(format!(
                    "{}/dependency-owners.toml is missing [owners.{}]",
                    locked.workspace_root, locked.owner_key
                ));
            }
            Some(owner) => {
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
