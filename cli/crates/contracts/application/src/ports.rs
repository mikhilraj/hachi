//! Application ports. Only verified bundles are handed to publication and conformance.
use contracts_domain::*;
use shared_kernel_domain::error::Result;
use std::path::{Path, PathBuf};

pub const CONTRACT_MANIFEST: &str = "contract-manifest.json";
pub const UPSTREAM_MANIFEST: &str = "upstream-artifact-manifest.json";

pub struct BundleRef<'a> {
    pub id: &'a str,
    pub version: &'a str,
    pub url: &'a str,
    pub expected_bundle_sha256: &'a str,
    pub expected_manifest_sha256: &'a str,
    pub manifest_name: &'a str,
}

pub trait Repository {
    fn root(&self) -> &Path;
    fn pins(&self) -> Result<(Option<ContractsPinManifest>, Option<NeutralContractsLock>)>;
    fn valid_component(&self, name: &str) -> bool;
    fn extract(&self, bundle: BundleRef<'_>, offline: bool, strict_pin: bool) -> Result<PathBuf>;
    fn contract(&self, dir: &Path) -> Result<ContractBundleManifest>;
    fn upstream(&self, dir: &Path) -> Result<UpstreamArtifactManifest>;
    fn digest(&self, file: &Path) -> Result<String>;
    fn publish(
        &self,
        sources: &[(&Path, PathBuf)],
        lock: Option<NeutralContractsLock>,
    ) -> Result<()>;
    fn canonical_root(&self) -> Result<PathBuf>;
    fn observe(&self, root: &Path, file: &Path) -> Result<drift::Observation>;
    fn fixtures(&self, dir: &Path) -> Result<FixturesManifestFile>;
    fn receipt(&self, path: &Path) -> Result<ConformanceReceipt>;
}
