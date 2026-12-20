//! Cross-repository versioned contract artifacts, neutral lockfiles, bidirectional compatibility
//! checks, binding drift detection, and shared fixture conformance verification (S-69).

mod archive;
mod convert;
mod publish;
mod repository;
mod wire;

pub use archive::{sha256_file, validate_and_extract_tarball};
use contracts_application as app;
pub use contracts_domain::policy::ENV_CONTRACT_BUNDLE_PATH;
pub use contracts_domain::{
    NEUTRAL_CACHE_DIR, NEUTRAL_LOCK_FILE, SemVer, is_valid_commit_sha, is_valid_sha256,
    validate_bundle_url,
};
use repository::Local;
pub use repository::summarize_repo_contracts;
use shared_kernel_domain::error::Result;
use std::path::Path;
pub use wire::*;

/// Fetch pinned contract and upstream artifact bundles into local cache (and optionally sync
/// into neutral `.contracts-cache/` and write `contracts.lock.json`).
pub fn fetch_or_sync(
    repo_dir: &Path,
    offline: bool,
    strict_pin: bool,
    sync_neutral: bool,
    write_lock: bool,
) -> Result<SyncReport> {
    fetch_or_sync_with_options(
        repo_dir,
        offline,
        strict_pin,
        sync_neutral,
        write_lock,
        false,
    )
}

/// Apply an explicit downgrade authorization only to the lock update it accompanies.
pub fn fetch_or_sync_with_options(
    repo_dir: &Path,
    offline: bool,
    strict_pin: bool,
    sync_neutral: bool,
    write_lock: bool,
    allow_downgrade: bool,
) -> Result<SyncReport> {
    app::fetch_or_sync(
        &Local::open(repo_dir),
        offline,
        strict_pin,
        sync_neutral,
        write_lock,
        allow_downgrade,
    )
    .map(Into::into)
}

/// Fail-closed verification of contract pins, neutral lockfile parity, downgrade policy,
/// bundle/manifest integrity, seam windows, and upstream transitive digests.
pub fn verify_contracts(
    repo_dir: &Path,
    offline: bool,
    strict_pin: bool,
    previous_version: Option<&str>,
    allow_downgrade_flag: bool,
) -> Result<VerifyReport> {
    app::verify(
        &Local::open(repo_dir),
        offline,
        strict_pin,
        previous_version,
        allow_downgrade_flag,
    )
    .map(Into::into)
}

/// Bidirectional compatibility checker covering open wire surfaces and closed ABI records.
pub fn check_compat(baseline_path: &Path, current_path: &Path) -> Result<CompatReport> {
    let base: SurfaceSnapshot =
        repository::json(baseline_path, &baseline_path.display().to_string())?;
    let current: SurfaceSnapshot =
        repository::json(current_path, &current_path.display().to_string())?;
    contracts_domain::compatibility::compare(base.into(), current.into()).map(Into::into)
}

/// Verify committed generated bindings and contract projections in a consumer repo against the
/// pinned verified contract & upstream artifact manifests (zero sibling checkout required).
pub fn check_drift(repo_dir: &Path, offline: bool, strict_pin: bool) -> Result<DriftReport> {
    app::check_drift(&Local::open(repo_dir), offline, strict_pin).map(Into::into)
}

/// Verify that a consumer conformance receipt covers 100% of applicable shared fixtures for the
/// pinned `contract_version` and `fixtures_sha256` with zero failures, duplicates, or silent skips.
pub fn check_fixtures(
    repo_dir: &Path,
    receipt_path: &Path,
    offline: bool,
    strict_pin: bool,
) -> Result<FixturesReport> {
    check_fixtures_with_options(repo_dir, receipt_path, offline, strict_pin, None, &[])
}

/// Same as [`check_fixtures`] with explicit caller-selected language and/or required suites.
pub fn check_fixtures_with_options(
    repo_dir: &Path,
    receipt_path: &Path,
    offline: bool,
    strict_pin: bool,
    caller_language: Option<&str>,
    caller_suites: &[String],
) -> Result<FixturesReport> {
    app::check_fixtures(
        &Local::open(repo_dir),
        receipt_path,
        offline,
        strict_pin,
        caller_language,
        caller_suites,
    )
    .map(Into::into)
}
