//! Empirical tests for the optional local read-only Trakr code-intelligence bridge (S-74).
//!
//! Verifies:
//! 1. Zero disk writes on unindexed repos (never creates `.trakr/` or `.trakr/index.db`).
//! 2. Explicit opt-out (`HACHI_TRAKR=0`) and missing-binary (`unavailable`) resilience.
//! 3. Bounded timeout handling without hanging.
//! 4. Live health states against the real local `trakr` binary (when installed):
//!    - `available_unknown_freshness` (clean Git workspace without index provenance)
//!    - `stale` (`confidence: "low"` on repeated probes of edits, deletions and renames)
//!    - `available_unknown_freshness` (non-git workspace strictly capped at `confidence: "medium"`)
//!    - `unindexed` (empty `.trakr/index.db` with `files == 0`)
//!    - `read_only_unsupported` (empirical `chmod -R a-w` workspace -> zero writes, zero errors,
//!      zero `.trakr/spills/`)
//! 5. Spill-free guarantee under large symbol output (`--max-bytes 16777216`, zero `.trakr/spills/`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hachi::trakr_bridge::{
    ENV_HACHI_TRAKR, ENV_HACHI_TRAKR_BIN, ENV_HACHI_TRAKR_TIMEOUT_SECS, TrakrConfidence,
    TrakrHealth, diff_code_intelligence, has_local_index, probe_health, task_code_intelligence,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hachi-trakr-test-{name}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn clear_trakr_env() {
    unsafe {
        std::env::remove_var(ENV_HACHI_TRAKR);
        std::env::remove_var(ENV_HACHI_TRAKR_BIN);
        std::env::remove_var(ENV_HACHI_TRAKR_TIMEOUT_SECS);
    }
}

fn trakr_installed() -> bool {
    Command::new("trakr")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn git_init_and_commit(repo: &Path) {
    for args in [
        &["init", "-q"][..],
        &["config", "user.name", "Rusty"][..],
        &["config", "user.email", "rusty@example.com"][..],
        &["add", "."][..],
        &["commit", "-q", "-m", "feat: initial fixture"][..],
    ] {
        let out = Command::new("git")
            .current_dir(repo)
            .args(args)
            .output()
            .expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn chmod_recursive(path: &Path, mode: &str) {
    let out = Command::new("chmod")
        .args(["-R", mode])
        .arg(path)
        .output()
        .expect("chmod");
    assert!(
        out.status.success(),
        "chmod -R {mode} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn unindexed_repo_performs_zero_disk_writes_and_returns_none() {
    let _guard = ENV_LOCK.lock().unwrap();
    clear_trakr_env();

    let repo = temp_dir("unindexed");
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::write(
        repo.join("src/lib.rs"),
        "pub fn borrow_book() -> bool { true }\n",
    )
    .unwrap();

    assert!(!has_local_index(&repo));
    let probe = probe_health(&repo);
    assert_eq!(probe.status, TrakrHealth::Unindexed);
    assert_eq!(probe.confidence, TrakrConfidence::Low);
    assert!(
        !repo.join(".trakr").exists(),
        "probe_health must NEVER create .trakr/ on an unindexed repo"
    );

    assert!(
        task_code_intelligence(&repo, &["src/lib.rs"], &["borrow".into()]).is_none(),
        "unindexed repo must return None with zero overhead"
    );
    assert!(diff_code_intelligence(&repo, None).is_none());
    assert!(!repo.join(".trakr").exists());

    let _ = fs::remove_dir_all(repo);
}

#[test]
fn disabled_missing_binary_and_timeout_degrade_cleanly() {
    let _guard = ENV_LOCK.lock().unwrap();
    clear_trakr_env();

    let repo = temp_dir("resilience");
    fs::create_dir_all(repo.join(".trakr")).unwrap();
    fs::write(repo.join(".trakr/index.db"), b"placeholder").unwrap();

    // 1. Explicit opt-out via HACHI_TRAKR=0.
    unsafe {
        std::env::set_var(ENV_HACHI_TRAKR, "0");
    }
    assert!(!has_local_index(&repo));
    assert_eq!(probe_health(&repo).status, TrakrHealth::Disabled);
    assert!(task_code_intelligence(&repo, &[], &["loan".into()]).is_none());

    // 2. Missing binary degrades cleanly to Unavailable.
    clear_trakr_env();
    unsafe {
        std::env::set_var(ENV_HACHI_TRAKR_BIN, "/nonexistent/hachi-missing-trakr");
    }
    let missing = probe_health(&repo);
    assert_eq!(missing.status, TrakrHealth::Unavailable);

    // 3. Slow subprocess respects bounded timeout without hanging.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let slow = repo.join("slow-trakr.sh");
        fs::write(&slow, "#!/bin/sh\nsleep 10\n").unwrap();
        fs::set_permissions(&slow, fs::Permissions::from_mode(0o755)).unwrap();
        unsafe {
            std::env::set_var(ENV_HACHI_TRAKR_BIN, &slow);
            std::env::set_var(ENV_HACHI_TRAKR_TIMEOUT_SECS, "1");
        }
        let start = std::time::Instant::now();
        let timed_out = probe_health(&repo);
        let elapsed = start.elapsed();
        assert_eq!(timed_out.status, TrakrHealth::Unavailable);
        assert!(
            elapsed < Duration::from_secs(5),
            "bounded timeout took too long: {elapsed:?}"
        );
    }

    clear_trakr_env();
    let _ = fs::remove_dir_all(repo);
}

#[test]
fn live_trakr_five_states_readonly_and_spill_free() {
    let _guard = ENV_LOCK.lock().unwrap();
    clear_trakr_env();

    if !trakr_installed() {
        eprintln!("skipping live trakr test: `trakr` binary not installed in PATH");
        return;
    }

    // --- Case A: Indexed clean Git repo, doctor has no indexed revision ---
    let repo = temp_dir("live-git");
    fs::create_dir_all(repo.join("src")).unwrap();
    fs::write(
        repo.join("src/lib.rs"),
        r#"
pub fn checkout_book(member_id: u64) -> bool {
    validate_member(member_id)
}

pub fn validate_member(member_id: u64) -> bool {
    member_id > 0
}

#[test]
fn test_checkout_book() {
    assert!(checkout_book(7));
}
"#,
    )
    .unwrap();
    git_init_and_commit(&repo);

    let idx_out = Command::new("trakr")
        .args(["--root"])
        .arg(&repo)
        .args(["--json", "index"])
        .output()
        .expect("trakr index");
    assert!(
        idx_out.status.success(),
        "trakr index failed: {}",
        String::from_utf8_lossy(&idx_out.stderr)
    );

    let fresh = probe_health(&repo);
    assert_eq!(
        fresh.status,
        TrakrHealth::AvailableUnknownFreshness,
        "expected unknown freshness, got {fresh:?}"
    );
    assert_eq!(fresh.confidence, TrakrConfidence::Medium);
    assert!(fresh.revision.is_some());
    assert!(fresh.indexed_files >= 1);
    assert!(fresh.indexed_symbols >= 3);

    // Task code intelligence returns real symbols and zero spills.
    let task_intel = task_code_intelligence(&repo, &["src/lib.rs"], &["checkout".into()])
        .expect("indexed repo returns code_intelligence");
    assert_eq!(task_intel["source"], "trakr");
    assert_eq!(task_intel["status"], "available_unknown_freshness");
    assert_eq!(task_intel["provenance"], "Inferred");
    assert_eq!(task_intel["confidence"], "medium");
    let syms = task_intel["symbols"].as_array().unwrap();
    assert!(
        syms.iter().any(|s| s["name"] == "checkout_book"),
        "expected checkout_book symbol: {syms:?}"
    );
    assert!(
        !repo.join(".trakr/spills").exists(),
        "spill-free --max-bytes must never create .trakr/spills/"
    );

    // --- Case B: Empirical read-only workspace (`chmod -R a-w`) ---
    #[cfg(unix)]
    {
        chmod_recursive(&repo, "a-w");
        let ro_probe = probe_health(&repo);
        assert_eq!(
            ro_probe.status,
            TrakrHealth::ReadOnlyUnsupported,
            "chmod a-w workspace must degrade cleanly to read_only_unsupported: {ro_probe:?}"
        );
        assert_eq!(ro_probe.confidence, TrakrConfidence::Low);

        let ro_task = task_code_intelligence(&repo, &["src/lib.rs"], &["checkout".into()])
            .expect("returns status-only payload");
        assert_eq!(ro_task["status"], "read_only_unsupported");

        let ro_diff = diff_code_intelligence(&repo, None).expect("returns status-only diff");
        assert_eq!(ro_diff.probe.status, TrakrHealth::ReadOnlyUnsupported);
        assert!(!repo.join(".trakr/spills").exists());

        chmod_recursive(&repo, "u+w");
    }

    // --- Case C: Modified file -> stale (confidence: low) ---
    fs::write(
        repo.join("src/lib.rs"),
        r#"
pub fn checkout_book(member_id: u64) -> bool {
    validate_member(member_id)
}

pub fn validate_member(member_id: u64) -> bool {
    member_id > 0
}

pub fn return_book(loan_id: u64) -> bool {
    loan_id > 0 && checkout_book(loan_id)
}
"#,
    )
    .unwrap();
    let stale = probe_health(&repo);
    assert_eq!(
        stale.status,
        TrakrHealth::Stale,
        "expected Stale after modifying tracked file: {stale:?}"
    );
    assert_eq!(stale.confidence, TrakrConfidence::Low);
    assert_eq!(probe_health(&repo).status, TrakrHealth::Stale);
    assert_eq!(probe_health(&repo).status, TrakrHealth::Stale);

    // Diff code intelligence runs cleanly on unstaged edit and reports changed symbols.
    let diff = diff_code_intelligence(&repo, None).expect("diff intel");
    assert!(
        diff.changed_symbols
            .iter()
            .any(|s| s["name"] == "return_book"),
        "expected changed symbol return_book: {:?}",
        diff.changed_symbols
    );
    assert!(!repo.join(".trakr/spills").exists());

    let source = repo.join("src/lib.rs");
    let renamed = repo.join("src/new name.rs");
    fs::remove_file(&source).unwrap();
    assert_eq!(probe_health(&repo).status, TrakrHealth::Stale);
    let original = Command::new("git")
        .current_dir(&repo)
        .args(["show", "HEAD:src/lib.rs"])
        .output()
        .unwrap();
    assert!(original.status.success());
    fs::write(&renamed, original.stdout).unwrap();
    assert!(
        Command::new("git")
            .current_dir(&repo)
            .args(["add", "-A", "src"])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(probe_health(&repo).status, TrakrHealth::Stale);
    let _ = fs::remove_dir_all(repo);

    // --- Case D: Non-Git directory -> available_unknown_freshness (capped at medium) ---
    let nongit = temp_dir("live-nongit");
    fs::create_dir_all(nongit.join("src")).unwrap();
    // Generate enough functions to also test spill-free behavior under large output.
    let mut big_rs = String::new();
    for i in 0..120 {
        big_rs.push_str(&format!(
            "/// Documented helper function {i} for spill-free test coverage.\npub fn catalog_entry_{i}(input: u64) -> u64 {{ input + {i} }}\n"
        ));
    }
    fs::write(nongit.join("src/lib.rs"), &big_rs).unwrap();
    let idx_ng = Command::new("trakr")
        .args(["--root"])
        .arg(&nongit)
        .args(["--json", "index"])
        .output()
        .expect("trakr index nongit");
    assert!(idx_ng.status.success());

    let unknown = probe_health(&nongit);
    assert_eq!(
        unknown.status,
        TrakrHealth::AvailableUnknownFreshness,
        "non-git workspace must report available_unknown_freshness: {unknown:?}"
    );
    assert_eq!(
        unknown.confidence,
        TrakrConfidence::Medium,
        "unproven freshness must be capped at medium confidence"
    );

    let big_intel = task_code_intelligence(&nongit, &["src/lib.rs"], &["catalog".into()])
        .expect("non-git intel");
    assert_eq!(big_intel["confidence"], "medium");
    assert!(
        !nongit.join(".trakr/spills").exists(),
        "large symbol query must never create .trakr/spills/"
    );

    let _ = fs::remove_dir_all(nongit);

    // --- Case E: Empty .trakr/index.db (files == 0) -> unindexed ---
    let empty_idx = temp_dir("live-empty-index");
    let doc_out = Command::new("trakr")
        .args(["--root"])
        .arg(&empty_idx)
        .args(["--json", "doctor"])
        .output()
        .expect("trakr doctor creates empty db");
    assert!(doc_out.status.success());
    assert!(empty_idx.join(".trakr/index.db").is_file());
    let empty_probe = probe_health(&empty_idx);
    assert_eq!(empty_probe.status, TrakrHealth::Unindexed);

    let _ = fs::remove_dir_all(empty_idx);
}
