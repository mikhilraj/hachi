//! Choose an effective pin and authorize version transitions before fetching.
use crate::*;
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Default)]
pub struct Policy<'a> {
    pub strict_pin: bool,
    pub previous_version: Option<&'a str>,
    pub allow_downgrade: bool,
    pub write_lock: bool,
}

pub enum Selection {
    Complete(VerifyReport),
    Artifact(Box<NeutralContractsLock>),
}

pub fn select(
    pin_opt: Option<ContractsPinManifest>,
    lock: Option<NeutralContractsLock>,
    policy: Policy<'_>,
    valid_component: impl Fn(&str) -> bool,
) -> Selection {
    let Policy {
        strict_pin,
        previous_version,
        allow_downgrade: allow_downgrade_flag,
        write_lock,
    } = policy;
    let mut findings = Vec::new();
    let mut previous_lock_version = None;
    let mode = ContractMode::resolve(pin_opt.as_ref().map(|p| p.mode), lock.is_some());
    let pin = match (pin_opt, lock) {
        (Some(p), l) if mode == Ok(ContractMode::Artifact) => {
            if let Some(l) = l {
                if write_lock {
                    previous_lock_version = Some(l.contract.version);
                } else {
                    check_pin_lock_parity(&p, &l, &mut findings);
                }
            } else if strict_pin && !write_lock {
                findings.push(Finding {
                    severity: "error",
                    code: "missing_neutral_lock",
                    direction: "pin",
                    message: format!("missing neutral {NEUTRAL_LOCK_FILE} required for standalone exported CI (--strict-pin)"),
                });
            }
            p
        }
        (None, Some(l)) => ContractsPinManifest {
            schema_version: l.schema_version,
            mode: ContractMode::Artifact,
            contract: Some(l.contract),
            policy: ContractPolicy::default(),
            compatibility: l.compatibility,
            fixtures: l.fixtures,
            generated_files: l.generated_files,
            upstream_artifacts: l.upstream_artifacts,
        },
        _ => {
            if let Err(message) = mode {
                findings.push(Finding {
                    severity: "error",
                    code: "lock_parity_mismatch",
                    direction: "pin",
                    message: message.into(),
                });
            }

            return Selection::Complete(VerifyReport {
                ok: findings.is_empty(),
                mode: ContractMode::Workspace,
                contract_id: None,
                version: None,
                findings,
            });
        }
    };

    validate_pin_structure(&pin, &mut findings, valid_component);
    // A requested lock replacement must be checked against the actual
    // previous lock, even if a caller supplied a different baseline.
    let previous_version = previous_lock_version.as_deref().or(previous_version);
    if let (Some(prev_str), Some(c)) = (previous_version, &pin.contract) {
        match (
            SemVer::parse_exact(prev_str),
            SemVer::parse_exact(&c.version),
        ) {
            (Ok(prev), Ok(cur)) if cur.major > prev.major => {
                validate_major_upgrade(&pin, &mut findings);
            }
            (Ok(prev), Ok(cur)) if cur < prev => {
                if !(pin.policy.allow_downgrade || allow_downgrade_flag) {
                    findings.push(Finding {
                        severity: "error",
                        code: "unauthorized_downgrade",
                        direction: "policy",
                        message: format!(
                            "contract downgrade from {prev_str} to {} refused (set policy.allow_downgrade = true or --allow-downgrade)",
                            c.version
                        ),
                    });
                }
            }
            (Err(e), _) => findings.push(Finding {
                severity: "error",
                code: "invalid_semver",
                direction: "policy",
                message: format!("invalid --previous-version: {e}"),
            }),
            _ => {}
        }
    }

    // Strip private policy fields before any bundle I/O. All downstream
    // consumers now have a mandatory contract pin and an identical mirror.
    match pin.contract {
        Some(contract) if findings.is_empty() => {
            Selection::Artifact(Box::new(NeutralContractsLock {
                schema_version: pin.schema_version,
                contract,
                compatibility: pin.compatibility,
                fixtures: pin.fixtures,
                generated_files: pin.generated_files,
                upstream_artifacts: pin.upstream_artifacts,
            }))
        }
        contract => Selection::Complete(VerifyReport {
            ok: false,
            mode: ContractMode::Artifact,
            contract_id: contract.as_ref().map(|c| c.id.clone()),
            version: contract.map(|c| c.version),
            findings,
        }),
    }
}

fn seam_pin(compat: &ContractCompatibilityPin, seam: &str) -> Option<(&'static str, Option<u32>)> {
    match seam {
        "uniffi" => Some(("uniffi_api_version", compat.uniffi_api_version)),
        "c-abi" => Some(("c_abi_version", compat.c_abi_version)),
        "wasm-runtime" => Some(("wasm_runtime_api_version", compat.wasm_runtime_api_version)),
        _ => None,
    }
}

fn validate_major_upgrade(pin: &ContractsPinManifest, findings: &mut Vec<Finding>) {
    let mut required = BTreeSet::new();
    if pin.compatibility.wire_protocol_version.is_none() {
        required.insert("wire_protocol_version");
    }
    for artifact in &pin.upstream_artifacts {
        if let Some((field, None)) = seam_pin(&pin.compatibility, &artifact.seam) {
            required.insert(field);
        }
    }
    for field in required {
        findings.push(Finding {
            severity: "error",
            code: "missing_major_seam_pin",
            direction: "policy",
            message: format!("major contract upgrade requires [compatibility].{field}"),
        });
    }
    if pin.policy.require_major_migration_note
        && pin
            .policy
            .major_migration_note
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
    {
        findings.push(Finding {
            severity: "error",
            code: "missing_major_migration_note",
            direction: "policy",
            message: "major contract upgrade requires a nonblank [policy].major_migration_note"
                .into(),
        });
    }
}

fn validate_pin_structure(
    pin: &ContractsPinManifest,
    findings: &mut Vec<Finding>,
    valid_component: impl Fn(&str) -> bool,
) {
    if pin.schema_version != 1 {
        findings.push(Finding {
            severity: "error",
            code: "invalid_schema_version",
            direction: "pin",
            message: format!(
                "contracts.toml schema_version must be 1, got {}",
                pin.schema_version
            ),
        });
    }
    let Some(contract) = pin.contract.as_ref() else {
        findings.push(Finding {
            severity: "error",
            code: "missing_contract_pin",
            direction: "pin",
            message: "mode = \"artifact\" requires [contract] table".into(),
        });
        return;
    };
    if !valid_component(&contract.id) {
        findings.push(Finding {
            severity: "error",
            code: "invalid_contract_id",
            direction: "pin",
            message: "contract id must be a single non-empty name".into(),
        });
    }
    let parsed_ver = match SemVer::parse_exact(&contract.version) {
        Ok(v) => Some(v),
        Err(e) => {
            findings.push(Finding {
                severity: "error",
                code: "invalid_semver",
                direction: "pin",
                message: e.to_string(),
            });
            None
        }
    };
    if !is_valid_commit_sha(&contract.git_commit) {
        findings.push(Finding {
            severity: "error",
            code: "invalid_commit_sha",
            direction: "pin",
            message: format!(
                "[contract].git_commit '{}' must be 40 lowercase hex chars",
                contract.git_commit
            ),
        });
    }
    if let Err(e) = validate_bundle_url(&contract.bundle_url) {
        findings.push(Finding {
            severity: "error",
            code: "invalid_bundle_url",
            direction: "pin",
            message: e.to_string(),
        });
    }
    if !is_valid_sha256(&contract.bundle_sha256) {
        findings.push(Finding {
            severity: "error",
            code: "invalid_digest",
            direction: "pin",
            message: "[contract].bundle_sha256 must match sha256:<64 hex>".into(),
        });
    }
    if !is_valid_sha256(&contract.manifest_sha256) {
        findings.push(Finding {
            severity: "error",
            code: "invalid_digest",
            direction: "pin",
            message: "[contract].manifest_sha256 must match sha256:<64 hex>".into(),
        });
    }
    if pin
        .fixtures
        .fixtures_sha256
        .as_deref()
        .is_some_and(|sha| !is_valid_sha256(sha))
    {
        findings.push(Finding {
            severity: "error",
            code: "invalid_digest",
            direction: "pin",
            message: "[fixtures].fixtures_sha256 must match sha256:<64 lowercase hex>".into(),
        });
    }
    if let (Some(cur), Some(min_str)) = (&parsed_ver, &pin.policy.min_supported_contract_version) {
        match SemVer::parse_exact(min_str) {
            Ok(min_v) if cur < &min_v => findings.push(Finding {
                severity: "error",
                code: "below_min_supported_version",
                direction: "policy",
                message: format!(
                    "pinned contract version {} is below policy.min_supported_contract_version {}",
                    contract.version, min_str
                ),
            }),
            Err(e) => findings.push(Finding {
                severity: "error",
                code: "invalid_semver",
                direction: "policy",
                message: e.to_string(),
            }),
            _ => {}
        }
    }
    let mut ids = BTreeSet::new();
    for (idx, u) in pin.upstream_artifacts.iter().enumerate() {
        if !valid_component(&u.id) || !ids.insert(&u.id) {
            findings.push(Finding {
                severity: "error",
                code: "invalid_upstream_id",
                direction: "pin",
                message: format!("upstream_artifacts[{idx}].id must be a unique single name"),
            });
        }
        if let Some((_, Some(api_version))) = seam_pin(&pin.compatibility, &u.seam)
            && u.seam_api_version != api_version
        {
            findings.push(Finding {
                severity: "error",
                code: "seam_incompatible",
                direction: "compatibility",
                message: format!(
                    "upstream '{}' seam '{}' incompatible: expected API {api_version}, found {}",
                    u.id, u.seam, u.seam_api_version
                ),
            });
        }
        if let Err(e) = SemVer::parse_exact(&u.version) {
            findings.push(Finding {
                severity: "error",
                code: "invalid_semver",
                direction: "upstream",
                message: format!("upstream_artifacts[{idx}]: {e}"),
            });
        }
        if !is_valid_commit_sha(&u.git_commit) {
            findings.push(Finding {
                severity: "error",
                code: "invalid_commit_sha",
                direction: "upstream",
                message: format!(
                    "upstream_artifacts[{idx}].git_commit must be 40 lowercase hex chars"
                ),
            });
        }
        if let Err(e) = validate_bundle_url(&u.bundle_url) {
            findings.push(Finding {
                severity: "error",
                code: "invalid_bundle_url",
                direction: "upstream",
                message: format!("upstream_artifacts[{idx}]: {e}"),
            });
        }
        for (label, digest) in [
            ("bundle_sha256", &u.bundle_sha256),
            ("manifest_sha256", &u.manifest_sha256),
            ("contract_bundle_sha256", &u.contract_bundle_sha256),
        ] {
            if !is_valid_sha256(digest) {
                findings.push(Finding {
                    severity: "error",
                    code: "invalid_digest",
                    direction: "upstream",
                    message: format!(
                        "upstream_artifacts[{idx}].{label} must match sha256:<64 hex>"
                    ),
                });
            }
        }
        // Transitive diamond-version and digest guard.
        if u.contract_bundle_sha256 != contract.bundle_sha256 {
            findings.push(Finding {
                severity: "error",
                code: "diamond_digest_skew",
                direction: "upstream",
                message: format!(
                    "upstream_artifacts[{idx}] ({}) transitive contract_bundle_sha256 '{}' disagrees with [contract].bundle_sha256 '{}'",
                    u.id, u.contract_bundle_sha256, contract.bundle_sha256
                ),
            });
        }
        if u.contract_version != contract.version {
            findings.push(Finding {
                severity: "error",
                code: "diamond_version_skew",
                direction: "upstream",
                message: format!(
                    "upstream_artifacts[{idx}] ({}) must identify the pinned contract version ({} != {})",
                    u.id, u.contract_version, contract.version
                ),
            });
        }
    }
}

fn check_pin_lock_parity(
    pin: &ContractsPinManifest,
    lock: &NeutralContractsLock,
    findings: &mut Vec<Finding>,
) {
    if lock.schema_version != pin.schema_version || lock.generated_files != pin.generated_files {
        findings.push(Finding {
            severity: "error",
            code: "lock_parity_mismatch",
            direction: "pin",
            message:
                "contracts.lock.json schema_version or generated_files disagree with contracts.toml"
                    .into(),
        });
    }
    if let Some(c) = pin.contract.as_ref()
        && *c != lock.contract
    {
        findings.push(Finding {
            severity: "error",
            code: "lock_parity_mismatch",
            direction: "pin",
            message: "contracts.lock.json [contract] disagrees with .hachi/contracts.toml".into(),
        });
    }
    if pin.compatibility != lock.compatibility {
        findings.push(Finding {
            severity: "error",
            code: "lock_parity_mismatch",
            direction: "pin",
            message: "contracts.lock.json compatibility pins disagree with .hachi/contracts.toml"
                .into(),
        });
    }
    if pin.fixtures != lock.fixtures {
        findings.push(Finding {
            severity: "error",
            code: "lock_parity_mismatch",
            direction: "pin",
            message: "contracts.lock.json fixtures pins disagree with .hachi/contracts.toml".into(),
        });
    }
    if pin.upstream_artifacts != lock.upstream_artifacts {
        findings.push(Finding {
            severity: "error",
            code: "lock_parity_mismatch",
            direction: "pin",
            message: "contracts.lock.json upstream_artifacts disagree with .hachi/contracts.toml"
                .into(),
        });
    }
}

/// Environment variable allowing a local unreleased contract bundle directory in non-CI dev runs.
pub const ENV_CONTRACT_BUNDLE_PATH: &str = "HACHI_CONTRACT_BUNDLE_PATH";

/// An unpinned directory is permitted only for non-strict local development.
pub fn local_override(requested: Option<&str>, strict_pin: bool, ci: bool) -> Result<Option<&str>> {
    let requested = requested.filter(|path| !path.trim().is_empty());
    if requested.is_some() && (strict_pin || ci) {
        return Err(HachiError::InvalidArgument(format!(
            "{ENV_CONTRACT_BUNDLE_PATH} is forbidden when --strict-pin or CI=true is active (S-69)"
        )));
    }
    Ok(requested)
}
