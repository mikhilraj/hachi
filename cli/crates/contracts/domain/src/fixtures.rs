//! Receipt coverage for the verified bundle and selected consumer.
use crate::*;
use std::collections::{BTreeMap, BTreeSet};
pub fn assess(
    pin: &NeutralContractsLock,
    c: &ContractBundleManifest,
    fix_manifest: &FixturesManifestFile,
    receipt: &ConformanceReceipt,
    caller_language: Option<&str>,
    caller_suites: &[String],
) -> FixturesReport {
    let mut findings = Vec::new();
    if c.fixtures
        .as_ref()
        .is_none_or(|index| index.tree_sha256 != fix_manifest.tree_sha256)
    {
        findings.push(Finding {
            severity: "error",
            code: "fixtures_digest_mismatch",
            direction: "fixtures",
            message: "fixtures/manifest.json disagrees with the verified contract manifest".into(),
        });
    }
    if fix_manifest.schema_version != 1 {
        findings.push(Finding {
            severity: "error",
            code: "invalid_fixtures_manifest_schema",
            direction: "fixtures",
            message: format!(
                "fixtures/manifest.json schema_version must be 1, got {}",
                fix_manifest.schema_version
            ),
        });
    }
    if receipt.schema_version != 1 {
        findings.push(Finding {
            severity: "error",
            code: "invalid_receipt_schema",
            direction: "fixtures",
            message: format!(
                "receipt schema_version must be 1, got {}",
                receipt.schema_version
            ),
        });
    }
    if receipt.contract_version != c.version {
        findings.push(Finding {
            severity: "error",
            code: "stale_receipt_version",
            direction: "fixtures",
            message: format!(
                "receipt contract_version '{}' disagrees with pinned '{}'",
                receipt.contract_version, c.version
            ),
        });
    }
    if !is_valid_sha256(&receipt.fixtures_sha256) {
        findings.push(Finding {
            severity: "error",
            code: "malformed_receipt_digest",
            direction: "fixtures",
            message: format!(
                "receipt fixtures_sha256 '{}' must be sha256:<64 lower hex>",
                receipt.fixtures_sha256
            ),
        });
    } else if receipt.fixtures_sha256 != fix_manifest.tree_sha256 {
        findings.push(Finding {
            severity: "error",
            code: "stale_receipt_digest",
            direction: "fixtures",
            message: format!(
                "receipt fixtures_sha256 '{}' disagrees with bundle manifest '{}'",
                receipt.fixtures_sha256, fix_manifest.tree_sha256
            ),
        });
    }
    if let Some(expected_sha) = pin.fixtures.fixtures_sha256.as_ref()
        && (receipt.fixtures_sha256 != *expected_sha || fix_manifest.tree_sha256 != *expected_sha)
    {
        findings.push(Finding {
            severity: "error",
            code: "stale_receipt_digest",
            direction: "fixtures",
            message: format!(
                "receipt fixtures_sha256 '{}' or bundle '{}' disagrees with pinned '{}'",
                receipt.fixtures_sha256, fix_manifest.tree_sha256, expected_sha
            ),
        });
    }

    // 1. Validate language binding (config + explicit caller + manifest vocabulary).
    let receipt_lang = receipt.language.trim();
    if receipt_lang.is_empty() || receipt_lang != receipt.language {
        findings.push(Finding {
            severity: "error",
            code: "invalid_receipt_language",
            direction: "fixtures",
            message: format!(
                "receipt language '{}' must be a non-empty trimmed language identifier",
                receipt.language
            ),
        });
    }
    let pin_lang = pin
        .fixtures
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let cli_lang = caller_language.map(str::trim).filter(|s| !s.is_empty());
    if let (Some(p), Some(cl)) = (pin_lang, cli_lang)
        && p != cl
    {
        findings.push(Finding {
            severity: "error",
            code: "conflicting_expected_language",
            direction: "fixtures",
            message: format!(
                "caller --language '{}' disagrees with configured fixtures.language '{}'",
                cl, p
            ),
        });
    }
    let expected_lang = pin_lang.or(cli_lang);
    if let Some(exp_lang) = expected_lang
        && receipt_lang != exp_lang
    {
        findings.push(Finding {
            severity: "error",
            code: "receipt_language_mismatch",
            direction: "fixtures",
            message: format!(
                "receipt language '{}' disagrees with expected language '{}'",
                receipt.language, exp_lang
            ),
        });
    }

    // 2. Validate manifest suites, required suites, and receipt-declared suites.
    let manifest_suites: BTreeSet<&str> = fix_manifest
        .fixtures
        .iter()
        .map(|f| f.suite.as_str())
        .collect();
    let mut req_suites: BTreeSet<&str> = pin
        .fixtures
        .required_suites
        .iter()
        .map(String::as_str)
        .collect();
    for s in caller_suites {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            findings.push(Finding {
                severity: "error",
                code: "invalid_required_suite",
                direction: "fixtures",
                message: "caller --suite must be non-empty".into(),
            });
        } else {
            req_suites.insert(trimmed);
        }
    }
    for &rs in &req_suites {
        if !manifest_suites.contains(rs) {
            findings.push(Finding {
                severity: "error",
                code: "unknown_required_suite",
                direction: "fixtures",
                message: format!(
                    "required suite '{}' does not exist in bundle fixtures/manifest.json",
                    rs
                ),
            });
        }
    }

    if receipt.suites.is_empty() {
        findings.push(Finding {
            severity: "error",
            code: "missing_receipt_suites",
            direction: "fixtures",
            message: "conformance receipt must declare at least one executed suite in 'suites'"
                .into(),
        });
    }
    let mut receipt_suites: BTreeSet<&str> = BTreeSet::new();
    for suite in &receipt.suites {
        let trimmed = suite.trim();
        if trimmed.is_empty() || trimmed != suite.as_str() {
            findings.push(Finding {
                severity: "error",
                code: "invalid_receipt_suites",
                direction: "fixtures",
                message: format!("receipt suite '{}' must be non-empty and trimmed", suite),
            });
            continue;
        }
        if !receipt_suites.insert(trimmed) {
            findings.push(Finding {
                severity: "error",
                code: "duplicate_receipt_suite",
                direction: "fixtures",
                message: format!("receipt lists duplicate suite '{}'", trimmed),
            });
        }
        if !manifest_suites.contains(trimmed) {
            findings.push(Finding {
                severity: "error",
                code: "unknown_receipt_suite",
                direction: "fixtures",
                message: format!(
                    "receipt declares suite '{}' which does not exist in fixtures/manifest.json",
                    trimmed
                ),
            });
        }
    }
    for &rs in &req_suites {
        if !receipt_suites.contains(rs) {
            findings.push(Finding {
                severity: "error",
                code: "missing_required_suite",
                direction: "fixtures",
                message: format!(
                    "conformance receipt omitted required suite '{}' from 'suites'",
                    rs
                ),
            });
        }
    }

    // Check receipt.language against languages declared by fixtures in active suites.
    let active_suite_fixtures: Vec<&FixtureEntry> = fix_manifest
        .fixtures
        .iter()
        .filter(|f| req_suites.is_empty() || req_suites.contains(f.suite.as_str()))
        .collect();
    let declared_languages: BTreeSet<&str> = active_suite_fixtures
        .iter()
        .flat_map(|f| f.applies_to_languages.iter().map(String::as_str))
        .collect();
    let has_universal_fixture = active_suite_fixtures
        .iter()
        .any(|f| f.applies_to_languages.is_empty());
    if !receipt_lang.is_empty()
        && !declared_languages.is_empty()
        && !has_universal_fixture
        && !declared_languages.contains(receipt_lang)
    {
        findings.push(Finding {
            severity: "error",
            code: "unknown_receipt_language",
            direction: "fixtures",
            message: format!(
                "receipt language '{}' does not match any applicable fixture language in bundle ({:?})",
                receipt.language, declared_languages
            ),
        });
    }

    // Select expected fixtures using the authoritative language (expected_lang if bound, else receipt_lang).
    let match_lang = expected_lang.unwrap_or(receipt_lang);
    let expected: Vec<&FixtureEntry> = active_suite_fixtures
        .into_iter()
        .filter(|f| {
            f.applies_to_languages.is_empty()
                || f.applies_to_languages.iter().any(|l| l == match_lang)
        })
        .collect();

    if !fix_manifest.fixtures.is_empty() && expected.is_empty() {
        findings.push(Finding {
            severity: "error",
            code: "no_applicable_fixtures",
            direction: "fixtures",
            message: format!(
                "zero fixtures in bundle apply to language '{}' and required suites {:?}",
                match_lang, req_suites
            ),
        });
    }
    for &rs in &req_suites {
        if manifest_suites.contains(rs) && !expected.iter().any(|f| f.suite == rs) {
            findings.push(Finding {
                severity: "error",
                code: "empty_required_suite_coverage",
                direction: "fixtures",
                message: format!(
                    "required suite '{}' resolved to 0 applicable fixtures for language '{}'",
                    rs, match_lang
                ),
            });
        }
    }

    // 3. Index receipt results strictly without last-write-wins: reject duplicates, failures,
    // malformed fields, and unexpected fixture IDs.
    let expected_ids: BTreeSet<&str> = expected.iter().map(|f| f.id.as_str()).collect();
    let mut by_id: BTreeMap<&str, &FixtureResult> = BTreeMap::new();
    let mut duplicate_ids: BTreeSet<&str> = BTreeSet::new();
    for res in &receipt.results {
        let id = res.id.trim();
        if id.is_empty() || id != res.id.as_str() {
            findings.push(Finding {
                severity: "error",
                code: "malformed_fixture_result",
                direction: "fixtures",
                message: format!(
                    "fixture result id '{}' must be non-empty and trimmed",
                    res.id
                ),
            });
            continue;
        }
        if !is_valid_sha256(&res.fixture_sha256) {
            findings.push(Finding {
                severity: "error",
                code: "malformed_fixture_result",
                direction: "fixtures",
                message: format!(
                    "fixture '{}' digest '{}' must be sha256:<64 lower hex>",
                    res.id, res.fixture_sha256
                ),
            });
        }
        if !res.passed {
            findings.push(Finding {
                severity: "error",
                code: "fixture_failed",
                direction: "fixtures",
                message: format!("conformance fixture '{}' failed", res.id),
            });
        }
        if by_id.insert(id, res).is_some() && duplicate_ids.insert(id) {
            findings.push(Finding {
                severity: "error",
                code: "duplicate_fixture_result",
                direction: "fixtures",
                message: format!(
                    "conformance receipt contains duplicate result entries for fixture '{}'",
                    id
                ),
            });
        }
        if !expected_ids.contains(id) {
            findings.push(Finding {
                severity: "error",
                code: "unexpected_fixture_result",
                direction: "fixtures",
                message: format!(
                    "conformance receipt contains unexpected fixture '{}' not in expected set for language '{}'",
                    id, match_lang
                ),
            });
        }
    }

    let mut passed_count = 0usize;
    for exp in &expected {
        if !receipt_suites.contains(exp.suite.as_str()) {
            findings.push(Finding {
                severity: "error",
                code: "undeclared_fixture_suite",
                direction: "fixtures",
                message: format!(
                    "expected fixture '{}' belongs to suite '{}' which is absent from receipt 'suites'",
                    exp.id, exp.suite
                ),
            });
        }
        match by_id.get(exp.id.as_str()) {
            None => findings.push(Finding {
                severity: "error",
                code: "missing_fixture_result",
                direction: "fixtures",
                message: format!(
                    "conformance receipt omitted required fixture '{}' (suite '{}', language '{}')",
                    exp.id, exp.suite, match_lang
                ),
            }),
            Some(res) => {
                if duplicate_ids.contains(exp.id.as_str()) {
                    // Already recorded as duplicate_fixture_result; never count as passed.
                } else if res.fixture_sha256 != exp.sha256 {
                    findings.push(Finding {
                        severity: "error",
                        code: "fixture_digest_mismatch",
                        direction: "fixtures",
                        message: format!(
                            "fixture '{}' digest '{}' disagrees with bundle '{}'",
                            exp.id, res.fixture_sha256, exp.sha256
                        ),
                    });
                } else if res.passed {
                    passed_count += 1;
                }
            }
        }
    }

    FixturesReport {
        ok: findings.is_empty(),
        mode: ContractMode::Artifact,
        expected_count: expected.len(),
        passed_count,
        findings,
    }
}
