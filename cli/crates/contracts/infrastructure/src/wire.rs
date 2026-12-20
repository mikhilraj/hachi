//! The stable public wire format, including existing defaults and omission rules.
use shared_serialization_infrastructure::serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
#[serde(rename_all = "lowercase")]
pub enum ContractMode {
    Workspace,
    Artifact,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ContractsPinManifest {
    pub schema_version: u32,
    #[serde(default = "default_mode")]
    pub mode: ContractMode,
    pub contract: Option<ContractPin>,
    #[serde(default)]
    pub policy: ContractPolicy,
    #[serde(default)]
    pub compatibility: ContractCompatibilityPin,
    #[serde(default)]
    pub fixtures: ContractFixturesPin,
    #[serde(default)]
    pub generated_files: BTreeMap<String, String>,
    #[serde(default)]
    pub upstream_artifacts: Vec<UpstreamArtifactPin>,
}

fn default_mode() -> ContractMode {
    ContractMode::Workspace
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ContractPin {
    pub id: String,
    #[serde(default)]
    pub repository: String,
    pub version: String,
    pub git_commit: String,
    pub bundle_url: String,
    pub bundle_sha256: String,
    pub manifest_sha256: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ContractPolicy {
    #[serde(default)]
    pub allow_downgrade: bool,
    #[serde(default)]
    pub require_major_migration_note: bool,
    /// Private governance note. It is never copied into the neutral lock.
    pub major_migration_note: Option<String>,
    pub min_supported_contract_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ContractCompatibilityPin {
    pub wire_protocol_version: Option<u32>,
    pub min_wire_protocol_version: Option<u32>,
    pub uniffi_api_version: Option<u32>,
    pub c_abi_version: Option<u32>,
    pub wasm_runtime_api_version: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ContractFixturesPin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default)]
    pub required_suites: Vec<String>,
    pub fixtures_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct UpstreamArtifactPin {
    pub id: String,
    pub producer_target: String,
    pub version: String,
    pub git_commit: String,
    pub contract_version: String,
    pub contract_bundle_sha256: String,
    pub bundle_url: String,
    pub bundle_sha256: String,
    pub manifest_sha256: String,
    pub seam: String,
    pub seam_api_version: u32,
    #[serde(default)]
    pub generated_files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct NeutralContractsLock {
    pub schema_version: u32,
    pub contract: ContractPin,
    #[serde(default)]
    pub compatibility: ContractCompatibilityPin,
    #[serde(default)]
    pub fixtures: ContractFixturesPin,
    #[serde(default)]
    pub generated_files: BTreeMap<String, String>,
    #[serde(default)]
    pub upstream_artifacts: Vec<UpstreamArtifactPin>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ContractBundleManifest {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub git_commit: String,
    pub seams: BundleSeams,
    #[serde(default)]
    pub host_only_surfaces_excluded: bool,
    #[serde(default)]
    pub surface_baseline_sha256: String,
    #[serde(default)]
    pub fixtures: Option<BundleFixturesIndex>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct BundleSeams {
    pub wire: WireSeamWindow,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct WireSeamWindow {
    pub current: u32,
    pub min_supported: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct BundleFixturesIndex {
    pub tree_sha256: String,
    #[serde(default)]
    pub suites: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct UpstreamArtifactManifest {
    pub schema_version: u32,
    pub id: String,
    pub producer_target: String,
    pub version: String,
    pub git_commit: String,
    pub contract_version: String,
    pub contract_bundle_sha256: String,
    pub seam: String,
    pub seam_api_version: u32,
    #[serde(default)]
    pub bindings: BTreeMap<String, String>,
    #[serde(default)]
    pub binaries: BTreeMap<String, BinaryAttestation>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct BinaryAttestation {
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub max_budget_bytes: Option<u64>,
    #[serde(default)]
    pub page_alignment_bytes: Option<u64>,
    #[serde(default)]
    pub debug_assertions: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct FixturesManifestFile {
    pub schema_version: u32,
    pub tree_sha256: String,
    pub fixtures: Vec<FixtureEntry>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct FixtureEntry {
    pub id: String,
    pub suite: String,
    pub applies_to_languages: Vec<String>,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ConformanceReceipt {
    pub schema_version: u32,
    pub contract_version: String,
    pub fixtures_sha256: String,
    pub language: String,
    pub suites: Vec<String>,
    pub results: Vec<FixtureResult>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct FixtureResult {
    pub id: String,
    pub fixture_sha256: String,
    pub passed: bool,
}

/// Canonical API surface snapshot used for bidirectional compatibility checking.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct SurfaceSnapshot {
    pub schema_version: u32,
    /// `"contracts" | "uniffi" | "c-abi" | "wasm-runtime"`
    pub surface_kind: String,
    pub version: String,
    pub seam_version: u32,
    #[serde(default)]
    pub min_seam_version: Option<u32>,
    #[serde(default = "default_true")]
    pub host_only_surfaces_excluded: bool,
    #[serde(default)]
    pub routes: BTreeMap<String, RouteSurface>,
    #[serde(default)]
    pub open_dtos: BTreeMap<String, OpenDtoSurface>,
    #[serde(default)]
    pub closed_records: BTreeMap<String, ClosedRecordSurface>,
    #[serde(default)]
    pub open_enums: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub closed_enums: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub route_rosters: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub error_codes: BTreeMap<String, ErrorCodeSurface>,
    #[serde(default)]
    pub functions: BTreeMap<String, String>,
    #[serde(default)]
    pub foreign_callbacks: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct RouteSurface {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub request_dto: Option<String>,
    #[serde(default)]
    pub response_dto: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct OpenDtoSurface {
    /// `"request" | "response" | "both"`
    pub role: String,
    pub fields: BTreeMap<String, FieldSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct FieldSurface {
    pub ty: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ClosedRecordSurface {
    /// Ordered fields — order and count are ABI-significant for closed records.
    pub fields: Vec<ClosedFieldSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ClosedFieldSurface {
    pub name: String,
    pub ty: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ErrorCodeSurface {
    pub http_status: Option<u16>,
    pub c_status: Option<String>,
    #[serde(default)]
    pub retired: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct ContractSummary {
    pub mode: ContractMode,
    pub pin_file: Option<String>,
    pub lock_file: Option<String>,
    pub contract_id: Option<String>,
    pub version: Option<String>,
    pub bundle_sha256: Option<String>,
    pub upstream_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct Finding {
    pub severity: &'static str,
    pub code: &'static str,
    pub direction: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct VerifyReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub contract_id: Option<String>,
    pub version: Option<String>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct CompatReport {
    pub ok: bool,
    pub surface_kind: String,
    pub baseline_version: String,
    pub current_version: String,
    pub classification: &'static str,
    pub breaking_count: usize,
    pub additive_count: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct DriftReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub checked_files: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct FixturesReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub expected_count: usize,
    pub passed_count: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub struct SyncReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub cache_dir: String,
    pub synced_dir: Option<String>,
    pub lock_written: bool,
}
