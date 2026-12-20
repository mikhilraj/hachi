//! Hexagonal output ports implemented by `blocks-infrastructure`.

use blocks_domain::model::{BlockManifest, BlocksLock, CatalogSnapshot, WorkspaceLocalView};
use shared_kernel_domain::error::Result;
use std::collections::BTreeMap;

/// Workspace-level `[workspace.dependencies]` upsert specification (non-destructive).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceDepSpec {
    /// Intra-workspace member crate (`path = "crates/shared/..."`).
    LocalPath { name: String, rel_path: String },
    /// Pinned external package with `default-features = false` (common version/git pin only;
    /// feature flags are NEVER enabled workspace-wide).
    ExternalPinned {
        name: String,
        version: Option<String>,
        git: Option<String>,
        rev: Option<String>,
        default_features: bool,
    },
}

/// Owning crate dependency edge specification (enables features ONLY on this edge).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CrateDepEdgeSpec {
    pub workspace_key: String,
    pub features: Vec<String>,
    /// Optional Cargo target cfg (e.g. `"cfg(unix)"`) for target-gated features.
    pub target_cfg: Option<String>,
}

/// Non-destructive merge specification for `<ws>/dependency-owners.toml`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnerEntrySpec {
    pub owner_key: String,
    pub crate_path: String,
    pub package_name: String,
    pub block_id: String,
    pub mode: String,
    pub owns_external: Vec<String>,
    pub notice_sha256: Option<String>,
}

/// Which `[workspace.package]` fields the consumer workspace actually defines for inheritance.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WorkspacePackageFields {
    pub has_version: bool,
    pub has_edition: bool,
    pub has_rust_version: bool,
    pub has_license: bool,
}

/// Observed `[package]` metadata and workspace inheritance flags on one workspace member crate.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CratePackageObserved {
    pub name: Option<String>,
    pub version_workspace: bool,
    pub edition_workspace: bool,
    pub rust_version_workspace: bool,
    pub license_workspace: bool,
}

/// Cargo dependency section kind observed in a crate `Cargo.toml`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub enum CrateDepKind {
    #[default]
    Normal,
    Build,
    Dev,
}

impl CrateDepKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "dependencies",
            Self::Build => "build-dependencies",
            Self::Dev => "dev-dependencies",
        }
    }
}

/// Observed `[package]` and dependency edges for a local path crate referenced outside
/// `[workspace].members` (e.g. `contracts/crates/shared/kernel/domain`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalCrateObserved {
    pub package: CratePackageObserved,
    pub edges: Vec<CrateDepObserved>,
}

/// Observed manifest metadata for canonical `contracts/crates/shared/kernel/domain/Cargo.toml`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct KernelManifestObserved {
    pub package_name: Option<String>,
    pub lib_path: Option<String>,
    pub has_build_deps: bool,
    pub build_dep_labels: Vec<String>,
    pub parse_error: Option<String>,
}

/// Observed live Cargo & owner wiring for one installed block (used by `verify` and install).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceWiringSnapshot {
    pub workspace_members: Vec<String>,
    pub workspace_package: WorkspacePackageFields,
    pub workspace_dep_keys: BTreeMap<String, WorkspaceDepObserved>,
    pub crate_packages: BTreeMap<String, CratePackageObserved>,
    pub crate_dep_edges: BTreeMap<String, Vec<CrateDepObserved>>,
    pub path_dep_crates: BTreeMap<String, LocalCrateObserved>,
    pub malformed_manifests: Vec<String>,
    pub owner_entries: BTreeMap<String, OwnerEntryObserved>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CrateDepObserved {
    pub key: String,
    pub kind: CrateDepKind,
    pub workspace: bool,
    pub version: Option<String>,
    pub git: Option<String>,
    pub rev: Option<String>,
    pub path: Option<String>,
    pub package_alias: Option<String>,
    pub features: Vec<String>,
    pub target_cfg: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceDepObserved {
    pub version: Option<String>,
    pub git: Option<String>,
    pub rev: Option<String>,
    pub path: Option<String>,
    pub package_alias: Option<String>,
    pub default_features: Option<bool>,
    pub features: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OwnerEntryObserved {
    pub crate_path: Option<String>,
    pub package: Option<String>,
    pub block_id: Option<String>,
    pub mode: Option<String>,
    pub owns_external: Vec<String>,
}

/// Read-only access to the immutable catalog index, on-demand manifests, and verified sources.
pub trait CatalogStore {
    fn load_index(&self) -> Result<CatalogSnapshot>;
    fn load_manifest(&self, id: &str) -> Result<BlockManifest>;
    fn read_template_file(&self, block: &BlockManifest, rel_path: &str) -> Result<Vec<u8>>;
    fn has_distribution_bundle(&self, block: &BlockManifest) -> Result<bool>;
    fn read_distribution_file(&self, block: &BlockManifest, rel_path: &str) -> Result<Vec<u8>>;
}

/// Read-only inspection and non-destructive TOML rendering for consumer workspaces.
///
/// NOTE: File writes NEVER happen through this port. All mutations flow through
/// `hachi.change_plan/v1` and Hachi's single transactional `hachi_apply_plan` journal.
pub trait WorkspaceStore {
    fn read_file(&self, rel_path: &str) -> Result<Option<String>>;
    fn read_lock(&self) -> Result<BlocksLock>;
    fn render_lock(&self, lock: &BlocksLock) -> Result<String>;
    fn scan_local_owners(&self, target: Option<&str>) -> Result<WorkspaceLocalView>;
    fn patch_cargo_workspace_non_destructive(
        &self,
        cargo_toml: &str,
        members: &[String],
        workspace_deps: &[WorkspaceDepSpec],
    ) -> Result<String>;
    fn render_or_patch_crate_cargo_toml(
        &self,
        existing_cargo_toml: Option<&str>,
        package_name: &str,
        lib_name: &str,
        ws_package: &WorkspacePackageFields,
        fallback_msrv: &str,
        edges: &[CrateDepEdgeSpec],
    ) -> Result<String>;
    fn patch_dependency_owners_non_destructive(
        &self,
        owners_toml: Option<&str>,
        entries: &[OwnerEntrySpec],
    ) -> Result<String>;
    fn inspect_workspace_wiring(&self, workspace_root: &str) -> Result<WorkspaceWiringSnapshot>;
    fn inspect_canonical_kernel_manifest(&self) -> Result<Option<KernelManifestObserved>>;
}

/// Cryptographic SHA-256 hashing port.
pub trait DigestPort {
    fn sha256_hex(&self, bytes: &[u8]) -> String;
}
