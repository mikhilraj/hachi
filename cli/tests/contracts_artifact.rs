//! Integration tests for cross-repository versioned contract artifacts (S-69).
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use hachi::contracts_artifact::{
    BinaryAttestation, BundleFixturesIndex, BundleSeams, ClosedFieldSurface, ClosedRecordSurface,
    ConformanceReceipt, ContractBundleManifest, ContractMode, ErrorCodeSurface, FieldSurface,
    FixtureEntry, FixtureResult, FixturesManifestFile, OpenDtoSurface, RouteSurface,
    SurfaceSnapshot, UpstreamArtifactManifest, WireSeamWindow, check_compat, check_drift,
    check_fixtures, check_fixtures_with_options, fetch_or_sync, sha256_file,
    summarize_repo_contracts, validate_and_extract_tarball, verify_contracts,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hachi-contracts-test-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_tarball(src_dir: &Path, archive: &Path) {
    let out = Command::new("tar")
        .args(["-czf"])
        .arg(archive)
        .arg("-C")
        .arg(src_dir)
        .arg(".")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "tar failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn cache_bundle(cache_root: &Path, id: &str, version: &str, archive: &Path) -> String {
    let sha = sha256_file(archive).unwrap();
    let short = &sha["sha256:".len()..][..16];
    let dest = cache_root
        .join("contracts")
        .join(id)
        .join(format!("{version}-{short}"));
    fs::create_dir_all(&dest).unwrap();
    fs::copy(archive, dest.join("bundle.tar.gz")).unwrap();
    sha
}

#[test]
fn workspace_mode_default_when_no_pin_exists() {
    let repo = temp_dir("workspace-default");
    fs::create_dir_all(repo.join(".git")).unwrap();
    let summary = summarize_repo_contracts(&repo).unwrap();
    assert_eq!(summary.mode, ContractMode::Workspace);
    assert!(summary.contract_id.is_none());
    let report = verify_contracts(&repo, true, false, None, false).unwrap();
    assert!(report.ok);
    assert_eq!(report.mode, ContractMode::Workspace);
    let _ = fs::remove_dir_all(repo);
}

#[test]
fn polyrepo_artifact_verify_sync_drift_and_fixtures_end_to_end() {
    let _guard = ENV_LOCK.lock().unwrap();
    let work = temp_dir("e2e-artifact");
    let cache_root = work.join("cache");
    let repo = work.join("consumer");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join(".hachi")).unwrap();
    fs::create_dir_all(repo.join("src/generated")).unwrap();

    // 1. Build a deterministic contract bundle tarball.
    let bundle_src = work.join("bundle-src");
    fs::create_dir_all(bundle_src.join("fixtures/wire")).unwrap();
    fs::create_dir_all(bundle_src.join("kotlin")).unwrap();
    let ec_kt = bundle_src.join("kotlin/ErrorCodes.kt");
    fs::write(&ec_kt, "object ErrorCodes { const val NOT_FOUND = \"NOT_FOUND\" }\n").unwrap();
    let ec_sha = sha256_file(&ec_kt).unwrap();

    let fix_file = bundle_src.join("fixtures/wire/handshake_v2.json");
    fs::write(&fix_file, "{\"protocol_version\":2}\n").unwrap();
    let fix_sha = sha256_file(&fix_file).unwrap();
    let tree_sha = format!("sha256:{}", "a".repeat(64));

    let fix_manifest = FixturesManifestFile {
        schema_version: 1,
        tree_sha256: tree_sha.clone(),
        fixtures: vec![FixtureEntry {
            id: "wire/handshake_v2".into(),
            suite: "wire".into(),
            applies_to_languages: vec!["kotlin".into(), "rust".into()],
            sha256: fix_sha.clone(),
        }],
    };
    fs::write(
        bundle_src.join("fixtures/manifest.json"),
        serde_json::to_string_pretty(&fix_manifest).unwrap(),
    )
    .unwrap();

    let commit = "0123456789abcdef0123456789abcdef01234567".to_string();
    let mut files = BTreeMap::new();
    files.insert("kotlin/ErrorCodes.kt".into(), ec_sha.clone());
    let manifest = ContractBundleManifest {
        schema_version: 1,
        id: "demo-contracts".into(),
        version: "1.2.0".into(),
        git_commit: commit.clone(),
        seams: BundleSeams {
            wire: WireSeamWindow {
                current: 2,
                min_supported: 1,
            },
        },
        host_only_surfaces_excluded: true,
        surface_baseline_sha256: format!("sha256:{}", "b".repeat(64)),
        fixtures: Some(BundleFixturesIndex {
            tree_sha256: tree_sha.clone(),
            suites: BTreeMap::from([("wire".into(), vec!["wire/handshake_v2".into()])]),
        }),
        files,
    };
    let manifest_path = bundle_src.join("contract-manifest.json");
    fs::write(&manifest_path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
    let manifest_sha = sha256_file(&manifest_path).unwrap();

    let bundle_tgz = work.join("demo-contracts-1.2.0.tar.gz");
    make_tarball(&bundle_src, &bundle_tgz);
    let bundle_sha = cache_bundle(&cache_root, "demo-contracts", "1.2.0", &bundle_tgz);

    // 2. Build an upstream rust-sdk artifact bundle referencing the exact contract bundle digest.
    let up_src = work.join("upstream-src");
    fs::create_dir_all(&up_src).unwrap();
    let bind_file = up_src.join("demo_core.kt");
    fs::write(&bind_file, "// generated uniffi binding\n").unwrap();
    let bind_sha = sha256_file(&bind_file).unwrap();
    let up_commit = "fedcba9876543210fedcba9876543210fedcba98".to_string();
    let up_manifest = UpstreamArtifactManifest {
        schema_version: 1,
        id: "demo-core".into(),
        producer_target: "rust-sdk".into(),
        version: "1.2.0".into(),
        git_commit: up_commit.clone(),
        contract_version: "1.2.0".into(),
        contract_bundle_sha256: bundle_sha.clone(),
        seam: "uniffi".into(),
        seam_api_version: 1,
        bindings: BTreeMap::from([("demo_core.kt".into(), bind_sha.clone())]),
        binaries: BTreeMap::from([(
            "arm64-v8a".into(),
            BinaryAttestation {
                sha256: format!("sha256:{}", "c".repeat(64)),
                size_bytes: 1_000_000,
                max_budget_bytes: Some(16_777_216),
                page_alignment_bytes: Some(16384),
                debug_assertions: Some(false),
            },
        )]),
    };
    let up_manifest_path = up_src.join("upstream-artifact-manifest.json");
    fs::write(
        &up_manifest_path,
        serde_json::to_string_pretty(&up_manifest).unwrap(),
    )
    .unwrap();
    let up_manifest_sha = sha256_file(&up_manifest_path).unwrap();
    let up_tgz = work.join("demo-core-1.2.0.tar.gz");
    make_tarball(&up_src, &up_tgz);
    let up_bundle_sha = cache_bundle(&cache_root, "demo-core", "1.2.0", &up_tgz);

    // 3. Write .hachi/contracts.toml and committed generated files in consumer repo.
    fs::write(
        repo.join("src/generated/ErrorCodes.kt"),
        "object ErrorCodes { const val NOT_FOUND = \"NOT_FOUND\" }\n",
    )
    .unwrap();
    fs::write(
        repo.join("src/generated/demo_core.kt"),
        "// generated uniffi binding\n",
    )
    .unwrap();
    let pin_toml = format!(
        r#"schema_version = 1
mode = "artifact"

[contract]
id = "demo-contracts"
repository = "https://github.com/example/demo-contracts"
version = "1.2.0"
git_commit = "{commit}"
bundle_url = "https://github.com/example/demo-contracts/releases/download/v1.2.0/demo-contracts-1.2.0.tar.gz"
bundle_sha256 = "{bundle_sha}"
manifest_sha256 = "{manifest_sha}"

[policy]
allow_downgrade = false
min_supported_contract_version = "1.0.0"

[compatibility]
wire_protocol_version = 2
min_wire_protocol_version = 1

[fixtures]
required_suites = ["wire"]
fixtures_sha256 = "{tree_sha}"

[generated_files]
"src/generated/ErrorCodes.kt" = "kotlin/ErrorCodes.kt"

[[upstream_artifacts]]
id = "demo-core"
producer_target = "rust-sdk"
version = "1.2.0"
git_commit = "{up_commit}"
contract_version = "1.2.0"
contract_bundle_sha256 = "{bundle_sha}"
bundle_url = "https://github.com/example/demo-core/releases/download/v1.2.0/demo-core-1.2.0.tar.gz"
bundle_sha256 = "{up_bundle_sha}"
manifest_sha256 = "{up_manifest_sha}"
seam = "uniffi"
seam_api_version = 1

[upstream_artifacts.generated_files]
"src/generated/demo_core.kt" = "demo_core.kt"
"#
    );
    fs::write(repo.join(".hachi/contracts.toml"), &pin_toml).unwrap();

    // Point cache to temp cache root (offline).
    unsafe {
        std::env::set_var("HACHI_CACHE_DIR", &cache_root);
        std::env::remove_var("HACHI_CONTRACT_BUNDLE_PATH");
    }

    // 4. Sync to .contracts-cache/ + write neutral contracts.lock.json.
    let sync = fetch_or_sync(&repo, true, false, true, true).unwrap();
    assert!(sync.ok);
    assert!(sync.lock_written);
    assert!(repo.join("contracts.lock.json").is_file());
    assert!(repo.join(".contracts-cache/contract/contract-manifest.json").is_file());

    // 5. Verify strict-pin offline succeeds; unauthorized downgrade fails; authorized downgrade passes.
    let ok_verify = verify_contracts(&repo, true, true, Some("1.1.0"), false).unwrap();
    assert!(ok_verify.ok, "unexpected findings: {:?}", ok_verify.findings);

    let bad_downgrade = verify_contracts(&repo, true, true, Some("1.3.0"), false).unwrap();
    assert!(!bad_downgrade.ok);
    assert!(bad_downgrade.findings.iter().any(|f| f.code == "unauthorized_downgrade"));

    let ok_downgrade = verify_contracts(&repo, true, true, Some("1.3.0"), true).unwrap();
    assert!(ok_downgrade.ok);

    // 6. Drift check passes when synced, fails immediately on hand-edit!
    let drift_ok = check_drift(&repo, true, true).unwrap();
    assert!(drift_ok.ok);
    assert_eq!(drift_ok.checked_files, 2);

    fs::write(repo.join("src/generated/demo_core.kt"), "// hand edited\n").unwrap();
    let drift_bad = check_drift(&repo, true, true).unwrap();
    assert!(!drift_bad.ok);
    assert!(drift_bad.findings.iter().any(|f| f.code == "binding_drift"));

    // 7. Fixture conformance receipt: valid passes, missing fixture fails, stale version fails!
    let receipt_path = work.join("receipt.json");
    let good_receipt = ConformanceReceipt {
        schema_version: 1,
        contract_version: "1.2.0".into(),
        fixtures_sha256: tree_sha.clone(),
        language: "kotlin".into(),
        suites: vec!["wire".into()],
        results: vec![FixtureResult {
            id: "wire/handshake_v2".into(),
            fixture_sha256: fix_sha.clone(),
            passed: true,
        }],
    };
    fs::write(&receipt_path, serde_json::to_string_pretty(&good_receipt).unwrap()).unwrap();
    let fix_ok = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(fix_ok.ok);
    assert_eq!(fix_ok.passed_count, 1);

    let incomplete_receipt = ConformanceReceipt {
        results: vec![],
        ..good_receipt.clone()
    };
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&incomplete_receipt).unwrap(),
    )
    .unwrap();
    let fix_missing = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!fix_missing.ok);
    assert!(fix_missing.findings.iter().any(|f| f.code == "missing_fixture_result"));

    let stale_receipt = ConformanceReceipt {
        contract_version: "1.1.0".into(),
        ..good_receipt
    };
    fs::write(&receipt_path, serde_json::to_string_pretty(&stale_receipt).unwrap()).unwrap();
    let fix_stale = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!fix_stale.ok);
    assert!(fix_stale.findings.iter().any(|f| f.code == "stale_receipt_version"));

    unsafe {
        std::env::remove_var("HACHI_CACHE_DIR");
    }
    let _ = fs::remove_dir_all(work);
}

#[test]
fn verify_rejects_floating_semver_tampered_bundle_lock_drift_and_diamond_skew() {
    let _guard = ENV_LOCK.lock().unwrap();
    let work = temp_dir("negatives");
    let cache_root = work.join("cache");
    let repo = work.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join(".hachi")).unwrap();

    // 1. Floating SemVer (^1.2.0) and non-HTTPS URL rejected fail-closed.
    fs::write(
        repo.join(".hachi/contracts.toml"),
        r#"schema_version = 1
mode = "artifact"

[contract]
id = "demo-contracts"
version = "^1.2.0"
git_commit = "0123456789abcdef0123456789abcdef01234567"
bundle_url = "http://example.invalid/bundle.tar.gz"
bundle_sha256 = "sha256:0000000000000000000000000000000000000000000000000000000000000000"
manifest_sha256 = "sha256:0000000000000000000000000000000000000000000000000000000000000000"
"#,
    )
    .unwrap();
    let rep = verify_contracts(&repo, true, false, None, false).unwrap();
    assert!(!rep.ok);
    assert!(rep.findings.iter().any(|f| f.code == "invalid_semver"));
    assert!(rep.findings.iter().any(|f| f.code == "invalid_bundle_url"));

    // 2. Tampered tarball in cache fails closed before extraction.
    let fake_sha = format!("sha256:{}", "1".repeat(64));
    let m_sha = format!("sha256:{}", "2".repeat(64));
    let bad_dir = cache_root
        .join("contracts")
        .join("demo-contracts")
        .join(format!("1.2.0-{}", "1".repeat(16)));
    fs::create_dir_all(&bad_dir).unwrap();
    fs::write(bad_dir.join("bundle.tar.gz"), b"tampered bytes").unwrap();
    fs::write(
        repo.join(".hachi/contracts.toml"),
        format!(
            r#"schema_version = 1
mode = "artifact"

[contract]
id = "demo-contracts"
version = "1.2.0"
git_commit = "0123456789abcdef0123456789abcdef01234567"
bundle_url = "https://github.com/example/demo-contracts/releases/download/v1.2.0/bundle.tar.gz"
bundle_sha256 = "{fake_sha}"
manifest_sha256 = "{m_sha}"
"#
        ),
    )
    .unwrap();
    unsafe {
        std::env::set_var("HACHI_CACHE_DIR", &cache_root);
        std::env::remove_var("HACHI_CONTRACT_BUNDLE_PATH");
    }
    let tampered = verify_contracts(&repo, true, false, None, false).unwrap();
    assert!(!tampered.ok);
    assert!(
        tampered
            .findings
            .iter()
            .any(|f| f.code == "bundle_unavailable_or_tampered")
    );

    // 3. --strict-pin rejects HACHI_CONTRACT_BUNDLE_PATH override.
    unsafe {
        std::env::set_var("HACHI_CONTRACT_BUNDLE_PATH", &work);
    }
    let strict_err = verify_contracts(&repo, true, true, None, false).unwrap();
    assert!(!strict_err.ok);
    unsafe {
        std::env::remove_var("HACHI_CONTRACT_BUNDLE_PATH");
    }

    // 4. Diamond transitive digest skew fails closed.
    let other_sha = format!("sha256:{}", "9".repeat(64));
    fs::write(
        repo.join(".hachi/contracts.toml"),
        format!(
            r#"schema_version = 1
mode = "artifact"

[contract]
id = "demo-contracts"
version = "1.2.0"
git_commit = "0123456789abcdef0123456789abcdef01234567"
bundle_url = "https://github.com/example/demo-contracts/releases/download/v1.2.0/bundle.tar.gz"
bundle_sha256 = "{fake_sha}"
manifest_sha256 = "{m_sha}"

[[upstream_artifacts]]
id = "demo-core"
producer_target = "rust-sdk"
version = "1.2.0"
git_commit = "fedcba9876543210fedcba9876543210fedcba98"
contract_version = "1.2.0"
contract_bundle_sha256 = "{other_sha}"
bundle_url = "https://github.com/example/demo-core/releases/download/v1.2.0/core.tar.gz"
bundle_sha256 = "{fake_sha}"
manifest_sha256 = "{m_sha}"
seam = "uniffi"
seam_api_version = 1
"#
        ),
    )
    .unwrap();
    let diamond = verify_contracts(&repo, true, false, None, false).unwrap();
    assert!(!diamond.ok);
    assert!(diamond.findings.iter().any(|f| f.code == "diamond_digest_skew"));

    unsafe {
        std::env::remove_var("HACHI_CACHE_DIR");
    }
    let _ = fs::remove_dir_all(work);
}

#[test]
fn bidirectional_compat_checks_open_dtos_and_closed_records() {
    let dir = temp_dir("compat");
    let base_path = dir.join("base.json");
    let curr_path = dir.join("curr.json");

    let base = SurfaceSnapshot {
        schema_version: 1,
        surface_kind: "contracts".into(),
        version: "1.0.0".into(),
        seam_version: 1,
        min_seam_version: Some(1),
        host_only_surfaces_excluded: true,
        routes: BTreeMap::from([(
            "PATH_LOANS".into(),
            RouteSurface {
                method: "POST".into(),
                path: "/api/v1/loans".into(),
                request_dto: Some("CreateLoanRequest".into()),
                response_dto: Some("LoanResponse".into()),
            },
        )]),
        open_dtos: BTreeMap::from([(
            "CreateLoanRequest".into(),
            OpenDtoSurface {
                role: "request".into(),
                fields: BTreeMap::from([(
                    "book_id".into(),
                    FieldSurface {
                        ty: "String".into(),
                        required: true,
                    },
                )]),
            },
        )]),
        closed_records: BTreeMap::from([(
            "LoanRecord".into(),
            ClosedRecordSurface {
                fields: vec![ClosedFieldSurface {
                    name: "id".into(),
                    ty: "String".into(),
                }],
            },
        )]),
        open_enums: BTreeMap::from([("LoanStatus".into(), vec!["Active".into()])]),
        closed_enums: BTreeMap::from([("CoreState".into(), vec!["Ready".into()])]),
        route_rosters: BTreeMap::from([("action_kinds".into(), vec!["Tap".into(), "Done".into()])]),
        error_codes: BTreeMap::from([(
            "NOT_FOUND".into(),
            ErrorCodeSurface {
                http_status: Some(404),
                c_status: Some("NOT_FOUND".into()),
                retired: false,
            },
        )]),
        functions: BTreeMap::from([("sdk_api_version".into(), "() -> u32".into())]),
        foreign_callbacks: BTreeMap::from([(
            "HostClock".into(),
            BTreeMap::from([("now_ms".into(), "() -> i64".into())]),
        )]),
    };

    // 1. Additive minor bump: optional request field + appended roster entry + new error code.
    let mut additive = base.clone();
    additive.version = "1.1.0".into();
    additive
        .open_dtos
        .get_mut("CreateLoanRequest")
        .unwrap()
        .fields
        .insert(
            "note".into(),
            FieldSurface {
                ty: "Option<String>".into(),
                required: false,
            },
        );
    additive
        .route_rosters
        .get_mut("action_kinds")
        .unwrap()
        .push("Scroll".into());
    fs::write(&base_path, serde_json::to_string_pretty(&base).unwrap()).unwrap();
    fs::write(&curr_path, serde_json::to_string_pretty(&additive).unwrap()).unwrap();
    let rep = check_compat(&base_path, &curr_path).unwrap();
    assert!(rep.ok, "{:?}", rep.findings);
    assert_eq!(rep.classification, "additive");

    // 2. Forward breaking: adding a REQUIRED request field without Major+seam bump fails!
    let mut req_break = base.clone();
    req_break.version = "1.1.0".into();
    req_break
        .open_dtos
        .get_mut("CreateLoanRequest")
        .unwrap()
        .fields
        .insert(
            "branch_id".into(),
            FieldSurface {
                ty: "String".into(),
                required: true,
            },
        );
    fs::write(&curr_path, serde_json::to_string_pretty(&req_break).unwrap()).unwrap();
    let rep = check_compat(&base_path, &curr_path).unwrap();
    assert!(!rep.ok);
    assert!(rep.findings.iter().any(|f| f.code == "required_request_field_added"));

    // 3. Closed record breaking: adding a field to a closed record breaks in BOTH directions!
    let mut closed_break = base.clone();
    closed_break.version = "1.1.0".into();
    closed_break
        .closed_records
        .get_mut("LoanRecord")
        .unwrap()
        .fields
        .push(ClosedFieldSurface {
            name: "due_ms".into(),
            ty: "Option<i64>".into(),
        });
    fs::write(&curr_path, serde_json::to_string_pretty(&closed_break).unwrap()).unwrap();
    let rep = check_compat(&base_path, &curr_path).unwrap();
    assert!(!rep.ok);
    assert!(rep.findings.iter().any(|f| f.code == "closed_record_layout_changed"));

    // 4. Host-only route leak (/api/v1/staff/...) fails!
    let mut staff_leak = base.clone();
    staff_leak.version = "1.1.0".into();
    staff_leak.routes.insert(
        "PATH_STAFF_AUDIT".into(),
        RouteSurface {
            method: "GET".into(),
            path: "/api/v1/staff/audit".into(),
            request_dto: None,
            response_dto: None,
        },
    );
    fs::write(&curr_path, serde_json::to_string_pretty(&staff_leak).unwrap()).unwrap();
    let rep = check_compat(&base_path, &curr_path).unwrap();
    assert!(!rep.ok);
    assert!(rep.findings.iter().any(|f| f.code == "host_only_route_leak"));

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn tarball_extraction_rejects_symlinks_fail_closed() {
    let work = temp_dir("tar-symlink");
    let src = work.join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "hello").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", src.join("evil")).unwrap();
    let archive = work.join("bad.tar.gz");
    make_tarball(&src, &archive);
    let dst = work.join("out");
    let err = validate_and_extract_tarball(&archive, &dst).unwrap_err();
    assert!(
        err.to_string().contains("forbidden tar entry type"),
        "unexpected error: {err}"
    );
    let _ = fs::remove_dir_all(work);
}

#[test]
fn check_fixtures_rejects_typo_language_duplicates_empty_suites_and_mismatches() {
    let _guard = ENV_LOCK.lock().unwrap();
    let work = temp_dir("fixtures-hardening");
    let cache_root = work.join("cache");
    let repo = work.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join(".hachi")).unwrap();

    // Build a contract bundle with required suite "types" and two TypeScript-only fixtures.
    let bundle_src = work.join("bundle-src");
    fs::create_dir_all(bundle_src.join("fixtures/types")).unwrap();
    let f1_path = bundle_src.join("fixtures/types/loan_state.json");
    let f2_path = bundle_src.join("fixtures/types/error_envelope.json");
    fs::write(&f1_path, br#"{"kind":"loan_state","expected":"active"}"#).unwrap();
    fs::write(
        &f2_path,
        br#"{"kind":"error_envelope","expected":"LOAN_NOT_FOUND"}"#,
    )
    .unwrap();
    let f1_sha = sha256_file(&f1_path).unwrap();
    let f2_sha = sha256_file(&f2_path).unwrap();
    let tree_sha = format!("sha256:{}", "b".repeat(64));
    let fix_manifest = FixturesManifestFile {
        schema_version: 1,
        tree_sha256: tree_sha.clone(),
        fixtures: vec![
            FixtureEntry {
                id: "types/loan_state".into(),
                suite: "types".into(),
                applies_to_languages: vec!["typescript".into()],
                sha256: f1_sha.clone(),
            },
            FixtureEntry {
                id: "types/error_envelope".into(),
                suite: "types".into(),
                applies_to_languages: vec!["typescript".into()],
                sha256: f2_sha.clone(),
            },
        ],
    };
    fs::write(
        bundle_src.join("fixtures/manifest.json"),
        serde_json::to_string_pretty(&fix_manifest).unwrap(),
    )
    .unwrap();

    let contract_manifest = ContractBundleManifest {
        schema_version: 1,
        id: "demo-contracts".into(),
        version: "1.0.0".into(),
        git_commit: "0123456789abcdef0123456789abcdef01234567".into(),
        seams: BundleSeams {
            wire: WireSeamWindow {
                current: 1,
                min_supported: 1,
            },
        },
        host_only_surfaces_excluded: true,
        surface_baseline_sha256: String::new(),
        files: BTreeMap::new(),
        fixtures: Some(BundleFixturesIndex {
            tree_sha256: tree_sha.clone(),
            suites: BTreeMap::from([(
                "types".into(),
                vec!["types/loan_state".into(), "types/error_envelope".into()],
            )]),
        }),
    };
    let manifest_path = bundle_src.join("contract-manifest.json");
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&contract_manifest).unwrap(),
    )
    .unwrap();
    let manifest_sha = sha256_file(&manifest_path).unwrap();

    let bundle_tar = work.join("demo-contracts-1.0.0.tar.gz");
    make_tarball(&bundle_src, &bundle_tar);
    let bundle_sha = cache_bundle(&cache_root, "demo-contracts", "1.0.0", &bundle_tar);

    let write_pin = |lang_line: &str| {
        fs::write(
            repo.join(".hachi/contracts.toml"),
            format!(
                r#"schema_version = 1
mode = "artifact"

[contract]
id = "demo-contracts"
version = "1.0.0"
git_commit = "0123456789abcdef0123456789abcdef01234567"
bundle_url = "https://github.com/example/demo-contracts/releases/download/v1.0.0/bundle.tar.gz"
bundle_sha256 = "{bundle_sha}"
manifest_sha256 = "{manifest_sha}"

[compatibility]
wire_protocol_version = 1
min_wire_protocol_version = 1

[fixtures]
{lang_line}required_suites = ["types"]
fixtures_sha256 = "{tree_sha}"
"#
            ),
        )
        .unwrap();
    };
    write_pin("");

    unsafe {
        std::env::set_var("HACHI_CACHE_DIR", &cache_root);
        std::env::remove_var("HACHI_CONTRACT_BUNDLE_PATH");
    }

    // Sync writes canonical neutral path `.contracts-cache/contract/fixtures/manifest.json` + lock.
    let sync = fetch_or_sync(&repo, true, true, true, true).unwrap();
    assert!(sync.ok);
    assert!(
        repo.join(".contracts-cache/contract/fixtures/manifest.json")
            .is_file(),
        "sync must materialize fixtures at .contracts-cache/contract/fixtures/manifest.json"
    );

    let receipt_path = work.join("receipt.json");
    let valid_receipt = ConformanceReceipt {
        schema_version: 1,
        contract_version: "1.0.0".into(),
        fixtures_sha256: tree_sha.clone(),
        language: "typescript".into(),
        suites: vec!["types".into()],
        results: vec![
            FixtureResult {
                id: "types/loan_state".into(),
                fixture_sha256: f1_sha.clone(),
                passed: true,
            },
            FixtureResult {
                id: "types/error_envelope".into(),
                fixture_sha256: f2_sha.clone(),
                passed: true,
            },
        ],
    };
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&valid_receipt).unwrap(),
    )
    .unwrap();
    let ok_rep = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(ok_rep.ok, "valid receipt failed: {:?}", ok_rep.findings);
    assert_eq!(ok_rep.expected_count, 2);
    assert_eq!(ok_rep.passed_count, 2);

    // Regression (1): typo language "typescritp" with results: [] MUST FAIL (never 0/0 pass).
    let typo_lang = ConformanceReceipt {
        language: "typescritp".into(),
        results: vec![],
        ..valid_receipt.clone()
    };
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&typo_lang).unwrap(),
    )
    .unwrap();
    let r1 = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!r1.ok, "typo language must fail closed");
    assert!(
        r1.findings
            .iter()
            .any(|f| f.code == "unknown_receipt_language")
    );
    assert!(
        r1.findings
            .iter()
            .any(|f| f.code == "empty_required_suite_coverage")
    );

    // Regression (2): prepending a failed duplicate result MUST FAIL (no last-write-wins).
    let mut dup_fail = valid_receipt.clone();
    dup_fail.results.insert(
        0,
        FixtureResult {
            id: "types/loan_state".into(),
            fixture_sha256: f1_sha.clone(),
            passed: false,
        },
    );
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&dup_fail).unwrap(),
    )
    .unwrap();
    let r2 = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!r2.ok, "prepended failed duplicate must fail closed");
    assert!(
        r2.findings
            .iter()
            .any(|f| f.code == "duplicate_fixture_result")
    );
    assert!(r2.findings.iter().any(|f| f.code == "fixture_failed"));

    // Duplicate passing result ID must ALSO fail closed.
    let mut dup_pass = valid_receipt.clone();
    dup_pass.results.push(FixtureResult {
        id: "types/loan_state".into(),
        fixture_sha256: f1_sha.clone(),
        passed: true,
    });
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&dup_pass).unwrap(),
    )
    .unwrap();
    let r2b = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!r2b.ok, "duplicate passing ID must fail closed");
    assert!(
        r2b.findings
            .iter()
            .any(|f| f.code == "duplicate_fixture_result")
    );

    // Regression (3): empty suites: [] with both results MUST FAIL.
    let empty_suites = ConformanceReceipt {
        suites: vec![],
        ..valid_receipt.clone()
    };
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&empty_suites).unwrap(),
    )
    .unwrap();
    let r3 = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!r3.ok, "empty suites must fail closed");
    assert!(
        r3.findings
            .iter()
            .any(|f| f.code == "missing_receipt_suites")
    );
    assert!(
        r3.findings
            .iter()
            .any(|f| f.code == "missing_required_suite")
    );

    // Unexpected extra fixture ID + malformed digest MUST FAIL.
    let mut extra_bad = valid_receipt.clone();
    extra_bad.results.push(FixtureResult {
        id: "types/nonexistent".into(),
        fixture_sha256: "not-a-sha".into(),
        passed: true,
    });
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&extra_bad).unwrap(),
    )
    .unwrap();
    let r4 = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!r4.ok);
    assert!(
        r4.findings
            .iter()
            .any(|f| f.code == "unexpected_fixture_result")
    );
    assert!(
        r4.findings
            .iter()
            .any(|f| f.code == "malformed_fixture_result")
    );

    // Consumer config [fixtures].language + explicit caller --language / --suite enforcement.
    write_pin("language = \"typescript\"\n");
    fetch_or_sync(&repo, true, true, false, true).unwrap();
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&valid_receipt).unwrap(),
    )
    .unwrap();
    let r5_ok = check_fixtures_with_options(
        &repo,
        &receipt_path,
        true,
        true,
        Some("typescript"),
        &["types".into()],
    )
    .unwrap();
    assert!(r5_ok.ok, "unexpected findings: {:?}", r5_ok.findings);

    let r5_conflict = check_fixtures_with_options(
        &repo,
        &receipt_path,
        true,
        true,
        Some("rust"),
        &[],
    )
    .unwrap();
    assert!(!r5_conflict.ok);
    assert!(
        r5_conflict
            .findings
            .iter()
            .any(|f| f.code == "conflicting_expected_language")
    );

    let wrong_lang = ConformanceReceipt {
        language: "rust".into(),
        ..valid_receipt
    };
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&wrong_lang).unwrap(),
    )
    .unwrap();
    let r5_mismatch = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!r5_mismatch.ok);
    assert!(
        r5_mismatch
            .findings
            .iter()
            .any(|f| f.code == "receipt_language_mismatch")
    );

    unsafe {
        std::env::remove_var("HACHI_CACHE_DIR");
    }
    let _ = fs::remove_dir_all(work);
}

