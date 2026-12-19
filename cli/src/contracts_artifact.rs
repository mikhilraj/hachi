//! Cross-repository versioned contract artifacts, neutral lockfiles, bidirectional compatibility
//! checks, binding drift detection, and shared fixture conformance verification (S-69).
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::cache::{cache_root, is_offline};
use crate::error::{HachiError, Result};
use crate::pin::discover_repo_root;

/// Environment variable allowing a local unreleased contract bundle directory in non-CI dev runs.
pub const ENV_CONTRACT_BUNDLE_PATH: &str = "HACHI_CONTRACT_BUNDLE_PATH";

/// Maximum permitted archive size (256 MiB) and entry count (4096) for bundle extraction.
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 4096;

/// Neutral git-ignored local directory synced with verified contract artifacts.
pub const NEUTRAL_CACHE_DIR: &str = ".contracts-cache";
/// Neutral Hachi-free root lockfile for exported consumer CI.
pub const NEUTRAL_LOCK_FILE: &str = "contracts.lock.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContractMode {
    Workspace,
    Artifact,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl SemVer {
    pub fn parse_exact(raw: &str) -> Result<Self> {
        let mut parts = raw.split('.');
        let parse_num = |s: Option<&str>| -> Result<u64> {
            let s = s.ok_or_else(|| {
                HachiError::InvalidManifest(format!(
                    "expected exact SemVer MAJOR.MINOR.PATCH, got '{raw}'"
                ))
            })?;
            if s.is_empty()
                || !s.bytes().all(|b| b.is_ascii_digit())
                || (s.len() > 1 && s.starts_with('0'))
            {
                return Err(HachiError::InvalidManifest(format!(
                    "expected exact SemVer MAJOR.MINOR.PATCH (no ranges, prereleases or leading zeros), got '{raw}'"
                )));
            }
            s.parse::<u64>().map_err(|_| {
                HachiError::InvalidManifest(format!("SemVer component overflow in '{raw}'"))
            })
        };
        let major = parse_num(parts.next())?;
        let minor = parse_num(parts.next())?;
        let patch = parse_num(parts.next())?;
        if parts.next().is_some() {
            return Err(HachiError::InvalidManifest(format!(
                "expected exact SemVer MAJOR.MINOR.PATCH, got '{raw}'"
            )));
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContractsPinManifest {
    pub schema_version: u32,
    #[serde(default = "default_mode")]
    pub mode: ContractMode,
    pub contract: Option<ContractPin>,
    #[serde(default)]
    pub policy: ContractPolicy,
    #[serde(default)]
    pub compatibility: ContractCompatibilityPin,
    #[serde(default)]
    pub fixtures: ContractFixturesPin,
    #[serde(default)]
    pub generated_files: BTreeMap<String, String>,
    #[serde(default)]
    pub upstream_artifacts: Vec<UpstreamArtifactPin>,
}

fn default_mode() -> ContractMode {
    ContractMode::Workspace
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ContractPin {
    pub id: String,
    #[serde(default)]
    pub repository: String,
    pub version: String,
    pub git_commit: String,
    pub bundle_url: String,
    pub bundle_sha256: String,
    pub manifest_sha256: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ContractPolicy {
    #[serde(default)]
    pub allow_downgrade: bool,
    #[serde(default)]
    pub require_major_migration_note: bool,
    pub min_supported_contract_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ContractCompatibilityPin {
    pub wire_protocol_version: Option<u32>,
    pub min_wire_protocol_version: Option<u32>,
    pub uniffi_api_version: Option<u32>,
    pub c_abi_version: Option<u32>,
    pub wasm_runtime_api_version: Option<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ContractFixturesPin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default)]
    pub required_suites: Vec<String>,
    pub fixtures_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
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
    #[serde(default)]
    pub generated_files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct NeutralContractsLock {
    pub schema_version: u32,
    pub contract: ContractPin,
    #[serde(default)]
    pub compatibility: ContractCompatibilityPin,
    #[serde(default)]
    pub fixtures: ContractFixturesPin,
    #[serde(default)]
    pub generated_files: BTreeMap<String, String>,
    #[serde(default)]
    pub upstream_artifacts: Vec<UpstreamArtifactPin>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContractBundleManifest {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    pub git_commit: String,
    pub seams: BundleSeams,
    #[serde(default = "default_true")]
    pub host_only_surfaces_excluded: bool,
    #[serde(default)]
    pub surface_baseline_sha256: String,
    #[serde(default)]
    pub fixtures: Option<BundleFixturesIndex>,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BundleSeams {
    pub wire: WireSeamWindow,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WireSeamWindow {
    pub current: u32,
    pub min_supported: u32,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BundleFixturesIndex {
    pub tree_sha256: String,
    #[serde(default)]
    pub suites: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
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
    #[serde(default)]
    pub bindings: BTreeMap<String, String>,
    #[serde(default)]
    pub binaries: BTreeMap<String, BinaryAttestation>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct BinaryAttestation {
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub max_budget_bytes: Option<u64>,
    #[serde(default)]
    pub page_alignment_bytes: Option<u64>,
    #[serde(default)]
    pub debug_assertions: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FixturesManifestFile {
    pub schema_version: u32,
    pub tree_sha256: String,
    pub fixtures: Vec<FixtureEntry>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FixtureEntry {
    pub id: String,
    pub suite: String,
    pub applies_to_languages: Vec<String>,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConformanceReceipt {
    pub schema_version: u32,
    pub contract_version: String,
    pub fixtures_sha256: String,
    pub language: String,
    pub suites: Vec<String>,
    pub results: Vec<FixtureResult>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FixtureResult {
    pub id: String,
    pub fixture_sha256: String,
    pub passed: bool,
}

/// Canonical API surface snapshot used for bidirectional compatibility checking.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SurfaceSnapshot {
    pub schema_version: u32,
    /// `"contracts" | "uniffi" | "c-abi" | "wasm-runtime"`
    pub surface_kind: String,
    pub version: String,
    pub seam_version: u32,
    #[serde(default)]
    pub min_seam_version: Option<u32>,
    #[serde(default = "default_true")]
    pub host_only_surfaces_excluded: bool,
    #[serde(default)]
    pub routes: BTreeMap<String, RouteSurface>,
    #[serde(default)]
    pub open_dtos: BTreeMap<String, OpenDtoSurface>,
    #[serde(default)]
    pub closed_records: BTreeMap<String, ClosedRecordSurface>,
    #[serde(default)]
    pub open_enums: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub closed_enums: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub route_rosters: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub error_codes: BTreeMap<String, ErrorCodeSurface>,
    #[serde(default)]
    pub functions: BTreeMap<String, String>,
    #[serde(default)]
    pub foreign_callbacks: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct RouteSurface {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub request_dto: Option<String>,
    #[serde(default)]
    pub response_dto: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct OpenDtoSurface {
    /// `"request" | "response" | "both"`
    pub role: String,
    pub fields: BTreeMap<String, FieldSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct FieldSurface {
    pub ty: String,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ClosedRecordSurface {
    /// Ordered fields — order and count are ABI-significant for closed records.
    pub fields: Vec<ClosedFieldSurface>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ClosedFieldSurface {
    pub name: String,
    pub ty: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct ErrorCodeSurface {
    pub http_status: Option<u16>,
    pub c_status: Option<String>,
    #[serde(default)]
    pub retired: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContractSummary {
    pub mode: ContractMode,
    pub pin_file: Option<String>,
    pub lock_file: Option<String>,
    pub contract_id: Option<String>,
    pub version: Option<String>,
    pub bundle_sha256: Option<String>,
    pub upstream_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub severity: &'static str,
    pub code: &'static str,
    pub direction: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerifyReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub contract_id: Option<String>,
    pub version: Option<String>,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
pub struct DriftReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub checked_files: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FixturesReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub expected_count: usize,
    pub passed_count: usize,
    pub findings: Vec<Finding>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncReport {
    pub ok: bool,
    pub mode: ContractMode,
    pub cache_dir: String,
    pub synced_dir: Option<String>,
    pub lock_written: bool,
}

/// Validate `sha256:<64 lowercase hex>` format.
pub fn is_valid_sha256(val: &str) -> bool {
    let Some(hex) = val.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Validate 40-char lowercase hex git commit SHA.
pub fn is_valid_commit_sha(val: &str) -> bool {
    val.len() == 40 && val.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Validate HTTPS release bundle URL (reusing `pin.rs`-grade security checks).
pub fn validate_bundle_url(url: &str) -> Result<()> {
    if !url.starts_with("https://")
        || url.starts_with('-')
        || url.contains('@')
        || url.contains('?')
        || url.contains('#')
        || url.chars().any(char::is_whitespace)
    {
        return Err(HachiError::InvalidManifest(format!(
            "invalid contract bundle_url '{url}': must be HTTPS without credentials, query, fragment or whitespace"
        )));
    }
    let rest = &url["https://".len()..];
    let Some((host, path)) = rest.split_once('/') else {
        return Err(HachiError::InvalidManifest(format!(
            "invalid contract bundle_url '{url}': missing archive path"
        )));
    };
    if host.is_empty() || path.is_empty() {
        return Err(HachiError::InvalidManifest(format!(
            "invalid contract bundle_url '{url}': empty host or path"
        )));
    }
    Ok(())
}

/// Compute `sha256:<64 hex>` digest of a file on disk.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).map_err(|source| HachiError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|source| HachiError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("sha256:{:x}", hasher.finalize()))
}

fn find_pin_path(repo_root: &Path) -> Option<PathBuf> {
    for cfg in [".hachi", ".code-generation-config"] {
        let candidate = repo_root.join(cfg).join("contracts.toml");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_lock_path(repo_root: &Path) -> Option<PathBuf> {
    let candidate = repo_root.join(NEUTRAL_LOCK_FILE);
    candidate.is_file().then_some(candidate)
}

/// Inspect a repository's contract mode and pin summary without network I/O.
pub fn summarize_repo_contracts(repo_dir: &Path) -> Result<ContractSummary> {
    let root = discover_repo_root(repo_dir).unwrap_or_else(|_| repo_dir.to_path_buf());
    let pin_path = find_pin_path(&root);
    let lock_path = find_lock_path(&root);
    let pin_rel = pin_path
        .as_ref()
        .and_then(|p| p.strip_prefix(&root).ok())
        .map(|p| p.display().to_string());
    let lock_rel = lock_path
        .as_ref()
        .and_then(|p| p.strip_prefix(&root).ok())
        .map(|p| p.display().to_string());

    if let Some(pin_p) = pin_path {
        let pin = load_pin_file(&pin_p)?;
        return Ok(ContractSummary {
            mode: pin.mode,
            pin_file: pin_rel,
            lock_file: lock_rel,
            contract_id: pin.contract.as_ref().map(|c| c.id.clone()),
            version: pin.contract.as_ref().map(|c| c.version.clone()),
            bundle_sha256: pin.contract.as_ref().map(|c| c.bundle_sha256.clone()),
            upstream_count: pin.upstream_artifacts.len(),
        });
    }
    if let Some(lock_p) = lock_path {
        let lock = load_lock_file(&lock_p)?;
        return Ok(ContractSummary {
            mode: ContractMode::Artifact,
            pin_file: None,
            lock_file: lock_rel,
            contract_id: Some(lock.contract.id),
            version: Some(lock.contract.version),
            bundle_sha256: Some(lock.contract.bundle_sha256),
            upstream_count: lock.upstream_artifacts.len(),
        });
    }
    Ok(ContractSummary {
        mode: ContractMode::Workspace,
        pin_file: None,
        lock_file: None,
        contract_id: None,
        version: None,
        bundle_sha256: None,
        upstream_count: 0,
    })
}

fn load_pin_file(path: &Path) -> Result<ContractsPinManifest> {
    let text = fs::read_to_string(path).map_err(|source| HachiError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    toml::from_str(&text)
        .map_err(|e| HachiError::InvalidManifest(format!("{}: {e}", path.display())))
}

fn load_lock_file(path: &Path) -> Result<NeutralContractsLock> {
    let text = fs::read_to_string(path).map_err(|source| HachiError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_str(&text)
        .map_err(|e| HachiError::InvalidManifest(format!("{}: {e}", path.display())))
}

fn load_effective_pin(
    repo_root: &Path,
) -> Result<(Option<ContractsPinManifest>, Option<NeutralContractsLock>)> {
    let pin = find_pin_path(repo_root)
        .map(|p| load_pin_file(&p))
        .transpose()?;
    let lock = find_lock_path(repo_root)
        .map(|p| load_lock_file(&p))
        .transpose()?;
    Ok((pin, lock))
}

fn is_ci_env() -> bool {
    matches!(
        env::var("CI").ok().as_deref(),
        Some("true" | "1" | "TRUE" | "yes")
    )
}

fn contract_cache_dir(id: &str, version: &str, bundle_sha256: &str) -> Result<PathBuf> {
    let short = bundle_sha256
        .strip_prefix("sha256:")
        .unwrap_or(bundle_sha256)
        .chars()
        .take(16)
        .collect::<String>();
    Ok(cache_root()?
        .join("contracts")
        .join(id)
        .join(format!("{version}-{short}")))
}

fn check_safe_rel_path(raw: &str) -> Result<PathBuf> {
    let p = Path::new(raw);
    if p.is_absolute() {
        return Err(HachiError::PathEscape(format!(
            "absolute path forbidden in contract archive or manifest: '{raw}'"
        )));
    }
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(HachiError::PathEscape(format!(
                    "traversal component forbidden in contract path: '{raw}'"
                )));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(HachiError::InvalidManifest(format!(
            "empty relative path '{raw}'"
        )));
    }
    Ok(clean)
}

/// Inspect a `.tar.gz` archive with `tar -tvzf` and reject symlinks, hardlinks, devices,
/// traversal, absolute paths, and entry/size caps before extracting.
pub fn validate_and_extract_tarball(archive: &Path, dest: &Path) -> Result<()> {
    let list = Command::new("tar")
        .args(["-tvzf"])
        .arg(archive)
        .output()
        .map_err(|source| HachiError::Io {
            path: archive.to_path_buf(),
            source,
        })?;
    if !list.status.success() {
        return Err(HachiError::InvalidManifest(format!(
            "tar inspection failed for {}: {}",
            archive.display(),
            String::from_utf8_lossy(&list.stderr)
        )));
    }
    let stdout = String::from_utf8_lossy(&list.stdout);
    let mut entries = 0usize;
    let mut total_bytes = 0u64;
    for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
        entries += 1;
        if entries > MAX_ARCHIVE_ENTRIES {
            return Err(HachiError::InvalidManifest(format!(
                "archive {} exceeds max entry count ({MAX_ARCHIVE_ENTRIES})",
                archive.display()
            )));
        }
        let kind = line.chars().next().unwrap_or('?');
        if !matches!(kind, '-' | 'd') {
            return Err(HachiError::PathEscape(format!(
                "forbidden tar entry type '{kind}' in {}: {line}",
                archive.display()
            )));
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if let Some(size) = parts.get(4).and_then(|s| s.parse::<u64>().ok()) {
            total_bytes = total_bytes.saturating_add(size);
            if total_bytes > MAX_ARCHIVE_BYTES {
                return Err(HachiError::InvalidManifest(format!(
                    "archive {} exceeds max uncompressed size ({MAX_ARCHIVE_BYTES} bytes)",
                    archive.display()
                )));
            }
        }
        if let Some(name) = parts.last() {
            let trimmed = name.trim_end_matches('/');
            if !trimmed.is_empty() && trimmed != "." {
                check_safe_rel_path(trimmed)?;
            }
        }
    }
    fs::create_dir_all(dest).map_err(|source| HachiError::Io {
        path: dest.to_path_buf(),
        source,
    })?;
    let extract = Command::new("tar")
        .args(["-xzf"])
        .arg(archive)
        .arg("-C")
        .arg(dest)
        .output()
        .map_err(|source| HachiError::Io {
            path: archive.to_path_buf(),
            source,
        })?;
    if !extract.status.success() {
        return Err(HachiError::InvalidManifest(format!(
            "tar extraction failed for {}: {}",
            archive.display(),
            String::from_utf8_lossy(&extract.stderr)
        )));
    }
    Ok(())
}

fn download_https(url: &str, dest: &Path) -> Result<()> {
    validate_bundle_url(url)?;
    let out = Command::new("curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--output",
        ])
        .arg(dest)
        .arg(url)
        .output()
        .map_err(|source| HachiError::Io {
            path: dest.to_path_buf(),
            source,
        })?;
    if !out.status.success() {
        return Err(HachiError::InvalidManifest(format!(
            "failed to download {url}: {}",
            String::from_utf8_lossy(&out.stderr)
        )));
    }
    Ok(())
}

struct BundleRef<'a> {
    id: &'a str,
    version: &'a str,
    url: &'a str,
    expected_bundle_sha256: &'a str,
    expected_manifest_sha256: &'a str,
    manifest_name: &'a str,
}

fn ensure_bundle_extracted(
    bundle: BundleRef<'_>,
    offline: bool,
    strict_pin: bool,
) -> Result<PathBuf> {
    let BundleRef {
        id,
        version,
        url,
        expected_bundle_sha256,
        expected_manifest_sha256,
        manifest_name,
    } = bundle;
    if let Ok(local_override) = env::var(ENV_CONTRACT_BUNDLE_PATH)
        && !local_override.trim().is_empty()
    {
        if strict_pin || is_ci_env() {
            return Err(HachiError::InvalidArgument(format!(
                "{ENV_CONTRACT_BUNDLE_PATH} is forbidden when --strict-pin or CI=true is active (S-69)"
            )));
        }
        let p = PathBuf::from(local_override);
        if p.join(manifest_name).is_file() {
            return Ok(p);
        }
        return Err(HachiError::NotFound(format!(
            "{ENV_CONTRACT_BUNDLE_PATH} does not contain {manifest_name}: {}",
            p.display()
        )));
    }

    let cache_dir = contract_cache_dir(id, version, expected_bundle_sha256)?;
    let extracted_dir = cache_dir.join("extracted");
    let manifest_path = extracted_dir.join(manifest_name);
    if manifest_path.is_file() {
        let actual_manifest = sha256_file(&manifest_path)?;
        if actual_manifest != expected_manifest_sha256 {
            return Err(HachiError::IntegrityMismatch {
                version: format!("{id}@{version}"),
                expected: expected_manifest_sha256.to_owned(),
                actual: actual_manifest,
            });
        }
        return Ok(extracted_dir);
    }

    let archive_path = cache_dir.join("bundle.tar.gz");
    if !archive_path.is_file() {
        if offline || is_offline(false) {
            return Err(HachiError::OfflineCacheMiss {
                version: format!("{id}@{version}"),
                cache_dir,
            });
        }
        fs::create_dir_all(&cache_dir).map_err(|source| HachiError::Io {
            path: cache_dir.clone(),
            source,
        })?;
        let tmp_archive = cache_dir.join("bundle.tar.gz.tmp");
        download_https(url, &tmp_archive)?;
        let actual_bundle = sha256_file(&tmp_archive)?;
        if actual_bundle != expected_bundle_sha256 {
            let _ = fs::remove_file(&tmp_archive);
            return Err(HachiError::IntegrityMismatch {
                version: format!("{id}@{version}"),
                expected: expected_bundle_sha256.to_owned(),
                actual: actual_bundle,
            });
        }
        fs::rename(&tmp_archive, &archive_path).map_err(|source| HachiError::Io {
            path: archive_path.clone(),
            source,
        })?;
    } else {
        let actual_bundle = sha256_file(&archive_path)?;
        if actual_bundle != expected_bundle_sha256 {
            return Err(HachiError::IntegrityMismatch {
                version: format!("{id}@{version}"),
                expected: expected_bundle_sha256.to_owned(),
                actual: actual_bundle,
            });
        }
    }

    let tmp_extract = cache_dir.join("extracted.tmp");
    if tmp_extract.exists() {
        let _ = fs::remove_dir_all(&tmp_extract);
    }
    validate_and_extract_tarball(&archive_path, &tmp_extract)?;
    let tmp_manifest = tmp_extract.join(manifest_name);
    if !tmp_manifest.is_file() {
        let _ = fs::remove_dir_all(&tmp_extract);
        return Err(HachiError::InvalidManifest(format!(
            "bundle {id}@{version} missing required {manifest_name}"
        )));
    }
    let actual_manifest = sha256_file(&tmp_manifest)?;
    if actual_manifest != expected_manifest_sha256 {
        let _ = fs::remove_dir_all(&tmp_extract);
        return Err(HachiError::IntegrityMismatch {
            version: format!("{id}@{version}"),
            expected: expected_manifest_sha256.to_owned(),
            actual: actual_manifest,
        });
    }
    fs::rename(&tmp_extract, &extracted_dir).map_err(|source| HachiError::Io {
        path: extracted_dir.clone(),
        source,
    })?;
    Ok(extracted_dir)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).map_err(|source| HachiError::Io {
        path: dst.to_path_buf(),
        source,
    })?;
    for entry in fs::read_dir(src).map_err(|source| HachiError::Io {
        path: src.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| HachiError::Io {
            path: src.to_path_buf(),
            source,
        })?;
        let ty = entry.file_type().map_err(|source| HachiError::Io {
            path: entry.path(),
            source,
        })?;
        if ty.is_symlink() {
            return Err(HachiError::PathEscape(format!(
                "refusing symlink during contract sync: {}",
                entry.path().display()
            )));
        }
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), &target).map_err(|source| HachiError::Io {
                path: target,
                source,
            })?;
        }
    }
    Ok(())
}

fn validate_pin_structure(pin: &ContractsPinManifest, findings: &mut Vec<Finding>) {
    if pin.schema_version != 1 {
        findings.push(Finding {
            severity: "error",
            code: "invalid_schema_version",
            direction: "pin",
            message: format!("contracts.toml schema_version must be 1, got {}", pin.schema_version),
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
    for (idx, u) in pin.upstream_artifacts.iter().enumerate() {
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
                message: format!("upstream_artifacts[{idx}].git_commit must be 40 lowercase hex chars"),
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
                    message: format!("upstream_artifacts[{idx}].{label} must match sha256:<64 hex>"),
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
        if let (Ok(u_cv), Some(c_v)) = (SemVer::parse_exact(&u.contract_version), &parsed_ver) {
            let strict_lockstep = matches!(u.seam.as_str(), "uniffi" | "wasm-runtime");
            if strict_lockstep && u_cv != *c_v {
                findings.push(Finding {
                    severity: "error",
                    code: "diamond_version_skew",
                    direction: "upstream",
                    message: format!(
                        "upstream_artifacts[{idx}] ({}) seam '{}' requires exact contract_version match ({} != {})",
                        u.id, u.seam, u.contract_version, contract.version
                    ),
                });
            } else if u_cv.major != c_v.major {
                findings.push(Finding {
                    severity: "error",
                    code: "diamond_version_skew",
                    direction: "upstream",
                    message: format!(
                        "upstream_artifacts[{idx}] ({}) contract_version major mismatch ({} vs {})",
                        u.id, u.contract_version, contract.version
                    ),
                });
            }
        }
    }
}

fn check_pin_lock_parity(
    pin: &ContractsPinManifest,
    lock: &NeutralContractsLock,
    findings: &mut Vec<Finding>,
) {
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
            message: "contracts.lock.json compatibility pins disagree with .hachi/contracts.toml".into(),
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
            message: "contracts.lock.json upstream_artifacts disagree with .hachi/contracts.toml".into(),
        });
    }
}

/// Fetch pinned contract and upstream artifact bundles into local cache (and optionally sync
/// into neutral `.contracts-cache/` and write `contracts.lock.json`).
pub fn fetch_or_sync(
    repo_dir: &Path,
    offline: bool,
    strict_pin: bool,
    sync_neutral: bool,
    write_lock: bool,
) -> Result<SyncReport> {
    let root = discover_repo_root(repo_dir).unwrap_or_else(|_| repo_dir.to_path_buf());
    let (pin_opt, lock_opt) = load_effective_pin(&root)?;
    let pin = match (pin_opt, lock_opt) {
        (Some(p), _) => p,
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
        (None, None) => {
            return Ok(SyncReport {
                ok: true,
                mode: ContractMode::Workspace,
                cache_dir: String::new(),
                synced_dir: None,
                lock_written: false,
            });
        }
    };
    if pin.mode == ContractMode::Workspace {
        return Ok(SyncReport {
            ok: true,
            mode: ContractMode::Workspace,
            cache_dir: String::new(),
            synced_dir: None,
            lock_written: false,
        });
    }
    let mut findings = Vec::new();
    validate_pin_structure(&pin, &mut findings);
    if !findings.is_empty() {
        return Err(HachiError::InvalidManifest(
            findings
                .into_iter()
                .map(|f| f.message)
                .collect::<Vec<_>>()
                .join("; "),
        ));
    }
    let c = pin.contract.as_ref().unwrap();
    let extracted = ensure_bundle_extracted(
        BundleRef {
            id: &c.id,
            version: &c.version,
            url: &c.bundle_url,
            expected_bundle_sha256: &c.bundle_sha256,
            expected_manifest_sha256: &c.manifest_sha256,
            manifest_name: "contract-manifest.json",
        },
        offline,
        strict_pin,
    )?;

    let mut upstream_dirs = Vec::new();
    for u in &pin.upstream_artifacts {
        let u_dir = ensure_bundle_extracted(
            BundleRef {
                id: &u.id,
                version: &u.version,
                url: &u.bundle_url,
                expected_bundle_sha256: &u.bundle_sha256,
                expected_manifest_sha256: &u.manifest_sha256,
                manifest_name: "upstream-artifact-manifest.json",
            },
            offline,
            strict_pin,
        )?;
        upstream_dirs.push((u.id.clone(), u_dir));
    }

    let mut synced_dir = None;
    if sync_neutral {
        let target_dir = root.join(NEUTRAL_CACHE_DIR);
        if target_dir.exists() {
            fs::remove_dir_all(&target_dir).map_err(|source| HachiError::Io {
                path: target_dir.clone(),
                source,
            })?;
        }
        copy_dir_recursive(&extracted, &target_dir.join("contract"))?;
        for (uid, udir) in upstream_dirs {
            copy_dir_recursive(&udir, &target_dir.join("upstream").join(uid))?;
        }
        synced_dir = Some(target_dir.display().to_string());
    }

    let mut lock_written = false;
    if write_lock {
        let lock = NeutralContractsLock {
            schema_version: 1,
            contract: c.clone(),
            compatibility: pin.compatibility.clone(),
            fixtures: pin.fixtures.clone(),
            generated_files: pin.generated_files.clone(),
            upstream_artifacts: pin.upstream_artifacts.clone(),
        };
        let json = serde_json::to_string_pretty(&lock)
            .map_err(|e| HachiError::InvalidManifest(e.to_string()))?
            + "\n";
        let lock_path = root.join(NEUTRAL_LOCK_FILE);
        fs::write(&lock_path, json).map_err(|source| HachiError::Io {
            path: lock_path,
            source,
        })?;
        lock_written = true;
    }

    Ok(SyncReport {
        ok: true,
        mode: ContractMode::Artifact,
        cache_dir: extracted.display().to_string(),
        synced_dir,
        lock_written,
    })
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
    let root = discover_repo_root(repo_dir).unwrap_or_else(|_| repo_dir.to_path_buf());
    let (pin_opt, lock_opt) = load_effective_pin(&root)?;
    let (pin, has_lock) = match (pin_opt, lock_opt) {
        (Some(p), Some(l)) => {
            let mut findings = Vec::new();
            if p.mode == ContractMode::Artifact {
                check_pin_lock_parity(&p, &l, &mut findings);
            }
            if !findings.is_empty() {
                return Ok(VerifyReport {
                    ok: false,
                    mode: p.mode,
                    contract_id: p.contract.as_ref().map(|c| c.id.clone()),
                    version: p.contract.as_ref().map(|c| c.version.clone()),
                    findings,
                });
            }
            (p, true)
        }
        (Some(p), None) => (p, false),
        (None, Some(l)) => (
            ContractsPinManifest {
                schema_version: l.schema_version,
                mode: ContractMode::Artifact,
                contract: Some(l.contract),
                policy: ContractPolicy::default(),
                compatibility: l.compatibility,
                fixtures: l.fixtures,
                generated_files: l.generated_files,
                upstream_artifacts: l.upstream_artifacts,
            },
            true,
        ),
        (None, None) => {
            return Ok(VerifyReport {
                ok: true,
                mode: ContractMode::Workspace,
                contract_id: None,
                version: None,
                findings: Vec::new(),
            });
        }
    };

    if pin.mode == ContractMode::Workspace {
        return Ok(VerifyReport {
            ok: true,
            mode: ContractMode::Workspace,
            contract_id: None,
            version: None,
            findings: Vec::new(),
        });
    }

    let mut findings = Vec::new();
    validate_pin_structure(&pin, &mut findings);

    if strict_pin && !has_lock {
        findings.push(Finding {
            severity: "error",
            code: "missing_neutral_lock",
            direction: "pin",
            message: format!(
                "missing neutral {NEUTRAL_LOCK_FILE} required for standalone exported CI (--strict-pin)"
            ),
        });
    }

    let Some(c) = pin.contract.as_ref() else {
        return Ok(VerifyReport {
            ok: false,
            mode: ContractMode::Artifact,
            contract_id: None,
            version: None,
            findings,
        });
    };

    // Explicit upgrade / downgrade policy check.
    if let Some(prev_str) = previous_version {
        match (SemVer::parse_exact(prev_str), SemVer::parse_exact(&c.version)) {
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

    if !findings.is_empty() {
        return Ok(VerifyReport {
            ok: false,
            mode: ContractMode::Artifact,
            contract_id: Some(c.id.clone()),
            version: Some(c.version.clone()),
            findings,
        });
    }

    let extracted = match ensure_bundle_extracted(
        BundleRef {
            id: &c.id,
            version: &c.version,
            url: &c.bundle_url,
            expected_bundle_sha256: &c.bundle_sha256,
            expected_manifest_sha256: &c.manifest_sha256,
            manifest_name: "contract-manifest.json",
        },
        offline,
        strict_pin,
    ) {
        Ok(dir) => dir,
        Err(e) => {
            findings.push(Finding {
                severity: "error",
                code: "bundle_unavailable_or_tampered",
                direction: "bundle",
                message: e.to_string(),
            });
            return Ok(VerifyReport {
                ok: false,
                mode: ContractMode::Artifact,
                contract_id: Some(c.id.clone()),
                version: Some(c.version.clone()),
                findings,
            });
        }
    };

    let manifest_text = fs::read_to_string(extracted.join("contract-manifest.json")).map_err(|source| {
        HachiError::Io {
            path: extracted.join("contract-manifest.json"),
            source,
        }
    })?;
    let manifest: ContractBundleManifest = serde_json::from_str(&manifest_text)
        .map_err(|e| HachiError::InvalidManifest(format!("contract-manifest.json: {e}")))?;

    if manifest.id != c.id || manifest.version != c.version || manifest.git_commit != c.git_commit {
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
    if let Some(expected_wire) = pin.compatibility.wire_protocol_version
        && (expected_wire < manifest.seams.wire.min_supported
            || expected_wire > manifest.seams.wire.current)
    {
        findings.push(Finding {
            severity: "error",
            code: "seam_incompatible",
            direction: "compatibility",
            message: format!(
                "expected wire_protocol_version {} outside bundle window [{}..={}]",
                expected_wire, manifest.seams.wire.min_supported, manifest.seams.wire.current
            ),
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

    for u in &pin.upstream_artifacts {
        match ensure_bundle_extracted(
            BundleRef {
                id: &u.id,
                version: &u.version,
                url: &u.bundle_url,
                expected_bundle_sha256: &u.bundle_sha256,
                expected_manifest_sha256: &u.manifest_sha256,
                manifest_name: "upstream-artifact-manifest.json",
            },
            offline,
            strict_pin,
        ) {
            Ok(u_dir) => {
                let u_text = fs::read_to_string(u_dir.join("upstream-artifact-manifest.json"))
                    .map_err(|source| HachiError::Io {
                        path: u_dir.join("upstream-artifact-manifest.json"),
                        source,
                    })?;
                let um: UpstreamArtifactManifest = serde_json::from_str(&u_text).map_err(|e| {
                    HachiError::InvalidManifest(format!("upstream-artifact-manifest.json: {e}"))
                })?;
                if um.id != u.id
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
                for (bin_name, bin) in &um.binaries {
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
            Err(e) => findings.push(Finding {
                severity: "error",
                code: "upstream_unavailable_or_tampered",
                direction: "upstream",
                message: format!("upstream '{}': {e}", u.id),
            }),
        }
    }

    Ok(VerifyReport {
        ok: findings.is_empty(),
        mode: ContractMode::Artifact,
        contract_id: Some(c.id.clone()),
        version: Some(c.version.clone()),
        findings,
    })
}

/// Bidirectional compatibility checker covering open wire surfaces and closed ABI records.
pub fn check_compat(baseline_path: &Path, current_path: &Path) -> Result<CompatReport> {
    let load = |p: &Path| -> Result<SurfaceSnapshot> {
        let text = fs::read_to_string(p).map_err(|source| HachiError::Io {
            path: p.to_path_buf(),
            source,
        })?;
        serde_json::from_str(&text)
            .map_err(|e| HachiError::InvalidManifest(format!("{}: {e}", p.display())))
    };
    let base = load(baseline_path)?;
    let curr = load(current_path)?;
    let base_ver = SemVer::parse_exact(&base.version)?;
    let curr_ver = SemVer::parse_exact(&curr.version)?;

    if base.surface_kind != curr.surface_kind {
        return Err(HachiError::InvalidArgument(format!(
            "cannot compare mismatched surface_kind '{}' vs '{}'",
            base.surface_kind, curr.surface_kind
        )));
    }

    let mut findings = Vec::new();
    let mut breaking = 0usize;
    let mut additive = 0usize;
    let push_break = |findings: &mut Vec<Finding>, breaking: &mut usize, code: &'static str, dir: &'static str, msg: String| {
        *breaking += 1;
        findings.push(Finding {
            severity: "error",
            code,
            direction: dir,
            message: msg,
        });
    };
    let push_add = |findings: &mut Vec<Finding>, additive: &mut usize, code: &'static str, dir: &'static str, msg: String| {
        *additive += 1;
        findings.push(Finding {
            severity: "info",
            code,
            direction: dir,
            message: msg,
        });
    };

    if !curr.host_only_surfaces_excluded {
        push_break(
            &mut findings,
            &mut breaking,
            "host_only_surface_leak",
            "bidirectional",
            "host_only_surfaces_excluded must be true for published contract surfaces".into(),
        );
    }

    // 1. Routes (open wire)
    for (k, br) in &base.routes {
        match curr.routes.get(k) {
            None => push_break(&mut findings, &mut breaking, "route_removed", "backward", format!("route '{k}' removed")),
            Some(cr) => {
                if cr.method != br.method || cr.path != br.path {
                    push_break(
                        &mut findings,
                        &mut breaking,
                        "route_changed",
                        "bidirectional",
                        format!("route '{k}' changed from {} {} to {} {}", br.method, br.path, cr.method, cr.path),
                    );
                }
                if cr.request_dto != br.request_dto || cr.response_dto != br.response_dto {
                    push_break(
                        &mut findings,
                        &mut breaking,
                        "route_dto_changed",
                        "bidirectional",
                        format!("route '{k}' changed request/response DTO binding"),
                    );
                }
            }
        }
    }
    for (k, cr) in &curr.routes {
        if cr.path.starts_with("/api/v1/staff") {
            push_break(
                &mut findings,
                &mut breaking,
                "host_only_route_leak",
                "bidirectional",
                format!("host-only staff route '{}' leaked into public contract surface", cr.path),
            );
        }
        if !base.routes.contains_key(k) {
            push_add(&mut findings, &mut additive, "route_added", "backward", format!("route '{k}' added"));
        }
    }

    // 2. Open Wire DTOs (asymmetric forward vs backward rules)
    for (dto_name, bd) in &base.open_dtos {
        match curr.open_dtos.get(dto_name) {
            None => push_break(&mut findings, &mut breaking, "dto_removed", "bidirectional", format!("open DTO '{dto_name}' removed")),
            Some(cd) => {
                for (fname, bf) in &bd.fields {
                    match cd.fields.get(fname) {
                        None => push_break(
                            &mut findings,
                            &mut breaking,
                            "field_removed",
                            "backward",
                            format!("open DTO '{dto_name}.{fname}' removed"),
                        ),
                        Some(cf) => {
                            if cf.ty != bf.ty {
                                push_break(
                                    &mut findings,
                                    &mut breaking,
                                    "field_type_changed",
                                    "bidirectional",
                                    format!("open DTO '{dto_name}.{fname}' type changed '{}' -> '{}'", bf.ty, cf.ty),
                                );
                            }
                            if !bf.required && cf.required && matches!(cd.role.as_str(), "request" | "both") {
                                push_break(
                                    &mut findings,
                                    &mut breaking,
                                    "request_field_became_required",
                                    "forward",
                                    format!("request DTO '{dto_name}.{fname}' tightened from optional to required"),
                                );
                            }
                            if bf.required && !cf.required && matches!(cd.role.as_str(), "response" | "both") {
                                push_break(
                                    &mut findings,
                                    &mut breaking,
                                    "response_field_became_optional",
                                    "backward",
                                    format!("response DTO '{dto_name}.{fname}' loosened from required to optional"),
                                );
                            }
                        }
                    }
                }
                for (fname, cf) in &cd.fields {
                    if !bd.fields.contains_key(fname) {
                        if cf.required && matches!(cd.role.as_str(), "request" | "both") {
                            push_break(
                                &mut findings,
                                &mut breaking,
                                "required_request_field_added",
                                "forward",
                                format!("request DTO '{dto_name}' added required field '{fname}' (breaks older clients)"),
                            );
                        } else {
                            push_add(
                                &mut findings,
                                &mut additive,
                                "optional_field_added",
                                "backward",
                                format!("open DTO '{dto_name}' added optional field '{fname}'"),
                            );
                        }
                    }
                }
            }
        }
    }
    for dto_name in curr.open_dtos.keys() {
        if !base.open_dtos.contains_key(dto_name) {
            push_add(&mut findings, &mut additive, "dto_added", "backward", format!("open DTO '{dto_name}' added"));
        }
    }

    // 3. Closed Records (UniFFI / C-ABI / WASM — ANY change breaks BOTH directions!)
    for (rec_name, br) in &base.closed_records {
        match curr.closed_records.get(rec_name) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "closed_record_removed",
                "bidirectional",
                format!("closed record '{rec_name}' removed"),
            ),
            Some(cr) if cr.fields != br.fields => push_break(
                &mut findings,
                &mut breaking,
                "closed_record_layout_changed",
                "bidirectional",
                format!(
                    "closed record '{rec_name}' changed field layout (count/order/name/type is ABI-fixed in both directions)"
                ),
            ),
            _ => {}
        }
    }
    for rec_name in curr.closed_records.keys() {
        if !base.closed_records.contains_key(rec_name) {
            push_add(&mut findings, &mut additive, "closed_record_added", "backward", format!("closed record '{rec_name}' added"));
        }
    }

    // 4. Open Enums (Unknown-absorbing) vs Closed Enums (UniFFI/C-ABI)
    for (ename, bvars) in &base.open_enums {
        match curr.open_enums.get(ename) {
            None => push_break(&mut findings, &mut breaking, "enum_removed", "bidirectional", format!("open enum '{ename}' removed")),
            Some(cvars) => {
                let cset: BTreeSet<&str> = cvars.iter().map(String::as_str).collect();
                let bset: BTreeSet<&str> = bvars.iter().map(String::as_str).collect();
                for v in bvars {
                    if !cset.contains(v.as_str()) {
                        push_break(
                            &mut findings,
                            &mut breaking,
                            "enum_variant_removed",
                            "backward",
                            format!("open enum '{ename}::{v}' removed"),
                        );
                    }
                }
                for v in cvars {
                    if !bset.contains(v.as_str()) {
                        push_add(&mut findings, &mut additive, "enum_variant_added", "backward", format!("open enum '{ename}::{v}' added"));
                    }
                }
            }
        }
    }
    for (ename, bvars) in &base.closed_enums {
        match curr.closed_enums.get(ename) {
            None => push_break(&mut findings, &mut breaking, "closed_enum_removed", "bidirectional", format!("closed enum '{ename}' removed")),
            Some(cvars) if cvars != bvars => push_break(
                &mut findings,
                &mut breaking,
                "closed_enum_changed",
                "bidirectional",
                format!("closed enum '{ename}' changed variants/order (breaks closed ABI converter in both directions)"),
            ),
            _ => {}
        }
    }

    // 5. Append-only u8 route rosters (<= 256)
    for (rname, blist) in &base.route_rosters {
        match curr.route_rosters.get(rname) {
            None => push_break(&mut findings, &mut breaking, "roster_removed", "bidirectional", format!("route roster '{rname}' removed")),
            Some(clist) => {
                if clist.len() > 256 {
                    push_break(
                        &mut findings,
                        &mut breaking,
                        "roster_overflow",
                        "bidirectional",
                        format!("route roster '{rname}' exceeds 256 u8 entries ({})", clist.len()),
                    );
                }
                if clist.len() < blist.len() || &clist[..blist.len()] != blist.as_slice() {
                    push_break(
                        &mut findings,
                        &mut breaking,
                        "roster_prefix_mutated",
                        "bidirectional",
                        format!("route roster '{rname}' shifted, renamed or removed an existing index"),
                    );
                } else if clist.len() > blist.len() {
                    push_add(
                        &mut findings,
                        &mut additive,
                        "roster_appended",
                        "backward",
                        format!("route roster '{rname}' appended {} entry(ies)", clist.len() - blist.len()),
                    );
                }
            }
        }
    }

    // 6. Error codes (never deleted — must retire)
    for (code, berr) in &base.error_codes {
        match curr.error_codes.get(code) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "error_code_deleted",
                "backward",
                format!("error code '{code}' deleted (keep entry with retired = true instead)"),
            ),
            Some(cerr) if cerr.http_status != berr.http_status || cerr.c_status != berr.c_status => {
                push_break(
                    &mut findings,
                    &mut breaking,
                    "error_code_status_changed",
                    "bidirectional",
                    format!("error code '{code}' changed HTTP or C status mapping"),
                );
            }
            _ => {}
        }
    }
    for code in curr.error_codes.keys() {
        if !base.error_codes.contains_key(code) {
            push_add(&mut findings, &mut additive, "error_code_added", "backward", format!("error code '{code}' added"));
        }
    }

    // 7. Exported functions & host-implemented foreign callbacks
    for (fname, bsig) in &base.functions {
        match curr.functions.get(fname) {
            None => push_break(&mut findings, &mut breaking, "function_removed", "bidirectional", format!("exported function '{fname}' removed")),
            Some(csig) if csig != bsig => push_break(
                &mut findings,
                &mut breaking,
                "function_signature_changed",
                "bidirectional",
                format!("exported function '{fname}' signature changed '{bsig}' -> '{csig}'"),
            ),
            _ => {}
        }
    }
    for fname in curr.functions.keys() {
        if !base.functions.contains_key(fname) {
            push_add(&mut findings, &mut additive, "function_added", "backward", format!("exported function '{fname}' added"));
        }
    }
    for (cb_name, bmethods) in &base.foreign_callbacks {
        match curr.foreign_callbacks.get(cb_name) {
            None => push_break(
                &mut findings,
                &mut breaking,
                "callback_trait_removed",
                "bidirectional",
                format!("host callback trait '{cb_name}' removed"),
            ),
            Some(cmethods) if cmethods != bmethods => push_break(
                &mut findings,
                &mut breaking,
                "callback_vtable_changed",
                "bidirectional",
                format!("host-implemented callback trait '{cb_name}' altered methods (breaks existing hosts' vtable)"),
            ),
            _ => {}
        }
    }

    // 8. N-1 seam window check
    if let (Some(bmin), Some(cmin)) = (base.min_seam_version, curr.min_seam_version)
        && curr.seam_version > base.seam_version
        && cmin > base.seam_version
    {
        push_break(
            &mut findings,
            &mut breaking,
            "n_minus_1_dropped",
            "forward",
            format!(
                "seam bumped {} -> {} while raising min_seam_version from {bmin} to {cmin} (drops N-1 support)",
                base.seam_version, curr.seam_version
            ),
        );
    }

    let classification = if breaking > 0 {
        "breaking"
    } else if additive > 0 {
        "additive"
    } else {
        "unchanged"
    };

    let mut version_ok = true;
    if breaking > 0 && (curr_ver.major <= base_ver.major || curr.seam_version <= base.seam_version) {
        version_ok = false;
        findings.push(Finding {
            severity: "error",
            code: "missing_breaking_version_bump",
            direction: "policy",
            message: format!(
                "breaking change requires BOTH Major SemVer bump ({} -> {}) AND seam_version bump ({} -> {})",
                base.version, curr.version, base.seam_version, curr.seam_version
            ),
        });
    } else if additive > 0 && curr_ver <= base_ver {
        version_ok = false;
        findings.push(Finding {
            severity: "error",
            code: "missing_additive_version_bump",
            direction: "policy",
            message: format!(
                "additive change requires a SemVer bump ({} -> {})",
                base.version, curr.version
            ),
        });
    }

    Ok(CompatReport {
        ok: version_ok && (breaking == 0 || (curr_ver.major > base_ver.major && curr.seam_version > base.seam_version)),
        surface_kind: curr.surface_kind,
        baseline_version: base.version,
        current_version: curr.version,
        classification,
        breaking_count: breaking,
        additive_count: additive,
        findings,
    })
}

/// Verify committed generated bindings and contract projections in a consumer repo against the
/// pinned verified contract & upstream artifact manifests (zero sibling checkout required).
pub fn check_drift(repo_dir: &Path, offline: bool, strict_pin: bool) -> Result<DriftReport> {
    let root = discover_repo_root(repo_dir).unwrap_or_else(|_| repo_dir.to_path_buf());
    let (pin_opt, lock_opt) = load_effective_pin(&root)?;
    let pin = match (pin_opt, lock_opt) {
        (Some(p), _) => p,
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
        (None, None) => {
            return Ok(DriftReport {
                ok: true,
                mode: ContractMode::Workspace,
                checked_files: 0,
                findings: Vec::new(),
            });
        }
    };
    if pin.mode == ContractMode::Workspace {
        return Ok(DriftReport {
            ok: true,
            mode: ContractMode::Workspace,
            checked_files: 0,
            findings: Vec::new(),
        });
    }
    let c = pin.contract.as_ref().ok_or_else(|| {
        HachiError::InvalidManifest("mode = \"artifact\" requires [contract]".into())
    })?;
    let c_dir = ensure_bundle_extracted(
        BundleRef {
            id: &c.id,
            version: &c.version,
            url: &c.bundle_url,
            expected_bundle_sha256: &c.bundle_sha256,
            expected_manifest_sha256: &c.manifest_sha256,
            manifest_name: "contract-manifest.json",
        },
        offline,
        strict_pin,
    )?;
    let manifest: ContractBundleManifest = serde_json::from_str(
        &fs::read_to_string(c_dir.join("contract-manifest.json")).map_err(|source| {
            HachiError::Io {
                path: c_dir.join("contract-manifest.json"),
                source,
            }
        })?,
    )
    .map_err(|e| HachiError::InvalidManifest(format!("contract-manifest.json: {e}")))?;

    let mut findings = Vec::new();
    let mut checked = 0usize;

    let mut verify_mapping = |local_rel: &str, bundle_key: &str, table: &BTreeMap<String, String>, origin: &str| {
        checked += 1;
        let Ok(clean) = check_safe_rel_path(local_rel) else {
            findings.push(Finding {
                severity: "error",
                code: "unsafe_generated_path",
                direction: "drift",
                message: format!("generated path '{local_rel}' escapes repository root"),
            });
            return;
        };
        let Some(expected_sha) = table.get(bundle_key) else {
            findings.push(Finding {
                severity: "error",
                code: "unknown_bundle_file",
                direction: "drift",
                message: format!("bundle '{origin}' manifest has no entry '{bundle_key}' for '{local_rel}'"),
            });
            return;
        };
        let local_abs = root.join(&clean);
        if !local_abs.is_file() {
            findings.push(Finding {
                severity: "error",
                code: "missing_generated_file",
                direction: "drift",
                message: format!("committed generated file '{local_rel}' is missing (run `hachi contracts sync`)"),
            });
            return;
        }
        match sha256_file(&local_abs) {
            Ok(actual) if actual != *expected_sha => findings.push(Finding {
                severity: "error",
                code: "binding_drift",
                direction: "drift",
                message: format!(
                    "stale or hand-edited generated file '{local_rel}': expected {expected_sha}, got {actual}"
                ),
            }),
            Err(e) => findings.push(Finding {
                severity: "error",
                code: "io_error",
                direction: "drift",
                message: e.to_string(),
            }),
            _ => {}
        }
    };

    for (local_rel, bundle_key) in &pin.generated_files {
        verify_mapping(local_rel, bundle_key, &manifest.files, &c.id);
    }

    for u in &pin.upstream_artifacts {
        let u_dir = ensure_bundle_extracted(
            BundleRef {
                id: &u.id,
                version: &u.version,
                url: &u.bundle_url,
                expected_bundle_sha256: &u.bundle_sha256,
                expected_manifest_sha256: &u.manifest_sha256,
                manifest_name: "upstream-artifact-manifest.json",
            },
            offline,
            strict_pin,
        )?;
        let um: UpstreamArtifactManifest = serde_json::from_str(
            &fs::read_to_string(u_dir.join("upstream-artifact-manifest.json")).map_err(|source| {
                HachiError::Io {
                    path: u_dir.join("upstream-artifact-manifest.json"),
                    source,
                }
            })?,
        )
        .map_err(|e| HachiError::InvalidManifest(format!("upstream-artifact-manifest.json: {e}")))?;

        for (local_rel, bundle_key) in &u.generated_files {
            verify_mapping(local_rel, bundle_key, &um.bindings, &u.id);
        }
    }

    Ok(DriftReport {
        ok: findings.is_empty(),
        mode: ContractMode::Artifact,
        checked_files: checked,
        findings,
    })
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
    let root = discover_repo_root(repo_dir).unwrap_or_else(|_| repo_dir.to_path_buf());
    let (pin_opt, lock_opt) = load_effective_pin(&root)?;
    let pin = match (pin_opt, lock_opt) {
        (Some(p), _) => p,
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
        (None, None) => {
            return Ok(FixturesReport {
                ok: true,
                mode: ContractMode::Workspace,
                expected_count: 0,
                passed_count: 0,
                findings: Vec::new(),
            });
        }
    };
    if pin.mode == ContractMode::Workspace {
        return Ok(FixturesReport {
            ok: true,
            mode: ContractMode::Workspace,
            expected_count: 0,
            passed_count: 0,
            findings: Vec::new(),
        });
    }
    let c = pin.contract.as_ref().ok_or_else(|| {
        HachiError::InvalidManifest("mode = \"artifact\" requires [contract]".into())
    })?;
    let c_dir = ensure_bundle_extracted(
        BundleRef {
            id: &c.id,
            version: &c.version,
            url: &c.bundle_url,
            expected_bundle_sha256: &c.bundle_sha256,
            expected_manifest_sha256: &c.manifest_sha256,
            manifest_name: "contract-manifest.json",
        },
        offline,
        strict_pin,
    )?;
    let fix_manifest_path = c_dir.join("fixtures").join("manifest.json");
    let fix_manifest: FixturesManifestFile = serde_json::from_str(
        &fs::read_to_string(&fix_manifest_path).map_err(|source| HachiError::Io {
            path: fix_manifest_path,
            source,
        })?,
    )
    .map_err(|e| HachiError::InvalidManifest(format!("fixtures/manifest.json: {e}")))?;

    let receipt: ConformanceReceipt = serde_json::from_str(
        &fs::read_to_string(receipt_path).map_err(|source| HachiError::Io {
            path: receipt_path.to_path_buf(),
            source,
        })?,
    )
    .map_err(|e| HachiError::InvalidManifest(format!("{}: {e}", receipt_path.display())))?;

    let mut findings = Vec::new();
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
            message: "conformance receipt must declare at least one executed suite in 'suites'".into(),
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
                message: format!("fixture result id '{}' must be non-empty and trimmed", res.id),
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

    Ok(FixturesReport {
        ok: findings.is_empty(),
        mode: ContractMode::Artifact,
        expected_count: expected.len(),
        passed_count,
        findings,
    })
}
