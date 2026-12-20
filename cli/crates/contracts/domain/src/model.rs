//! Typed contract inputs and decisions shared by the use cases.
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractMode {
    Workspace,
    Artifact,
}

#[derive(Debug, Clone)]
pub struct ContractsPinManifest {
    pub schema_version: u32,
    pub mode: ContractMode,
    pub contract: Option<ContractPin>,
    pub policy: ContractPolicy,
    pub compatibility: ContractCompatibilityPin,
    pub fixtures: ContractFixturesPin,
    pub generated_files: BTreeMap<String, String>,
    pub upstream_artifacts: Vec<UpstreamArtifactPin>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractPin {
    pub id: String,
    pub repository: String,
    pub version: String,
    pub git_commit: String,
    pub bundle_url: String,
    pub bundle_sha256: String,
    pub manifest_sha256: String,
}

#[derive(Debug, Clone, Default)]
pub struct ContractPolicy {
    pub allow_downgrade: bool,
    pub require_major_migration_note: bool,
    /// Private governance note. It is never copied into the neutral lock.
    pub major_migration_note: Option<String>,
    pub min_supported_contract_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContractCompatibilityPin {
    pub wire_protocol_version: Option<u32>,
    pub min_wire_protocol_version: Option<u32>,
    pub uniffi_api_version: Option<u32>,
    pub c_abi_version: Option<u32>,
    pub wasm_runtime_api_version: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContractFixturesPin {
    pub language: Option<String>,
    pub required_suites: Vec<String>,
    pub fixtures_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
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
    pub generated_files: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct NeutralContractsLock {
    pub schema_version: u32,
    pub contract: ContractPin,
    pub compatibility: ContractCompatibilityPin,
    pub fixtures: ContractFixturesPin,
    pub generated_files: BTreeMap<String, String>,
    pub upstream_artifacts: Vec<UpstreamArtifactPin>,
}

#[derive(Debug, Clone)]
pub struct ContractBundleManifest {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub git_commit: String,
    pub seams: BundleSeams,
    pub host_only_surfaces_excluded: bool,
    pub surface_baseline_sha256: String,
    pub fixtures: Option<BundleFixturesIndex>,
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct BundleSeams {
    pub wire: WireSeamWindow,
}

#[derive(Debug, Clone)]
pub struct WireSeamWindow {
    pub current: u32,
    pub min_supported: u32,
}

#[derive(Debug, Clone)]
pub struct BundleFixturesIndex {
    pub tree_sha256: String,
    pub suites: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone)]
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
    pub bindings: BTreeMap<String, String>,
    pub binaries: BTreeMap<String, BinaryAttestation>,
}

#[derive(Debug, Clone)]
pub struct BinaryAttestation {
    pub sha256: String,
    pub size_bytes: u64,
    pub max_budget_bytes: Option<u64>,
    pub page_alignment_bytes: Option<u64>,
    pub debug_assertions: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct FixturesManifestFile {
    pub schema_version: u32,
    pub tree_sha256: String,
    pub fixtures: Vec<FixtureEntry>,
}

#[derive(Debug, Clone)]
pub struct FixtureEntry {
    pub id: String,
    pub suite: String,
    pub applies_to_languages: Vec<String>,
    pub sha256: String,
}

#[derive(Debug, Clone)]
pub struct ConformanceReceipt {
    pub schema_version: u32,
    pub contract_version: String,
    pub fixtures_sha256: String,
    pub language: String,
    pub suites: Vec<String>,
    pub results: Vec<FixtureResult>,
}

#[derive(Debug, Clone)]
pub struct FixtureResult {
    pub id: String,
    pub fixture_sha256: String,
    pub passed: bool,
}

/// Canonical API surface snapshot used for bidirectional compatibility checking.
#[derive(Debug, Clone)]
pub struct SurfaceSnapshot {
    pub schema_version: u32,
    /// `"contracts" | "uniffi" | "c-abi" | "wasm-runtime"`
    pub surface_kind: String,
    pub version: String,
    pub seam_version: u32,
    pub min_seam_version: Option<u32>,
    pub host_only_surfaces_excluded: bool,
    pub routes: BTreeMap<String, RouteSurface>,
    pub open_dtos: BTreeMap<String, OpenDtoSurface>,
    pub closed_records: BTreeMap<String, ClosedRecordSurface>,
    pub open_enums: BTreeMap<String, Vec<String>>,
    pub closed_enums: BTreeMap<String, Vec<String>>,
    pub route_rosters: BTreeMap<String, Vec<String>>,
    pub error_codes: BTreeMap<String, ErrorCodeSurface>,
    pub functions: BTreeMap<String, String>,
    pub foreign_callbacks: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteSurface {
    pub method: String,
    pub path: String,
    pub request_dto: Option<String>,
    pub response_dto: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDtoSurface {
    /// `"request" | "response" | "both"`
    pub role: String,
    pub fields: BTreeMap<String, FieldSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldSurface {
    pub ty: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedRecordSurface {
    /// Ordered fields — order and count are ABI-significant for closed records.
    pub fields: Vec<ClosedFieldSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedFieldSurface {
    pub name: String,
    pub ty: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorCodeSurface {
    pub http_status: Option<u16>,
    pub c_status: Option<String>,
    pub retired: bool,
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub severity: &'static str,
    pub code: &'static str,
    pub direction: &'static str,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct VerifyReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub contract_id: Option<String>,
    pub version: Option<String>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone)]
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

#[derive(Debug, Clone)]
pub struct DriftReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub checked_files: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone)]
pub struct FixturesReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub expected_count: usize,
    pub passed_count: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone)]
pub struct SyncReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub cache_dir: String,
    pub synced_dir: Option<String>,
    pub lock_written: bool,
}
