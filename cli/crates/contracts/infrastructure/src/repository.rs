//! Local repository, codec and generated-file adapters.
use crate::{archive, publish, wire::*};
use contracts_application::{BundleRef, CONTRACT_MANIFEST, Repository, UPSTREAM_MANIFEST};
use contracts_domain::{
    self as domain, CONTRACTS_PIN, NEUTRAL_CACHE_DIR, NEUTRAL_LOCK_FILE, drift::Observation,
};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::{Dir, component_problem};
use shared_serialization_infrastructure::{serde::de::DeserializeOwned, serde_json, toml};
use shared_stack_infrastructure::pin::{discover_repo_root, open_config_dir};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(crate) struct Local(PathBuf);
impl Local {
    pub(crate) fn open(repo_dir: &Path) -> Result<Self> {
        discover_repo_root(repo_dir).map(Self)
    }

    fn inputs(&self) -> Result<ContractInputs> {
        let root = Dir::open(&self.0)?;
        let pin = if let Some((config, dir)) = open_config_dir(&root)?
            && let Some(file) = optional_file(&dir, CONTRACTS_PIN)?
        {
            let name = format!("{config}/{CONTRACTS_PIN}");
            let text = std::io::read_to_string(file).map_err(|e| HachiError::io(&name, e))?;
            let pin = toml::from_str(&text)
                .map_err(|e| HachiError::InvalidManifest(format!("{name}: {e}")))?;
            Some((name, pin))
        } else {
            None
        };
        Ok(ContractInputs {
            pin,
            lock: optional_file(&root, NEUTRAL_LOCK_FILE)?,
        })
    }
}
pub(crate) fn json<T: DeserializeOwned>(path: &Path, label: &str) -> Result<T> {
    let text = fs::read_to_string(path).map_err(|e| HachiError::io(path, e))?;
    serde_json::from_str(&text).map_err(|e| HachiError::InvalidManifest(format!("{label}: {e}")))
}

struct ContractInputs {
    pin: Option<(String, ContractsPinManifest)>,
    lock: Option<fs::File>,
}

fn optional_file(dir: &Dir, name: &str) -> Result<Option<fs::File>> {
    if !dir.require_file_if_present(name)? {
        return Ok(None);
    }
    let (file, _) = dir
        .open_file(name)?
        .ok_or_else(|| HachiError::NotFound(dir.path().join(name).display().to_string()))?;
    Ok(Some(file))
}

fn load_lock_file(file: fs::File) -> Result<NeutralContractsLock> {
    let text = std::io::read_to_string(file).map_err(|e| HachiError::io(NEUTRAL_LOCK_FILE, e))?;
    serde_json::from_str(&text)
        .map_err(|e| HachiError::InvalidManifest(format!("{NEUTRAL_LOCK_FILE}: {e}")))
}

/// Inspect a repository's contract mode and pin summary without network I/O.
pub fn summarize_repo_contracts(repo_dir: &Path) -> Result<ContractSummary> {
    let ContractInputs { pin, lock } = Local::open(repo_dir)?.inputs()?;
    let lock_rel = lock.as_ref().map(|_| NEUTRAL_LOCK_FILE.to_owned());
    if let Some((name, pin)) = pin {
        let mode = domain::ContractMode::resolve(Some(pin.mode.into()), lock.is_some())
            .map_err(|message| HachiError::InvalidManifest(message.into()))?;
        return Ok(ContractSummary {
            mode: mode.into(),
            pin_file: Some(name),
            lock_file: lock_rel,
            contract_id: pin.contract.as_ref().map(|c| c.id.clone()),
            version: pin.contract.as_ref().map(|c| c.version.clone()),
            bundle_sha256: pin.contract.as_ref().map(|c| c.bundle_sha256.clone()),
            upstream_count: pin.upstream_artifacts.len(),
        });
    }
    if let Some(file) = lock {
        let lock = load_lock_file(file)?;
        return Ok(ContractSummary {
            mode: ContractMode::Artifact,
            pin_file: None,
            lock_file: lock_rel,
            contract_id: Some(lock.contract.id),
            version: Some(lock.contract.version),
            bundle_sha256: Some(lock.contract.bundle_sha256),
            upstream_count: lock.upstream_artifacts.len(),
        });
    }
    Ok(ContractSummary {
        mode: ContractMode::Workspace,
        pin_file: None,
        lock_file: None,
        contract_id: None,
        version: None,
        bundle_sha256: None,
        upstream_count: 0,
    })
}

impl Repository for Local {
    fn root(&self) -> &Path {
        &self.0
    }
    fn valid_component(&self, name: &str) -> bool {
        component_problem(name).is_none()
    }
    fn pins(
        &self,
    ) -> Result<(
        Option<domain::ContractsPinManifest>,
        Option<domain::NeutralContractsLock>,
    )> {
        let ContractInputs { pin, lock } = self.inputs()?;
        let lock = lock.map(load_lock_file).transpose()?;
        Ok((pin.map(|(_, pin)| pin.into()), lock.map(Into::into)))
    }
    fn extract(&self, bundle: BundleRef<'_>, offline: bool, strict_pin: bool) -> Result<PathBuf> {
        archive::ensure_bundle_extracted(bundle, offline, strict_pin)
    }
    fn contract(&self, dir: &Path) -> Result<domain::ContractBundleManifest> {
        let name = CONTRACT_MANIFEST;
        json::<ContractBundleManifest>(&dir.join(name), name).map(Into::into)
    }
    fn upstream(&self, dir: &Path) -> Result<domain::UpstreamArtifactManifest> {
        let name = UPSTREAM_MANIFEST;
        json::<UpstreamArtifactManifest>(&dir.join(name), name).map(Into::into)
    }
    fn digest(&self, path: &Path) -> Result<String> {
        archive::sha256_file(path)
    }
    fn publish(
        &self,
        sources: &[(&Path, PathBuf)],
        lock: Option<domain::NeutralContractsLock>,
    ) -> Result<()> {
        let lock_json = lock
            .map(|lock| {
                serde_json::to_string_pretty(&NeutralContractsLock::from(lock))
                    .map(|text| text + "\n")
                    .map_err(|e| HachiError::InvalidManifest(e.to_string()))
            })
            .transpose()?;
        publish::publish_sync(&self.0, sources, lock_json.as_deref())
    }
    fn canonical_root(&self) -> Result<PathBuf> {
        self.0
            .canonicalize()
            .map_err(|e| HachiError::io(&self.0, e))
    }
    fn observe(&self, root: &Path, file: &Path) -> Result<Observation> {
        let local_abs = root.join(file);
        if !local_abs.is_file() {
            return Ok(Observation::Missing);
        }
        if !local_abs.canonicalize().is_ok_and(|path| {
            path.starts_with(root) && !path.starts_with(root.join(NEUTRAL_CACHE_DIR))
        }) {
            return Ok(Observation::OutsideRepository);
        }
        match self.digest(&local_abs) {
            Ok(value) => Ok(Observation::Digest(value)),
            Err(HachiError::Cancelled) => Err(HachiError::Cancelled),
            Err(e) => Ok(Observation::Unreadable(e.to_string())),
        }
    }
    fn fixtures(&self, dir: &Path) -> Result<domain::FixturesManifestFile> {
        json::<FixturesManifestFile>(
            &dir.join("fixtures").join("manifest.json"),
            "fixtures/manifest.json",
        )
        .map(Into::into)
    }
    fn receipt(&self, path: &Path) -> Result<domain::ConformanceReceipt> {
        json::<ConformanceReceipt>(path, &path.display().to_string()).map(Into::into)
    }
}
