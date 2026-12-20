//! Resolve a single verified artifact set for sync, drift and fixture checks.
use crate::ports::{BundleRef, CONTRACT_MANIFEST, Repository, UPSTREAM_MANIFEST};
use contracts_domain::{
    policy::{Policy, Selection},
    *,
};
use shared_kernel_domain::error::{HachiError, Result};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

struct VerifiedArtifacts {
    pin: NeutralContractsLock,
    extracted: PathBuf,
    manifest: ContractBundleManifest,
    upstream: Vec<(PathBuf, UpstreamArtifactManifest)>,
}

type Verification = (VerifyReport, Option<VerifiedArtifacts>);

// Consumers, including sync, must agree on identity and provenance. Only a lock update
// can intentionally change the mirror, and it must still check the previous version.
fn resolve_contracts(
    repo: &impl Repository,
    offline: bool,
    policy: Policy<'_>,
) -> Result<Verification> {
    let (pin, lock) = repo.pins()?;
    let pin = match policy::select(pin, lock, policy, |name| repo.valid_component(name)) {
        Selection::Complete(report) => return Ok((report, None)),
        Selection::Artifact(pin) => *pin,
    };
    let c = &pin.contract;
    let mut findings = Vec::new();
    let invalid = |findings| {
        Ok((
            VerifyReport {
                ok: false,
                mode: ContractMode::Artifact,
                contract_id: Some(c.id.clone()),
                version: Some(c.version.clone()),
                findings,
            },
            None,
        ))
    };
    let extracted = match repo.extract(
        BundleRef {
            id: &c.id,
            version: &c.version,
            url: &c.bundle_url,
            expected_bundle_sha256: &c.bundle_sha256,
            expected_manifest_sha256: &c.manifest_sha256,
            manifest_name: CONTRACT_MANIFEST,
        },
        offline,
        policy.strict_pin,
    ) {
        Ok(dir) => dir,
        Err(HachiError::Cancelled) => return Err(HachiError::Cancelled),
        Err(e) => {
            findings.push(Finding {
                severity: "error",
                code: "bundle_unavailable_or_tampered",
                direction: "bundle",
                message: e.to_string(),
            });
            return invalid(findings);
        }
    };

    let manifest = repo.contract(&extracted)?;
    evidence::contract(&pin, &manifest, &mut findings);
    validate_payload(
        repo,
        &extracted,
        &manifest.files,
        &pin.generated_files,
        &mut findings,
    )?;
    evidence::fixture_index(&pin, &manifest, &mut findings);
    let mut upstream = Vec::new();
    for u in &pin.upstream_artifacts {
        match repo.extract(
            BundleRef {
                id: &u.id,
                version: &u.version,
                url: &u.bundle_url,
                expected_bundle_sha256: &u.bundle_sha256,
                expected_manifest_sha256: &u.manifest_sha256,
                manifest_name: UPSTREAM_MANIFEST,
            },
            offline,
            policy.strict_pin,
        ) {
            Ok(u_dir) => {
                let um = repo.upstream(&u_dir)?;
                evidence::upstream(c, u, &um, &mut findings);
                validate_payload(
                    repo,
                    &u_dir,
                    &um.bindings,
                    &u.generated_files,
                    &mut findings,
                )?;
                evidence::binaries(u, &um, &mut findings);
                upstream.push((u_dir, um));
            }
            Err(HachiError::Cancelled) => return Err(HachiError::Cancelled),
            Err(e) => findings.push(Finding {
                severity: "error",
                code: "upstream_unavailable_or_tampered",
                direction: "upstream",
                message: format!("upstream '{}': {e}", u.id),
            }),
        }
    }

    if !findings.is_empty() {
        return invalid(findings);
    }
    Ok((
        VerifyReport {
            ok: true,
            mode: ContractMode::Artifact,
            contract_id: Some(c.id.clone()),
            version: Some(c.version.clone()),
            findings,
        },
        Some(VerifiedArtifacts {
            pin,
            extracted,
            manifest,
            upstream,
        }),
    ))
}

fn validate_payload(
    repo: &impl Repository,
    dir: &Path,
    files: &BTreeMap<String, String>,
    mappings: &BTreeMap<String, String>,
    findings: &mut Vec<Finding>,
) -> Result<()> {
    for (key, digest) in files {
        let actual = check_safe_rel_path(key).and_then(|path| repo.digest(&dir.join(path)));

        if let Err(HachiError::Cancelled) = actual {
            return Err(HachiError::Cancelled);
        }
        evidence::file(key, digest, actual.as_deref().ok(), findings);
    }
    evidence::mappings(files, mappings, findings);
    Ok(())
}

pub fn verify(
    repo: &impl Repository,
    offline: bool,
    strict_pin: bool,
    previous_version: Option<&str>,
    allow_downgrade: bool,
) -> Result<VerifyReport> {
    resolve_contracts(
        repo,
        offline,
        Policy {
            strict_pin,
            previous_version,
            allow_downgrade,
            write_lock: false,
        },
    )
    .map(|(report, _)| report)
}

pub fn fetch_or_sync(
    repo: &impl Repository,
    offline: bool,
    strict_pin: bool,
    sync_neutral: bool,
    write_lock: bool,
    allow_downgrade: bool,
) -> Result<SyncReport> {
    let (report, resolved) = resolve_contracts(
        repo,
        offline,
        Policy {
            strict_pin,
            previous_version: None,
            allow_downgrade,
            write_lock,
        },
    )?;
    if !report.ok {
        return Err(HachiError::InvalidManifest(
            report
                .findings
                .into_iter()
                .map(|f| f.message)
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    let Some(VerifiedArtifacts {
        pin,
        extracted,
        upstream,
        ..
    }) = resolved
    else {
        return Ok(SyncReport {
            ok: true,
            mode: ContractMode::Workspace,
            cache_dir: String::new(),
            synced_dir: None,
            lock_written: false,
        });
    };

    let lock = write_lock.then_some(pin);
    let mut sources = Vec::new();
    if sync_neutral {
        sources.push((extracted.as_path(), PathBuf::from("contract")));
        for (dir, manifest) in &upstream {
            sources.push((dir.as_path(), Path::new("upstream").join(&manifest.id)));
        }
    }
    if sync_neutral || write_lock {
        repo.publish(&sources, lock)?;
    }
    Ok(SyncReport {
        ok: true,
        mode: ContractMode::Artifact,
        cache_dir: extracted.display().to_string(),
        synced_dir: sync_neutral.then(|| repo.root().join(NEUTRAL_CACHE_DIR).display().to_string()),
        lock_written: write_lock,
    })
}

pub fn check_drift(repo: &impl Repository, offline: bool, strict_pin: bool) -> Result<DriftReport> {
    let (report, artifacts) = resolve_contracts(
        repo,
        offline,
        Policy {
            strict_pin,
            ..Policy::default()
        },
    )?;
    let Some(VerifiedArtifacts {
        pin,
        manifest,
        upstream,
        ..
    }) = artifacts
    else {
        return Ok(DriftReport {
            ok: report.ok,
            mode: report.mode,
            checked_files: 0,
            findings: report.findings,
        });
    };
    let mut findings = Vec::new();

    let root = repo.canonical_root()?;
    let mut checked = 0usize;

    let mut verify_mapping = |local_rel: &str,
                              bundle_key: &str,
                              table: &BTreeMap<String, String>,
                              origin: &str|
     -> Result<()> {
        checked += 1;

        let result = match drift::Projection::resolve(local_rel, bundle_key, table, origin) {
            Ok(projection) => projection.check(repo.observe(&root, &projection.path)?),
            Err(finding) => Err(finding),
        };
        if let Err(finding) = result {
            findings.push(finding);
        }
        Ok(())
    };

    for (local_rel, bundle_key) in &pin.generated_files {
        verify_mapping(local_rel, bundle_key, &manifest.files, &manifest.id)?;
    }

    for (u, (_, um)) in pin.upstream_artifacts.iter().zip(&upstream) {
        for (local_rel, bundle_key) in &u.generated_files {
            verify_mapping(local_rel, bundle_key, &um.bindings, &u.id)?;
        }
    }

    Ok(DriftReport {
        ok: findings.is_empty(),
        mode: ContractMode::Artifact,
        checked_files: checked,
        findings,
    })
}

pub fn check_fixtures(
    repo: &impl Repository,
    receipt_path: &Path,
    offline: bool,
    strict_pin: bool,
    caller_language: Option<&str>,
    caller_suites: &[String],
) -> Result<FixturesReport> {
    let (report, artifacts) = resolve_contracts(
        repo,
        offline,
        Policy {
            strict_pin,
            ..Policy::default()
        },
    )?;
    let Some(VerifiedArtifacts {
        pin,
        extracted: c_dir,
        manifest,
        ..
    }) = artifacts
    else {
        return Ok(FixturesReport {
            ok: report.ok,
            mode: report.mode,
            expected_count: 0,
            passed_count: 0,
            findings: report.findings,
        });
    };

    let fixture_manifest = repo.fixtures(&c_dir)?;
    let receipt = repo.receipt(receipt_path)?;
    Ok(fixtures::assess(
        &pin,
        &manifest,
        &fixture_manifest,
        &receipt,
        caller_language,
        caller_suites,
    ))
}
