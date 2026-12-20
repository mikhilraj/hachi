//! Move parsed DTOs into the domain. Only decisions and neutral lock fields
//! return to the wire format. No round trips through a generic JSON value.
use crate::wire::*;
use contracts_domain as domain;
use std::collections::BTreeMap;

fn values<T, U: From<T>>(items: BTreeMap<String, T>) -> BTreeMap<String, U> {
    items
        .into_iter()
        .map(|(key, value)| (key, value.into()))
        .collect()
}

impl From<ContractMode> for domain::ContractMode {
    fn from(mode: ContractMode) -> Self {
        match mode {
            ContractMode::Workspace => Self::Workspace,
            ContractMode::Artifact => Self::Artifact,
        }
    }
}

impl From<domain::ContractMode> for ContractMode {
    fn from(mode: domain::ContractMode) -> Self {
        match mode {
            domain::ContractMode::Workspace => Self::Workspace,
            domain::ContractMode::Artifact => Self::Artifact,
        }
    }
}

impl From<ContractsPinManifest> for domain::ContractsPinManifest {
    fn from(value: ContractsPinManifest) -> Self {
        Self {
            schema_version: value.schema_version,
            mode: value.mode.into(),
            contract: value.contract.map(Into::into),
            policy: value.policy.into(),
            compatibility: value.compatibility.into(),
            fixtures: value.fixtures.into(),
            generated_files: value.generated_files,
            upstream_artifacts: value
                .upstream_artifacts
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

impl From<ContractPin> for domain::ContractPin {
    fn from(value: ContractPin) -> Self {
        Self {
            id: value.id,
            repository: value.repository,
            version: value.version,
            git_commit: value.git_commit,
            bundle_url: value.bundle_url,
            bundle_sha256: value.bundle_sha256,
            manifest_sha256: value.manifest_sha256,
        }
    }
}

impl From<domain::ContractPin> for ContractPin {
    fn from(value: domain::ContractPin) -> Self {
        Self {
            id: value.id,
            repository: value.repository,
            version: value.version,
            git_commit: value.git_commit,
            bundle_url: value.bundle_url,
            bundle_sha256: value.bundle_sha256,
            manifest_sha256: value.manifest_sha256,
        }
    }
}

impl From<ContractPolicy> for domain::ContractPolicy {
    fn from(value: ContractPolicy) -> Self {
        Self {
            allow_downgrade: value.allow_downgrade,
            require_major_migration_note: value.require_major_migration_note,
            major_migration_note: value.major_migration_note,
            min_supported_contract_version: value.min_supported_contract_version,
        }
    }
}

impl From<ContractCompatibilityPin> for domain::ContractCompatibilityPin {
    fn from(value: ContractCompatibilityPin) -> Self {
        Self {
            wire_protocol_version: value.wire_protocol_version,
            min_wire_protocol_version: value.min_wire_protocol_version,
            uniffi_api_version: value.uniffi_api_version,
            c_abi_version: value.c_abi_version,
            wasm_runtime_api_version: value.wasm_runtime_api_version,
        }
    }
}

impl From<domain::ContractCompatibilityPin> for ContractCompatibilityPin {
    fn from(value: domain::ContractCompatibilityPin) -> Self {
        Self {
            wire_protocol_version: value.wire_protocol_version,
            min_wire_protocol_version: value.min_wire_protocol_version,
            uniffi_api_version: value.uniffi_api_version,
            c_abi_version: value.c_abi_version,
            wasm_runtime_api_version: value.wasm_runtime_api_version,
        }
    }
}

impl From<ContractFixturesPin> for domain::ContractFixturesPin {
    fn from(value: ContractFixturesPin) -> Self {
        Self {
            language: value.language,
            required_suites: value.required_suites,
            fixtures_sha256: value.fixtures_sha256,
        }
    }
}

impl From<domain::ContractFixturesPin> for ContractFixturesPin {
    fn from(value: domain::ContractFixturesPin) -> Self {
        Self {
            language: value.language,
            required_suites: value.required_suites,
            fixtures_sha256: value.fixtures_sha256,
        }
    }
}

impl From<UpstreamArtifactPin> for domain::UpstreamArtifactPin {
    fn from(value: UpstreamArtifactPin) -> Self {
        Self {
            id: value.id,
            producer_target: value.producer_target,
            version: value.version,
            git_commit: value.git_commit,
            contract_version: value.contract_version,
            contract_bundle_sha256: value.contract_bundle_sha256,
            bundle_url: value.bundle_url,
            bundle_sha256: value.bundle_sha256,
            manifest_sha256: value.manifest_sha256,
            seam: value.seam,
            seam_api_version: value.seam_api_version,
            generated_files: value.generated_files,
        }
    }
}

impl From<domain::UpstreamArtifactPin> for UpstreamArtifactPin {
    fn from(value: domain::UpstreamArtifactPin) -> Self {
        Self {
            id: value.id,
            producer_target: value.producer_target,
            version: value.version,
            git_commit: value.git_commit,
            contract_version: value.contract_version,
            contract_bundle_sha256: value.contract_bundle_sha256,
            bundle_url: value.bundle_url,
            bundle_sha256: value.bundle_sha256,
            manifest_sha256: value.manifest_sha256,
            seam: value.seam,
            seam_api_version: value.seam_api_version,
            generated_files: value.generated_files,
        }
    }
}

impl From<NeutralContractsLock> for domain::NeutralContractsLock {
    fn from(value: NeutralContractsLock) -> Self {
        Self {
            schema_version: value.schema_version,
            contract: value.contract.into(),
            compatibility: value.compatibility.into(),
            fixtures: value.fixtures.into(),
            generated_files: value.generated_files,
            upstream_artifacts: value
                .upstream_artifacts
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

impl From<domain::NeutralContractsLock> for NeutralContractsLock {
    fn from(value: domain::NeutralContractsLock) -> Self {
        Self {
            schema_version: value.schema_version,
            contract: value.contract.into(),
            compatibility: value.compatibility.into(),
            fixtures: value.fixtures.into(),
            generated_files: value.generated_files,
            upstream_artifacts: value
                .upstream_artifacts
                .into_iter()
                .map(Into::into)
                .collect(),
        }
    }
}

impl From<ContractBundleManifest> for domain::ContractBundleManifest {
    fn from(value: ContractBundleManifest) -> Self {
        Self {
            schema_version: value.schema_version,
            id: value.id,
            version: value.version,
            git_commit: value.git_commit,
            seams: value.seams.into(),
            host_only_surfaces_excluded: value.host_only_surfaces_excluded,
            surface_baseline_sha256: value.surface_baseline_sha256,
            fixtures: value.fixtures.map(Into::into),
            files: value.files,
        }
    }
}

impl From<BundleSeams> for domain::BundleSeams {
    fn from(value: BundleSeams) -> Self {
        Self {
            wire: value.wire.into(),
        }
    }
}

impl From<WireSeamWindow> for domain::WireSeamWindow {
    fn from(value: WireSeamWindow) -> Self {
        Self {
            current: value.current,
            min_supported: value.min_supported,
        }
    }
}

impl From<BundleFixturesIndex> for domain::BundleFixturesIndex {
    fn from(value: BundleFixturesIndex) -> Self {
        Self {
            tree_sha256: value.tree_sha256,
            suites: value.suites,
        }
    }
}

impl From<UpstreamArtifactManifest> for domain::UpstreamArtifactManifest {
    fn from(value: UpstreamArtifactManifest) -> Self {
        Self {
            schema_version: value.schema_version,
            id: value.id,
            producer_target: value.producer_target,
            version: value.version,
            git_commit: value.git_commit,
            contract_version: value.contract_version,
            contract_bundle_sha256: value.contract_bundle_sha256,
            seam: value.seam,
            seam_api_version: value.seam_api_version,
            bindings: value.bindings,
            binaries: values(value.binaries),
        }
    }
}

impl From<BinaryAttestation> for domain::BinaryAttestation {
    fn from(value: BinaryAttestation) -> Self {
        Self {
            sha256: value.sha256,
            size_bytes: value.size_bytes,
            max_budget_bytes: value.max_budget_bytes,
            page_alignment_bytes: value.page_alignment_bytes,
            debug_assertions: value.debug_assertions,
        }
    }
}

impl From<FixturesManifestFile> for domain::FixturesManifestFile {
    fn from(value: FixturesManifestFile) -> Self {
        Self {
            schema_version: value.schema_version,
            tree_sha256: value.tree_sha256,
            fixtures: value.fixtures.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<FixtureEntry> for domain::FixtureEntry {
    fn from(value: FixtureEntry) -> Self {
        Self {
            id: value.id,
            suite: value.suite,
            applies_to_languages: value.applies_to_languages,
            sha256: value.sha256,
        }
    }
}

impl From<ConformanceReceipt> for domain::ConformanceReceipt {
    fn from(value: ConformanceReceipt) -> Self {
        Self {
            schema_version: value.schema_version,
            contract_version: value.contract_version,
            fixtures_sha256: value.fixtures_sha256,
            language: value.language,
            suites: value.suites,
            results: value.results.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<FixtureResult> for domain::FixtureResult {
    fn from(value: FixtureResult) -> Self {
        Self {
            id: value.id,
            fixture_sha256: value.fixture_sha256,
            passed: value.passed,
        }
    }
}

impl From<SurfaceSnapshot> for domain::SurfaceSnapshot {
    fn from(value: SurfaceSnapshot) -> Self {
        Self {
            schema_version: value.schema_version,
            surface_kind: value.surface_kind,
            version: value.version,
            seam_version: value.seam_version,
            min_seam_version: value.min_seam_version,
            host_only_surfaces_excluded: value.host_only_surfaces_excluded,
            routes: values(value.routes),
            open_dtos: values(value.open_dtos),
            closed_records: values(value.closed_records),
            open_enums: value.open_enums,
            closed_enums: value.closed_enums,
            route_rosters: value.route_rosters,
            error_codes: values(value.error_codes),
            functions: value.functions,
            foreign_callbacks: value.foreign_callbacks,
        }
    }
}

impl From<RouteSurface> for domain::RouteSurface {
    fn from(value: RouteSurface) -> Self {
        Self {
            method: value.method,
            path: value.path,
            request_dto: value.request_dto,
            response_dto: value.response_dto,
        }
    }
}

impl From<OpenDtoSurface> for domain::OpenDtoSurface {
    fn from(value: OpenDtoSurface) -> Self {
        Self {
            role: value.role,
            fields: values(value.fields),
        }
    }
}

impl From<FieldSurface> for domain::FieldSurface {
    fn from(value: FieldSurface) -> Self {
        Self {
            ty: value.ty,
            required: value.required,
        }
    }
}

impl From<ClosedRecordSurface> for domain::ClosedRecordSurface {
    fn from(value: ClosedRecordSurface) -> Self {
        Self {
            fields: value.fields.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<ClosedFieldSurface> for domain::ClosedFieldSurface {
    fn from(value: ClosedFieldSurface) -> Self {
        Self {
            name: value.name,
            ty: value.ty,
        }
    }
}

impl From<ErrorCodeSurface> for domain::ErrorCodeSurface {
    fn from(value: ErrorCodeSurface) -> Self {
        Self {
            http_status: value.http_status,
            c_status: value.c_status,
            retired: value.retired,
        }
    }
}

impl From<domain::Finding> for Finding {
    fn from(value: domain::Finding) -> Self {
        Self {
            severity: value.severity,
            code: value.code,
            direction: value.direction,
            message: value.message,
        }
    }
}

impl From<domain::VerifyReport> for VerifyReport {
    fn from(value: domain::VerifyReport) -> Self {
        Self {
            ok: value.ok,
            mode: value.mode.into(),
            contract_id: value.contract_id,
            version: value.version,
            findings: value.findings.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<domain::CompatReport> for CompatReport {
    fn from(value: domain::CompatReport) -> Self {
        Self {
            ok: value.ok,
            surface_kind: value.surface_kind,
            baseline_version: value.baseline_version,
            current_version: value.current_version,
            classification: value.classification,
            breaking_count: value.breaking_count,
            additive_count: value.additive_count,
            findings: value.findings.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<domain::DriftReport> for DriftReport {
    fn from(value: domain::DriftReport) -> Self {
        Self {
            ok: value.ok,
            mode: value.mode.into(),
            checked_files: value.checked_files,
            findings: value.findings.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<domain::FixturesReport> for FixturesReport {
    fn from(value: domain::FixturesReport) -> Self {
        Self {
            ok: value.ok,
            mode: value.mode.into(),
            expected_count: value.expected_count,
            passed_count: value.passed_count,
            findings: value.findings.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<domain::SyncReport> for SyncReport {
    fn from(value: domain::SyncReport) -> Self {
        Self {
            ok: value.ok,
            mode: value.mode.into(),
            cache_dir: value.cache_dir,
            synced_dir: value.synced_dir,
            lock_written: value.lock_written,
        }
    }
}
