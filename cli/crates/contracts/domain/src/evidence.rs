//! Identity, seam, digest, payload and binary-attestation decisions.
use crate::*;
use std::collections::BTreeMap;

pub fn contract(
    pin: &NeutralContractsLock,
    manifest: &ContractBundleManifest,
    findings: &mut Vec<Finding>,
) {
    let c = &pin.contract;
    if manifest.schema_version != 1
        || manifest.id != c.id
        || manifest.version != c.version
        || manifest.git_commit != c.git_commit
    {
        findings.push(Finding {
            severity: "error",
            code: "manifest_identity_mismatch",
            direction: "bundle",
            message: format!(
                "bundle manifest ({}@{}@{}) disagrees with pinned contract ({}@{}@{})",
                manifest.id, manifest.version, manifest.git_commit, c.id, c.version, c.git_commit
            ),
        });
    }
    if !manifest.host_only_surfaces_excluded {
        findings.push(Finding {
            severity: "error",
            code: "host_only_surface_leak",
            direction: "bundle",
            message: "contract-manifest.json reports host_only_surfaces_excluded = false".into(),
        });
    }
    let wire = &manifest.seams.wire;
    let min = pin.compatibility.min_wire_protocol_version;
    let current = pin.compatibility.wire_protocol_version;
    let window = wire.min_supported..=wire.current;
    if window.is_empty()
        || min.zip(current).is_some_and(|(lo, hi)| lo > hi)
        || [min, current]
            .into_iter()
            .flatten()
            .any(|v| !window.contains(&v))
    {
        findings.push(Finding {
            severity: "error",
            code: "seam_incompatible",
            direction: "compatibility",
            message: format!("expected wire versions {min:?}..={current:?} incompatible with bundle window {window:?}"),
        });
    }
}

pub fn fixture_index(
    pin: &NeutralContractsLock,
    manifest: &ContractBundleManifest,
    findings: &mut Vec<Finding>,
) {
    if manifest
        .fixtures
        .as_ref()
        .is_some_and(|index| !is_valid_sha256(&index.tree_sha256))
    {
        findings.push(Finding {
            severity: "error",
            code: "invalid_digest",
            direction: "fixtures",
            message:
                "contract-manifest.json fixtures.tree_sha256 must match sha256:<64 lowercase hex>"
                    .into(),
        });
    }
    if let Some(expected_fix_sha) = pin.fixtures.fixtures_sha256.as_ref() {
        let actual = manifest.fixtures.as_ref().map(|f| f.tree_sha256.as_str());
        if actual != Some(expected_fix_sha.as_str()) {
            findings.push(Finding {
                severity: "error",
                code: "fixtures_digest_mismatch",
                direction: "fixtures",
                message: format!(
                    "pinned fixtures_sha256 '{}' disagrees with bundle manifest '{:?}'",
                    expected_fix_sha, actual
                ),
            });
        }
    }
}

pub fn upstream(
    c: &ContractPin,
    u: &UpstreamArtifactPin,
    um: &UpstreamArtifactManifest,
    findings: &mut Vec<Finding>,
) {
    if um.schema_version != 1
        || um.producer_target != u.producer_target
        || um.id != u.id
        || um.version != u.version
        || um.git_commit != u.git_commit
        || um.contract_version != c.version
        || um.contract_bundle_sha256 != c.bundle_sha256
        || um.seam != u.seam
        || um.seam_api_version != u.seam_api_version
    {
        findings.push(Finding {
                        severity: "error",
                        code: "upstream_manifest_mismatch",
                        direction: "upstream",
                        message: format!(
                            "upstream artifact '{}' manifest identity, transitive contract digest or seam version disagrees with pin",
                            u.id
                        ),
                    });
    }
}

pub fn binaries(
    u: &UpstreamArtifactPin,
    um: &UpstreamArtifactManifest,
    findings: &mut Vec<Finding>,
) {
    for (bin_name, bin) in &um.binaries {
        if !is_valid_sha256(&bin.sha256) {
            findings.push(Finding {
                severity: "error",
                code: "invalid_digest",
                direction: "upstream",
                message: format!(
                    "upstream '{}' binary '{}' has invalid sha256",
                    u.id, bin_name
                ),
            });
        }
        if let Some(max) = bin.max_budget_bytes
            && bin.size_bytes > max
        {
            findings.push(Finding {
                severity: "error",
                code: "binary_budget_exceeded",
                direction: "upstream",
                message: format!(
                    "upstream '{}' binary '{}' size {} exceeds budget {}",
                    u.id, bin_name, bin.size_bytes, max
                ),
            });
        }
        if let Some(align) = bin.page_alignment_bytes
            && align != 16384
        {
            findings.push(Finding {
                severity: "error",
                code: "invalid_page_alignment",
                direction: "upstream",
                message: format!(
                    "upstream '{}' binary '{}' page_alignment_bytes {} != 16384",
                    u.id, bin_name, align
                ),
            });
        }
        if bin.debug_assertions == Some(true) {
            findings.push(Finding {
                severity: "error",
                code: "debug_binary_in_release",
                direction: "upstream",
                message: format!(
                    "upstream '{}' binary '{}' built with debug_assertions = true",
                    u.id, bin_name
                ),
            });
        }
    }
}

pub fn file(key: &str, digest: &str, actual: Option<&str>, findings: &mut Vec<Finding>) {
    if actual != Some(digest) {
        findings.push(Finding {
            severity: "error",
            code: "bundle_file_mismatch",
            direction: "bundle",
            message: format!(
                "bundle file '{key}' missing or inconsistent with manifest digest {digest}"
            ),
        });
    }
}

pub fn mappings(
    files: &BTreeMap<String, String>,
    mappings: &BTreeMap<String, String>,
    findings: &mut Vec<Finding>,
) {
    for (local, key) in mappings {
        // Sync creates the cache. A projection there would compare the bundle to itself.
        if !check_safe_rel_path(local).is_ok_and(|path| !path.starts_with(NEUTRAL_CACHE_DIR))
            || !files.contains_key(key)
        {
            findings.push(Finding {
                severity: "error",
                code: "invalid_generated_mapping",
                direction: "pin",
                message: format!("invalid generated file mapping '{local}' -> '{key}'"),
            });
        }
    }
}
