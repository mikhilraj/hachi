//! Artifact identities and portable manifest paths.
use shared_kernel_domain::error::{HachiError, Result};
use std::path::{Component, Path, PathBuf};

/// Neutral git-ignored local directory synced with verified contract artifacts.
pub const NEUTRAL_CACHE_DIR: &str = ".contracts-cache";
/// Neutral Hachi-free root lockfile for exported consumer CI.
pub use shared_architecture_domain::paths::CONTRACTS_LOCK as NEUTRAL_LOCK_FILE;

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

pub fn check_safe_rel_path(raw: &str) -> Result<PathBuf> {
    let p = Path::new(raw);
    if p.is_absolute() || raw.contains(['\\', ':']) {
        return Err(HachiError::PathEscape(format!(
            "absolute or non-portable path forbidden in contract archive or manifest: '{raw}'"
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

/// Apply the same provenance requirement to staged and cached artifacts.
pub fn verify_digest(id: &str, version: &str, expected: &str, actual: String) -> Result<()> {
    if actual == expected {
        return Ok(());
    }
    Err(HachiError::IntegrityMismatch {
        version: format!("{id}@{version}"),
        expected: expected.to_owned(),
        actual,
    })
}
