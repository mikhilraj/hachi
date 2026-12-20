//! Integration tests for cross-repository versioned contract artifacts (S-69).
use shared_serialization_infrastructure::serde_json;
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

// Compile the unmodified, locked standalone package. The integration-test
// binary adds a private fixture transport so no test can contact a service.
fn standalone_verifier(checkout: &Path, archives: &[(&str, &Path)]) -> std::process::Output {
    static FIXTURE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let fixture = FIXTURE.get_or_init(|| {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("contract-verifier");
        fs::create_dir_all(root.join("src/bin")).unwrap();
        let verifier = shared_archive_infrastructure::render_verifier(include_str!(
            "../crates/catalog/infrastructure/src/compile/scaffold/contract-verifier/main.rs.in"
        ));
        for (file, content) in [
            (
                "Cargo.toml",
                include_str!("../crates/catalog/infrastructure/src/compile/scaffold/contract-verifier/Cargo.toml.in"),
            ),
            (
                "Cargo.lock",
                include_str!("../crates/catalog/infrastructure/src/compile/scaffold/contract-verifier/Cargo.lock.in"),
            ),
            ("src/main.rs", verifier.as_str()),
        ] {
            fs::write(root.join(file), content).unwrap();
        }
        fs::write(
            root.join("src/bin/fixture.rs"),
            include_str!("contracts_artifact/fixture.rs"),
        )
        .unwrap();
        let output = Command::new(env!("CARGO"))
            .current_dir(&root)
            .args(["build", "--bins", "--offline", "--locked", "--jobs", "2"])
            .env("CARGO_TARGET_DIR", root.join("target"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        root.join("target/debug")
            .join(format!("fixture{}", std::env::consts::EXE_SUFFIX))
    });
    let mut command = Command::new(fixture);
    command.current_dir(checkout);
    for (url, archive) in archives {
        command.arg(url).arg(archive);
    }
    command.output().unwrap()
}

#[test]
fn standalone_verifier_requires_fresh_cache_and_verified_payloads() {
    let root = temp_dir("standalone-checks");
    let source = root.join("source");
    fs::create_dir(&source).unwrap();
    let manifest = source.join("contract-manifest.json");
    let archive = root.join("bundle.tar.gz");
    let url = "https://example.invalid/demo.tar.gz";
    let commit = "d".repeat(40);
    let data = serde_json::json!({
        "schema_version":1,"id":"demo","git_commit":commit,"version":"1.0.0",
        "host_only_surfaces_excluded":true,"seams":{"wire":{"min_supported":1,"current":2}}
    });
    fs::write(&manifest, data.to_string()).unwrap();
    make_tarball(&source, &archive);
    let check = |case: &str, field: &str, value: &str, error: &str| {
        let dir = root.join(case);
        fs::create_dir(&dir).unwrap();
        let mut lock = serde_json::json!({
            "schema_version":1,
            "contract":{"id":"demo","version":"1.0.0","git_commit":commit,"bundle_url":url,
                "manifest_sha256":sha256_file(&manifest).unwrap(),"bundle_sha256":sha256_file(&archive).unwrap()}
        });
        lock["contract"][field] = serde_json::json!(value);
        fs::write(dir.join("contracts.lock.json"), lock.to_string()).unwrap();
        if case == "existing" {
            fs::create_dir(dir.join(".contracts-cache")).unwrap();
        }
        let result = standalone_verifier(&dir, &[(url, &archive)]);
        assert!(!result.status.success(), "{case}");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(error),
            "{case}: {result:?}"
        );
    };
    check("existing", "id", "demo", ".contracts-cache");
    check("version", "version", "1.01.0", "invalid version");
    check(
        "url",
        "bundle_url",
        "http://example.invalid/demo.tar.gz",
        "invalid bundle URL",
    );
    check("id", "id", "../demo", "invalid path");
    check("digest", "bundle_sha256", "wrong", "digest mismatch");
    check("manifest", "manifest_sha256", "wrong", "digest mismatch");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("contract-manifest.json", source.join("link")).unwrap();
        make_tarball(&source, &archive);
        check("link", "id", "demo", "unexpected archive entry");
    }
    fs::remove_dir_all(root).unwrap();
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
fn contract_commands_read_only_the_selected_configuration_root() {
    let repo = temp_dir("config-root");
    let legacy = repo.join(".code-generation-config");
    fs::create_dir_all(&legacy).unwrap();
    fs::write(
        legacy.join("contracts.toml"),
        "schema_version=1\nmode='artifact'\n",
    )
    .unwrap();
    let summary = summarize_repo_contracts(&repo).unwrap();
    assert_eq!(summary.mode, ContractMode::Artifact);
    assert!(summary.pin_file.is_some());
    fs::create_dir(repo.join(".hachi")).unwrap();
    let summary = summarize_repo_contracts(&repo).unwrap();
    assert_eq!(summary.mode, ContractMode::Workspace);
    assert_eq!(summary.pin_file, None);
    let report = verify_contracts(&repo, true, true, None, false).unwrap();
    assert!(report.ok);
    assert_eq!(report.mode, ContractMode::Workspace);
    fs::write(legacy.join("contracts.toml"), "invalid TOML").unwrap();
    fs::write(repo.join(".hachi/contracts.toml"), "schema_version=1\n").unwrap();
    assert!(verify_contracts(&repo, true, true, None, false).unwrap().ok);
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn invalid_contract_entries_cannot_select_workspace_mode() {
    let repo = temp_dir("contract-entry-type");
    fs::create_dir(repo.join(".hachi")).unwrap();
    for relative in [".hachi/contracts.toml", "contracts.lock.json"] {
        let path = repo.join(relative);
        fs::create_dir(&path).unwrap();
        assert!(summarize_repo_contracts(&repo).is_err(), "{relative}");
        assert!(
            verify_contracts(&repo, true, true, None, false).is_err(),
            "{relative}"
        );
        fs::remove_dir(&path).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("missing", &path).unwrap();
            assert!(summarize_repo_contracts(&repo).is_err(), "{relative}");
            assert!(
                verify_contracts(&repo, true, true, None, false).is_err(),
                "{relative}"
            );
            fs::remove_file(&path).unwrap();
        }
    }
    fs::remove_dir_all(repo).unwrap();
}

#[cfg(unix)]
#[test]
fn contract_commands_propagate_parent_configuration_errors() {
    let repo = temp_dir("contract-config-link");
    let child = repo.join("crates");
    fs::create_dir(&child).unwrap();
    std::os::unix::fs::symlink("missing", repo.join(".hachi")).unwrap();
    assert!(summarize_repo_contracts(&child).is_err());
    assert!(verify_contracts(&child, true, true, None, false).is_err());
    fs::remove_dir_all(repo).unwrap();
}

#[test]
fn contract_summary_and_verification_reject_workspace_pins_beside_a_lock() {
    let repo = temp_dir("workspace-conflict");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::create_dir_all(repo.join(".hachi")).unwrap();
    let lock = serde_json::json!({"schema_version":1, "contract":{
        "id":"demo","version":"1.0.0","git_commit":"a".repeat(40),
        "bundle_url":"https://example.invalid/demo.tar.gz",
        "bundle_sha256":format!("sha256:{}", "b".repeat(64)),
        "manifest_sha256":format!("sha256:{}", "c".repeat(64))
    }});
    fs::write(repo.join("contracts.lock.json"), lock.to_string()).unwrap();
    assert_eq!(
        summarize_repo_contracts(&repo).unwrap().mode,
        ContractMode::Artifact
    );
    for mode in ["", "mode='workspace'"] {
        fs::write(
            repo.join(".hachi/contracts.toml"),
            format!("schema_version=1\n{mode}"),
        )
        .unwrap();
        let error = summarize_repo_contracts(&repo).unwrap_err();
        assert!(error.to_string().contains("workspace mode conflicts"));
        let report = verify_contracts(&repo, true, false, None, false).unwrap();
        assert!(!report.ok);
        assert_eq!(report.findings[0].code, "lock_parity_mismatch");
    }
    fs::remove_dir_all(repo).unwrap();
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
    fs::write(
        &ec_kt,
        "object ErrorCodes { const val NOT_FOUND = \"NOT_FOUND\" }\n",
    )
    .unwrap();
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
    fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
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

    // An artifact consumer is never ready for release without the neutral lock.
    let pin_path = repo.join(".hachi/contracts.toml");
    let lock_path = repo.join("contracts.lock.json");
    fs::create_dir_all(repo.join(".hachi/stack/_cross_target")).unwrap();
    for name in ["contracts-verify", "contracts-drift"] {
        let gate = hachi::query::run_gates(&repo, name, true).unwrap();
        assert!(!gate.passed, "{name} passed without lock");
        assert!(gate.command.ends_with("--strict-pin"));
        assert!(gate.stdout.contains("missing_neutral_lock"));
    }

    // 4. Sync to .contracts-cache/ + write neutral contracts.lock.json.
    let sync = fetch_or_sync(&repo, true, false, true, true).unwrap();
    assert!(sync.ok);
    assert!(sync.lock_written);
    assert!(repo.join("contracts.lock.json").is_file());
    assert!(
        repo.join(".contracts-cache/contract/contract-manifest.json")
            .is_file()
    );

    // The exported workflow has the same lock, projections, and no prefilled cache or Hachi config.
    let standalone = |name: &str, expected_api: u32| {
        let checkout = work.join(name);
        fs::create_dir_all(checkout.join("src/generated")).unwrap();
        for file in ["src/generated/ErrorCodes.kt", "src/generated/demo_core.kt"] {
            fs::copy(repo.join(file), checkout.join(file)).unwrap();
        }
        let mut lock: serde_json::Value =
            serde_json::from_slice(&fs::read(&lock_path).unwrap()).unwrap();
        lock["compatibility"]["uniffi_api_version"] = serde_json::json!(expected_api);
        fs::write(checkout.join("contracts.lock.json"), lock.to_string()).unwrap();
        let output = standalone_verifier(
            &checkout,
            &[
                (
                    lock["contract"]["bundle_url"].as_str().unwrap(),
                    &bundle_tgz,
                ),
                (
                    lock["upstream_artifacts"][0]["bundle_url"]
                        .as_str()
                        .unwrap(),
                    &up_tgz,
                ),
            ],
        );
        (checkout, output)
    };
    let (checkout, ok) = standalone("exported", 1);
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    for path in [
        "contract/kotlin/ErrorCodes.kt",
        "upstream/demo-core/demo_core.kt",
    ] {
        let path = Path::new(".contracts-cache").join(path);
        assert_eq!(
            fs::read(repo.join(&path)).unwrap(),
            fs::read(checkout.join(&path)).unwrap()
        );
    }
    let (_, bad) = standalone("incompatible", 9);
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("incompatible seam version"));

    // 5. Verify strict-pin offline succeeds; unauthorized downgrade fails; authorized downgrade passes.
    let ok_verify = verify_contracts(&repo, true, true, Some("1.1.0"), false).unwrap();
    assert!(
        ok_verify.ok,
        "unexpected findings: {:?}",
        ok_verify.findings
    );

    let bad_downgrade = verify_contracts(&repo, true, true, Some("1.3.0"), false).unwrap();
    assert!(!bad_downgrade.ok);
    assert!(
        bad_downgrade
            .findings
            .iter()
            .any(|f| f.code == "unauthorized_downgrade")
    );

    let ok_downgrade = verify_contracts(&repo, true, true, Some("1.3.0"), true).unwrap();
    assert!(ok_downgrade.ok);

    // Never overwrite a higher locked version without authorization. Simulate the
    // previous release by changing only the lock, then allow an intentional downgrade.
    let original_lock = fs::read_to_string(&lock_path).unwrap();
    let higher = original_lock.replace("1.2.0", "1.3.0");
    fs::write(&lock_path, &higher).unwrap();
    let update = || fetch_or_sync(&repo, true, true, true, true);
    assert!(update().unwrap_err().to_string().contains("downgrade"));
    assert_eq!(fs::read_to_string(&lock_path).unwrap(), higher);
    let cli_sync = Command::new(env!("CARGO_BIN_EXE_hachi"))
        .current_dir(&repo)
        .args([
            "--offline",
            "contracts",
            "sync",
            "--strict-pin",
            "--write-lock",
            "--allow-downgrade",
        ])
        .output()
        .unwrap();
    assert!(
        cli_sync.status.success(),
        "{}",
        String::from_utf8_lossy(&cli_sync.stderr)
    );
    assert_eq!(fs::read_to_string(&lock_path).unwrap(), original_lock);
    fs::write(&lock_path, &higher).unwrap();
    fs::write(
        &pin_path,
        pin_toml.replace("allow_downgrade = false", "allow_downgrade = true"),
    )
    .unwrap();
    assert!(update().unwrap().ok);
    fs::write(&pin_path, &pin_toml).unwrap();

    // A major upgrade must declare the wire and the upstream seam explicitly.
    let older = original_lock.replace("1.2.0", "0.9.0");
    fs::write(&lock_path, &older).unwrap();
    let major_pin = pin_toml.replace("[compatibility]", "[compatibility]\nuniffi_api_version = 1");
    let require_note =
        major_pin.replace("[policy]", "[policy]\nrequire_major_migration_note = true");
    for (candidate, missing) in [
        (pin_toml.clone(), "uniffi_api_version"),
        (
            major_pin.replace("wire_protocol_version = 2", ""),
            "wire_protocol_version",
        ),
        (require_note.clone(), "major_migration_note"),
        (
            require_note.replace("[policy]", "[policy]\nmajor_migration_note = '   '"),
            "major_migration_note",
        ),
    ] {
        fs::write(&pin_path, candidate).unwrap();
        assert!(update().unwrap_err().to_string().contains(missing));
        assert_eq!(fs::read_to_string(&lock_path).unwrap(), older);
    }
    fs::write(
        &pin_path,
        require_note.replace("[policy]", "[policy]\nmajor_migration_note = 'Use wire v2'"),
    )
    .unwrap();
    assert!(update().unwrap().ok);
    assert!(
        !fs::read_to_string(&lock_path)
            .unwrap()
            .contains("Use wire v2")
    );
    fs::write(&pin_path, &pin_toml).unwrap();
    fs::write(&lock_path, &original_lock).unwrap();
    let major = verify_contracts(&repo, true, true, Some("0.9.0"), false).unwrap();
    assert!(
        major
            .findings
            .iter()
            .any(|f| f.code == "missing_major_seam_pin")
    );

    // Dropped projection mappings must fail before exporting a lock-only consumer.
    let mut missing_map: serde_json::Value = serde_json::from_str(&original_lock).unwrap();
    missing_map["generated_files"] = serde_json::json!({});
    fs::write(&lock_path, missing_map.to_string()).unwrap();
    assert!(!verify_contracts(&repo, true, true, None, false).unwrap().ok);
    assert!(!check_drift(&repo, true, true).unwrap().ok);
    fs::write(&lock_path, &original_lock).unwrap();
    fs::remove_file(&pin_path).unwrap();
    let exported = check_drift(&repo, true, true).unwrap();
    assert!(exported.ok);
    assert_eq!(exported.checked_files, 2);

    // Neither a bad API expectation nor an invalid minimum can be synced.
    for incompatible in [
        pin_toml.replace("[compatibility]", "[compatibility]\nuniffi_api_version = 9"),
        pin_toml
            .replace("uniffi", "c-abi")
            .replace("[compatibility]", "[compatibility]\nc_abi_version = 9"),
        pin_toml.replace("uniffi", "wasm-runtime").replace(
            "[compatibility]",
            "[compatibility]\nwasm_runtime_api_version = 9",
        ),
        pin_toml.replace(
            "min_wire_protocol_version = 1",
            "min_wire_protocol_version = 3",
        ),
    ] {
        fs::write(&pin_path, incompatible).unwrap();
        assert!(update().unwrap_err().to_string().contains("incompatible"));
        assert_eq!(fs::read_to_string(&lock_path).unwrap(), original_lock);
    }

    // Even a correctly pinned archive can contain an invalid binary attestation.
    let mut invalid_binary = up_manifest.clone();
    invalid_binary.binaries.get_mut("arm64-v8a").unwrap().sha256 = "missing".into();
    fs::write(
        &up_manifest_path,
        serde_json::to_vec(&invalid_binary).unwrap(),
    )
    .unwrap();
    make_tarball(&up_src, &up_tgz);
    let invalid_sha = cache_bundle(&cache_root, "demo-core", "1.2.0", &up_tgz);
    fs::write(
        &pin_path,
        pin_toml
            .replace(&up_bundle_sha, &invalid_sha)
            .replace(&up_manifest_sha, &sha256_file(&up_manifest_path).unwrap()),
    )
    .unwrap();
    assert!(update().unwrap_err().to_string().contains("invalid sha256"));
    assert_eq!(fs::read_to_string(&lock_path).unwrap(), original_lock);

    // A correctly hashed upstream archive may still target a different contract.
    let mut skewed = up_manifest.clone();
    skewed.contract_bundle_sha256 = format!("sha256:{}", "9".repeat(64));
    fs::write(&up_manifest_path, serde_json::to_vec(&skewed).unwrap()).unwrap();
    make_tarball(&up_src, &up_tgz);
    let skewed_sha = cache_bundle(&cache_root, "demo-core", "1.2.0", &up_tgz);
    fs::write(
        &pin_path,
        pin_toml
            .replace(&up_bundle_sha, &skewed_sha)
            .replace(&up_manifest_sha, &sha256_file(&up_manifest_path).unwrap()),
    )
    .unwrap();
    assert!(
        update()
            .unwrap_err()
            .to_string()
            .contains("transitive contract digest")
    );
    assert_eq!(fs::read_to_string(&lock_path).unwrap(), original_lock);
    fs::write(&pin_path, &pin_toml).unwrap();

    // An intact manifest does not make a partially edited extraction valid.
    let extracted = Path::new(&sync.cache_dir).join("kotlin/ErrorCodes.kt");
    fs::write(&extracted, "incomplete").unwrap();
    assert!(!verify_contracts(&repo, true, true, None, false).unwrap().ok);
    assert!(update().is_err());
    assert_eq!(
        sha256_file(&repo.join(".contracts-cache/contract/kotlin/ErrorCodes.kt")).unwrap(),
        ec_sha
    );
    fs::copy(&ec_kt, &extracted).unwrap();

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
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&good_receipt).unwrap(),
    )
    .unwrap();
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
    assert!(
        fix_missing
            .findings
            .iter()
            .any(|f| f.code == "missing_fixture_result")
    );

    let stale_receipt = ConformanceReceipt {
        contract_version: "1.1.0".into(),
        ..good_receipt
    };
    fs::write(
        &receipt_path,
        serde_json::to_string_pretty(&stale_receipt).unwrap(),
    )
    .unwrap();
    let fix_stale = check_fixtures(&repo, &receipt_path, true, true).unwrap();
    assert!(!fix_stale.ok);
    assert!(
        fix_stale
            .findings
            .iter()
            .any(|f| f.code == "stale_receipt_version")
    );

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
    assert!(
        diamond
            .findings
            .iter()
            .any(|f| f.code == "diamond_digest_skew")
    );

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
    fs::write(
        &curr_path,
        serde_json::to_string_pretty(&req_break).unwrap(),
    )
    .unwrap();
    let rep = check_compat(&base_path, &curr_path).unwrap();
    assert!(!rep.ok);
    assert!(
        rep.findings
            .iter()
            .any(|f| f.code == "required_request_field_added")
    );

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
    fs::write(
        &curr_path,
        serde_json::to_string_pretty(&closed_break).unwrap(),
    )
    .unwrap();
    let rep = check_compat(&base_path, &curr_path).unwrap();
    assert!(!rep.ok);
    assert!(
        rep.findings
            .iter()
            .any(|f| f.code == "closed_record_layout_changed")
    );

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
    fs::write(
        &curr_path,
        serde_json::to_string_pretty(&staff_leak).unwrap(),
    )
    .unwrap();
    let rep = check_compat(&base_path, &curr_path).unwrap();
    assert!(!rep.ok);
    assert!(
        rep.findings
            .iter()
            .any(|f| f.code == "host_only_route_leak")
    );

    // A major + seam bump authorizes a closed record change but never a host leak.
    for (mut next, expected_ok) in [(closed_break, true), (staff_leak, false)] {
        next.version = "2.0.0".into();
        next.seam_version = 2;
        fs::write(&curr_path, serde_json::to_vec(&next).unwrap()).unwrap();
        assert_eq!(
            check_compat(&base_path, &curr_path).unwrap().ok,
            expected_ok
        );
    }

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn compatibility_enforces_minor_bumps_and_unconditional_publication_rules() {
    use serde_json::json;
    let dir = temp_dir("compat-rules");
    let baseline = dir.join("prev.json");
    let current = dir.join("next.json");
    let base = json!({
        "schema_version": 1, "surface_kind": "contracts", "version": "1.0.0",
        "seam_version": 1, "host_only_surfaces_excluded": true,
        "route_rosters": {"existing": ["first"]}
    });
    fs::write(&baseline, base.to_string()).unwrap();
    let test = |change: serde_json::Value, version: &str, seam: u32| {
        let mut next = base.clone();
        next.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        next["version"] = json!(version);
        next["seam_version"] = json!(seam);
        fs::write(&current, next.to_string()).unwrap();
        check_compat(&baseline, &current).unwrap()
    };
    for change in [
        json!({"routes":{"orders":{"method":"GET","path":"/api/v1/orders"}}}),
        json!({"open_enums":{"State":["Active","Unknown"]}}),
        json!({"route_rosters":{"existing":["first"],"new":["second"]}}),
    ] {
        assert!(!test(change.clone(), "1.0.1", 1).ok);
        assert!(test(change, "1.1.0", 1).ok);
    }
    let full: Vec<_> = (0..=255).map(|i| i.to_string()).collect();
    assert!(
        test(
            json!({"route_rosters":{"existing":["first"], "new":full}}),
            "1.1.0",
            1
        )
        .ok
    );
    let overflow: Vec<_> = (0..=256).map(|i| i.to_string()).collect();
    for (change, code) in [
        (
            json!({"host_only_surfaces_excluded": false}),
            "host_only_surface_leak",
        ),
        (
            json!({"route_rosters":{"existing":["first","first"]}}),
            "roster_duplicate",
        ),
        (
            json!({"route_rosters":{"existing":["first"],"new":["a","a"]}}),
            "roster_duplicate",
        ),
        (
            json!({"route_rosters":{"existing":["first"],"new":overflow}}),
            "roster_overflow",
        ),
    ] {
        let report = test(change, "2.0.0", 2);
        assert!(!report.ok);
        assert!(report.findings.iter().any(|f| f.code == code));
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn lock_only_drift_and_standalone_ci_agree_on_cache_mappings_and_fixture_metadata() {
    use serde_json::json;

    let _guard = ENV_LOCK.lock().unwrap();
    let work = temp_dir("standalone-parity");
    let cache = work.join("cache");
    let source = work.join("source");
    fs::create_dir(&source).unwrap();
    let projection = source.join("projection.txt");
    fs::write(&projection, "generated").unwrap();
    let manifest = source.join("contract-manifest.json");
    let archive = work.join("bundle.tar.gz");
    let url = "https://example.invalid/demo.tar.gz";
    let commit = "a".repeat(40);
    let tree = format!("sha256:{}", "b".repeat(64));
    let check = |case: &str,
                 patch: serde_json::Value,
                 index: serde_json::Value,
                 error: Option<&str>| {
        let checkout = work.join(case);
        fs::create_dir_all(checkout.join(".git")).unwrap();
        fs::copy(&projection, checkout.join("projection.txt")).unwrap();
        #[cfg(unix)]
        if case == "cache-alias" {
            std::os::unix::fs::symlink(".contracts-cache/contract", checkout.join("alias"))
                .unwrap();
        }
        let data = json!({
            "schema_version": 1, "id": "demo", "version": "1.0.0", "git_commit": commit,
            "host_only_surfaces_excluded": true, "seams": {"wire": {"current": 1, "min_supported": 1}},
            "fixtures": index, "files": {"projection.txt": sha256_file(&projection).unwrap()}
        });
        fs::write(&manifest, data.to_string()).unwrap();
        make_tarball(&source, &archive);
        let sha = cache_bundle(&cache, "demo", "1.0.0", &archive);
        let mut lock = json!({
            "schema_version": 1, "contract": {
                "id": "demo", "version": "1.0.0", "git_commit": commit,
                "bundle_url": url, "bundle_sha256": sha, "manifest_sha256": sha256_file(&manifest).unwrap()
            },
            "generated_files": {"projection.txt": "projection.txt"}
        });
        lock.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        fs::write(checkout.join("contracts.lock.json"), lock.to_string()).unwrap();
        let drift = || {
            let result = Command::new(env!("CARGO_BIN_EXE_hachi"))
                .current_dir(&checkout)
                .env("HACHI_CACHE_DIR", &cache)
                .env_remove("HACHI_CONTRACT_BUNDLE_PATH")
                .args(["--offline", "contracts", "check-drift", "--strict-pin"])
                .output()
                .unwrap();
            assert_eq!(
                result.status.success(),
                error.is_none(),
                "{case}: {result:?}"
            );
        };
        drift();
        let ci = standalone_verifier(&checkout, &[(url, &archive)]);
        assert_eq!(ci.status.success(), error.is_none(), "{case}: {ci:?}");
        if let Some(message) = error {
            assert!(
                String::from_utf8_lossy(&ci.stderr).contains(message),
                "{case}: {ci:?}"
            );
        }
        // Materializing the archive must never turn a missing projection into a valid one.
        drift();
    };
    let valid = json!({"tree_sha256": tree, "suites": {"wire": ["wire/v1"]}});
    check("omitted", json!({}), json!(null), None);
    check(
        "normal",
        json!({
            "fixtures": {"fixtures_sha256": tree, "required_suites": ["wire"], "language": null},
            "compatibility": {"wire_protocol_version": 1, "c_abi_version": null}
        }),
        valid.clone(),
        None,
    );
    check(
        "cache",
        json!({"generated_files": {"./.contracts-cache/contract/projection.txt": "projection.txt"}}),
        json!(null),
        Some("generated file inside cache"),
    );
    #[cfg(unix)]
    check(
        "cache-alias",
        json!({"generated_files": {"alias/projection.txt": "projection.txt"}}),
        json!(null),
        Some("generated file inside cache"),
    );
    check(
        "bad-suites",
        json!({"fixtures": {"required_suites": "wire"}}),
        valid.clone(),
        Some("invalid required suites"),
    );
    check(
        "bad-language",
        json!({"fixtures": {"language": 42}}),
        valid.clone(),
        Some("invalid fixture language"),
    );
    check(
        "unused-seam",
        json!({"compatibility": {"uniffi_api_version": "1"}}),
        valid,
        Some("invalid protocol version"),
    );
    check(
        "bad-index-suites",
        json!({}),
        json!({"tree_sha256": tree, "suites": {"wire": "wire/v1"}}),
        Some("invalid fixture suites"),
    );
    check(
        "matching-malformed",
        json!({"fixtures": {"fixtures_sha256": "bogus"}}),
        json!({"tree_sha256": "bogus"}),
        Some("invalid fixture digest"),
    );
    check(
        "unbound-malformed",
        json!({}),
        json!({"tree_sha256": "bogus"}),
        Some("invalid fixture digest"),
    );
    fs::remove_dir_all(work).unwrap();
}

#[test]
fn sync_preserves_previous_tree_on_overlap_copy_or_lock_failure() {
    let work = temp_dir("sync-rollback");
    let repo = work.join("repo");
    let old = repo.join(".contracts-cache/contract");
    let source = work.join("source");
    for path in [&old, &source, &repo.join(".hachi"), &repo.join(".git")] {
        fs::create_dir_all(path).unwrap();
    }
    let commit = "a".repeat(40);
    let digest = format!("sha256:{}", "b".repeat(64));
    let manifest = serde_json::json!({
        "schema_version": 1, "id": "demo", "version": "1.0.0", "git_commit": commit,
        "host_only_surfaces_excluded": true, "seams": {"wire": {"current": 1, "min_supported": 1}}
    });
    for dir in [&source, &old] {
        fs::write(dir.join("contract-manifest.json"), manifest.to_string()).unwrap();
    }
    fs::write(old.join("previous"), "untouched").unwrap();
    fs::write(
        repo.join(".hachi/contracts.toml"),
        format!(
            r#"schema_version = 1
mode = "artifact"
[contract]
id = "demo"
version = "1.0.0"
git_commit = "{commit}"
bundle_url = "https://example.invalid/demo.tar.gz"
bundle_sha256 = "{digest}"
manifest_sha256 = "{digest}"
"#
        ),
    )
    .unwrap();
    let run = |dir: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_hachi"))
            .current_dir(&repo)
            .env_remove("CI")
            .env("HACHI_CONTRACT_BUNDLE_PATH", dir)
            .args(["--offline", "contracts", "sync", "--write-lock"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(
            fs::read_to_string(old.join("previous")).unwrap(),
            "untouched"
        );
        assert!(!repo.join(".contracts-sync.tmp").exists());
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    assert!(run(&old).contains("overlaps sync destination"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(source.join("contract-manifest.json"), source.join("link"))
            .unwrap();
        assert!(run(&source).contains("refusing symlink"));
        fs::remove_file(source.join("link")).unwrap();
    }
    // Reject an invalid destination during preflight, before staging.
    fs::create_dir(repo.join("contracts.lock.json")).unwrap();
    assert!(run(&source).contains("contracts.lock.json"));
    fs::remove_dir_all(work).unwrap();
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

    let r5_conflict =
        check_fixtures_with_options(&repo, &receipt_path, true, true, Some("rust"), &[]).unwrap();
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
