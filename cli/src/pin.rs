use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::cache::CacheLease;
use crate::error::{HachiError, Result};

/// Default git repository URL for the reusable `hachi` stack.
pub const DEFAULT_STACK_REPO: &str = "https://github.com/mikhilraj/hachi.git";

/// Consumer configuration directory at the root of an application repository.
pub const CONFIG_DIR_NAME: &str = ".code-generation-config";

/// Per-repo stack pin manifest filename inside `.code-generation-config/`.
pub const MANIFEST_FILE_NAME: &str = "hachi.toml";

/// Environment variable that points directly to a local uncommitted `hachi` checkout.
pub const ENV_LOCAL_PATH: &str = "HACHI_LOCAL_PATH";

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;
static TMP_NONCE: AtomicU64 = AtomicU64::new(0);

/// Parsed `.code-generation-config/hachi.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HachiManifest {
    pub hachi: HachiPin,
}

/// `[hachi]` table inside `.code-generation-config/hachi.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HachiPin {
    pub repo: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// How a consumer repository resolves its stack tree.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ResolutionMode {
    LocalOverride,
    CachedPin,
    LegacySubtree,
}

/// Discovered source before cache population.
#[derive(Debug, Clone)]
pub enum PinSource {
    LocalOverride {
        path: PathBuf,
        manifest: Option<HachiPin>,
    },
    Manifest {
        pin: HachiPin,
        manifest_path: PathBuf,
    },
    LegacySubtree {
        stack_root: PathBuf,
    },
}

/// Fully resolved stack and consumer repository locations.
#[derive(Debug, Clone)]
pub struct ResolvedStack {
    pub repo_root: PathBuf,
    pub app_root: PathBuf,
    pub stack_root: PathBuf,
    pub mode: ResolutionMode,
    pub version: String,
    pub repo_url: Option<String>,
    pub sha256: Option<String>,
    /// Parent of `stack/` inside the shared cache (e.g. `~/.cache/hachi/<key>/`),
    /// enabling `--config-root` fallback for older stack releases prior to `--stack-root`.
    pub cache_version_dir: Option<PathBuf>,
    /// For a cached pin, the lease that keeps the verified cache entry in place (its shared lock
    /// and opened `stack/` directory) until this resolution, and every clone, is dropped.
    pub cache_lease: Option<CacheLease>,
}

/// Validate a git repository URL against a strict protocol allowlist and argument injection.
///
/// Permits ONLY:
/// 1. Explicit safe URL schemes: `https://`, `http://`, `ssh://`, `git://`, `file://`.
/// 2. SCP-style SSH remotes: `[user@]host:path`.
///
/// Rejects all external git remote helpers (`<helper>::<address>`), unknown schemes, embedded
/// credentials (any `userinfo@` in `http(s)://` and `file://`, any `user:password@` elsewhere), a
/// query string or fragment on `http(s)://` (where signed URLs carry their tokens), leading `-`,
/// whitespace, control characters, and NUL bytes. Every diagnostic shows the URL through
/// [`redact_repo_url`], so a rejected credential is never echoed.
pub fn validate_repo_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HachiError::InvalidManifest(
            "[hachi] repo must be non-empty".to_string(),
        ));
    }
    let shown = redact_repo_url(trimmed);
    if trimmed.starts_with('-') {
        return Err(HachiError::InvalidManifest(format!(
            "[hachi] repo must not start with '-': '{shown}'"
        )));
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\0')
    {
        return Err(HachiError::InvalidManifest(format!(
            "[hachi] repo contains forbidden whitespace or control characters: '{shown}'"
        )));
    }
    if has_remote_helper_prefix(trimmed) {
        return Err(HachiError::InvalidManifest(format!(
            "[hachi] repo protocol helper '::' is not permitted: '{shown}'"
        )));
    }

    let embedded_credentials = || {
        HachiError::InvalidManifest(format!(
            "[hachi] repo URL must not embed credentials: '{shown}'; remove the text before '@' and authenticate through a git credential helper or SSH key"
        ))
    };

    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let scheme_lower = scheme.to_ascii_lowercase();
        if rest.is_empty() {
            return Err(HachiError::InvalidManifest(format!(
                "[hachi] repo URL is missing host or path after the scheme: '{shown}'"
            )));
        }
        match scheme_lower.as_str() {
            "file" => {
                if rest.starts_with('-') {
                    return Err(HachiError::InvalidManifest(format!(
                        "[hachi] repo file:// path must not start with '-': '{shown}'"
                    )));
                }
                // A local path needs no authority, and `file://user:token@host/...` would
                // otherwise be stored in the pin and printed as given.
                if rest
                    .split('/')
                    .next()
                    .is_some_and(|auth| auth.contains('@'))
                {
                    return Err(embedded_credentials());
                }
                return Ok(trimmed.to_string());
            }
            "https" | "http" | "ssh" | "git" => {
                let is_http = matches!(scheme_lower.as_str(), "https" | "http");
                let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
                let host_port = if let Some((userinfo, hp)) = authority.rsplit_once('@') {
                    // An HTTP(S) user name can itself be an access token, so no userinfo at all
                    // is accepted there; SSH and git remotes may name a user but never a password.
                    if is_http || userinfo.contains(':') {
                        return Err(embedded_credentials());
                    }
                    if !is_valid_user_token(userinfo) {
                        return Err(HachiError::InvalidManifest(format!(
                            "[hachi] repo URL has invalid user authority: '{shown}'"
                        )));
                    }
                    hp
                } else {
                    authority
                };
                if !is_valid_url_host_port(host_port) {
                    return Err(HachiError::InvalidManifest(format!(
                        "[hachi] repo URL has invalid host authority: '{shown}'"
                    )));
                }
                // Signed HTTP(S) URLs carry their tokens in the query; git needs neither a
                // query nor a fragment, so neither is ever stored in the pin or shown.
                if is_http && rest.contains(['?', '#']) {
                    return Err(HachiError::InvalidManifest(format!(
                        "[hachi] repo URL must not carry a query string or fragment: '{shown}'; remove everything from the '?' or '#' and authenticate through a git credential helper"
                    )));
                }
                return Ok(trimmed.to_string());
            }
            _ => {
                return Err(HachiError::InvalidManifest(format!(
                    "[hachi] repo scheme is not permitted in '{shown}'; use https://, http://, ssh://, git://, file://, or [user@]host:path"
                )));
            }
        }
    }

    // SCP-style `[user@]host:path`
    if trimmed.contains(':') {
        let invalid = || {
            HachiError::InvalidManifest(format!(
                "[hachi] repo is not a valid SCP-style remote '[user@]host:path': '{shown}'"
            ))
        };
        let (lhs, path) = split_scp_remote(trimmed).ok_or_else(invalid)?;
        if lhs.is_empty()
            || path.is_empty()
            || lhs.starts_with('-')
            || path.starts_with('-')
            || path.starts_with(':')
            || lhs.contains(['/', '\\'])
        {
            return Err(invalid());
        }
        // `user:secret@host/path` with its scheme left off parses as an SCP remote on host
        // `user`. That shape is a credential URL written by mistake, so it is refused rather
        // than stored and displayed.
        if path.split('/').next().is_some_and(|seg| seg.contains('@')) {
            return Err(embedded_credentials());
        }
        let host = if let Some((user, h)) = lhs.split_once('@') {
            if !is_valid_user_token(user) || user.contains(':') {
                return Err(HachiError::InvalidManifest(format!(
                    "[hachi] repo has invalid SCP user@host: '{shown}'"
                )));
            }
            h
        } else {
            lhs
        };
        if !is_valid_scp_host(host) {
            return Err(HachiError::InvalidManifest(format!(
                "[hachi] repo has invalid SCP host: '{shown}'"
            )));
        }
        return Ok(trimmed.to_string());
    }

    Err(HachiError::InvalidManifest(format!(
        "[hachi] repo protocol is not permitted: '{shown}'; use https://, http://, ssh://, git://, file://, or [user@]host:path"
    )))
}

/// Render a repository URL for diagnostics with any credential-bearing part masked.
///
/// Deliberately broader than URL parsing: in a `scheme://` URL everything up to the last `@` is
/// masked, and without a well-formed scheme a `user:secret@` shape is masked too, so a malformed
/// URL cannot leak a credential through its own error message. Everything from the first `?` or
/// `#` (a query string or fragment, where signed URLs carry their tokens) is masked as well.
///
/// Both regions are located in the original string and masked together, so neither can unmask
/// the other: a `?` inside a password cannot end the userinfo mask early, and an `@` inside a
/// query cannot make the query's tail look like the host. Only text outside both is shown.
pub fn redact_repo_url(url: &str) -> String {
    let (prefix, rest) = match url.split_once("://") {
        Some((scheme, rest)) if is_url_scheme(scheme) => (&url[..scheme.len() + 3], rest),
        _ => ("", url),
    };
    let userinfo_end = rest
        .rfind('@')
        .filter(|&at| !prefix.is_empty() || rest[..at].contains(':'));
    let query_start = rest.find(['?', '#']);
    let mut shown = prefix.to_string();
    match (userinfo_end, query_start) {
        // The query or fragment starts inside the masked userinfo: they overlap, and nothing
        // after the scheme is known to be safe to show.
        (Some(at), Some(query)) if query < at => shown.push_str("<redacted>"),
        (userinfo, query) => {
            let visible_start = userinfo.map_or(0, |at| {
                shown.push_str("<redacted>@");
                at + 1
            });
            let visible_end = query.unwrap_or(rest.len());
            shown.push_str(&rest[visible_start..visible_end]);
            if let Some(query) = query {
                shown.push_str(&rest[query..=query]);
                shown.push_str("<redacted>");
            }
        }
    }
    shown
}

/// Split an SCP-style remote `[user@]host:path` at the colon that ends the host.
///
/// A bracketed host (`git@[2001:db8::1]:stack.git`) keeps the colons inside its brackets; the
/// path starts after the `]:`.
fn split_scp_remote(url: &str) -> Option<(&str, &str)> {
    // A user name ends at an `@` that comes before any `:` or `[`.
    let host_start = match url.find(['@', ':', '[']) {
        Some(at) if url.as_bytes()[at] == b'@' => at + 1,
        _ => 0,
    };
    if url[host_start..].starts_with('[') {
        let close = host_start + url[host_start..].find(']')?;
        let path = url[close + 1..].strip_prefix(':')?;
        Some((&url[..=close], path))
    } else {
        url.split_once(':')
    }
}

/// An SCP-style host: a plain host name, or an IPv6 literal in brackets (nothing else may be
/// bracketed, so `[-oProxyCommand=...]` can never reach SSH).
fn is_valid_scp_host(host: &str) -> bool {
    match host.strip_prefix('[') {
        Some(rest) => rest
            .strip_suffix(']')
            .is_some_and(|inner| inner.parse::<Ipv6Addr>().is_ok()),
        None => !host.contains(':') && is_valid_host_name(host),
    }
}

fn is_url_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Git runs an external remote helper for `<helper>::<address>`, where `<helper>` is a leading
/// run of URL-scheme characters. A `::` anywhere else (a compressed IPv6 host, a path) is inert.
fn has_remote_helper_prefix(url: &str) -> bool {
    let helper_len = url
        .char_indices()
        .find(|&(idx, c)| !(c.is_ascii_alphanumeric() || (idx > 0 && matches!(c, '+' | '-' | '.'))))
        .map_or(url.len(), |(idx, _)| idx);
    url[helper_len..].starts_with("::")
}

fn is_valid_user_token(user: &str) -> bool {
    !user.is_empty()
        && !user.starts_with('-')
        && !user.contains('@')
        && !user.contains('[')
        && !user.contains(']')
}

/// Validate a hostname token, blocking bracketed leading-`-` hosts (e.g. `[-oProxyCommand=...]`)
/// and malformed unmatched brackets that Git strips before invoking SSH.
fn is_valid_host_name(host: &str) -> bool {
    if host.is_empty() || host.starts_with('-') || host.contains('@') {
        return false;
    }
    if host.starts_with('[') || host.ends_with(']') {
        let Some(inner) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
            return false;
        };
        if inner.is_empty() || inner.starts_with('-') || inner.contains('[') || inner.contains(']')
        {
            return false;
        }
        return true;
    }
    !host.contains('[') && !host.contains(']')
}

fn is_valid_url_host_port(host_port: &str) -> bool {
    if host_port.is_empty() || host_port.starts_with('-') || host_port.contains('@') {
        return false;
    }
    if let Some(rest_after_open) = host_port.strip_prefix('[') {
        let Some((inner, after)) = rest_after_open.split_once(']') else {
            return false;
        };
        // A bracketed URL host is an IPv6 literal (compressed `::` forms included), nothing else.
        if inner.parse::<Ipv6Addr>().is_err() {
            return false;
        }
        if after.is_empty() {
            return true;
        }
        return after
            .strip_prefix(':')
            .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    }
    if host_port.contains('[') || host_port.contains(']') {
        return false;
    }
    if let Some((host, port)) = host_port.split_once(':') {
        is_valid_host_name(host) && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
    } else {
        is_valid_host_name(host_port)
    }
}

/// Validate a pinned git tag, branch, or commit SHA against option injection and bad ref syntax.
///
/// A rejected value is never quoted back: a URL pasted into the wrong field can carry a
/// credential.
pub fn validate_version_ref(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(HachiError::InvalidManifest(
            "[hachi] version must be non-empty".to_string(),
        ));
    }
    if trimmed.starts_with('-') {
        return Err(HachiError::InvalidManifest(
            "[hachi] version must not start with '-'".to_string(),
        ));
    }
    // Git's ref-name rules (`git check-ref-format`) hold for every `/`-separated component: none
    // is empty, starts with '.' or ends with ".lock".
    let bad_component = trimmed.split('/').any(|component| {
        component.is_empty() || component.starts_with('.') || component.ends_with(".lock")
    });
    if bad_component
        || trimmed == "@"
        || trimmed.ends_with('.')
        || trimmed.contains("..")
        || trimmed.contains("@{")
    {
        return Err(HachiError::InvalidManifest(
            "[hachi] version is not a valid git tag, branch or commit ID (no '/'-separated component may be empty, start with '.' or end with '.lock'; no trailing '.', no '..' or '@{', and not '@' alone)"
                .to_string(),
        ));
    }
    let forbidden = |c: char| {
        c.is_control()
            || c.is_whitespace()
            || matches!(c, '\0' | '~' | '^' | ':' | '?' | '*' | '[' | '\\')
    };
    if trimmed.chars().any(forbidden) {
        return Err(HachiError::InvalidManifest(
            "[hachi] version contains disallowed characters (whitespace, control characters or one of ~ ^ : ? * [ \\)"
                .to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Normalize and validate a supplied SHA-256 hex digest string.
///
/// Every supplied digest goes through here, a blank one included: only an omitted digest means
/// "no expected digest", so an empty `sha256 = ""` or `--sha256 ""` (an unset CI variable) fails
/// instead of silently disabling the integrity check. A rejected value is never quoted back (it
/// may be a misplaced URL carrying a credential).
pub fn normalize_sha256(raw: &str) -> Result<String> {
    if raw.trim().is_empty() {
        return Err(HachiError::InvalidManifest(
            "sha256 is blank: give the 64 hex characters of the expected digest (optionally prefixed with 'sha256:'), or leave sha256 out to pin without one"
                .to_string(),
        ));
    }
    let lower_full = raw.trim().to_ascii_lowercase();
    let stripped = lower_full.strip_prefix("sha256:").unwrap_or(&lower_full);
    if stripped.len() != 64 || !stripped.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(HachiError::InvalidManifest(format!(
            "sha256 must be 64 hex characters (optionally prefixed with 'sha256:'); the value given has {} character(s)",
            raw.trim().chars().count()
        )));
    }
    Ok(stripped.to_string())
}

/// Verify that every path component from `repo_root` down through `components` contains no
/// symlinks and that any existing target resolves strictly inside `canonical(repo_root)`.
///
/// Missing trailing components return the confined path under `canonical(repo_root)` so callers
/// can distinguish missing files from symlink escapes.
pub fn confine_repo_subpath(repo_root: &Path, components: &[&str]) -> Result<PathBuf> {
    let root_meta = fs::symlink_metadata(repo_root).map_err(|e| HachiError::io(repo_root, e))?;
    if root_meta.file_type().is_symlink() {
        return Err(HachiError::PathEscape(format!(
            "symlink refused at repository root '{}'",
            repo_root.display()
        )));
    }
    let canonical_root = fs::canonicalize(repo_root).map_err(|e| HachiError::io(repo_root, e))?;
    let mut current = canonical_root.clone();
    let mut missing_hit = false;

    for (idx, segment) in components.iter().enumerate() {
        if segment.is_empty()
            || *segment == "."
            || *segment == ".."
            || segment.contains('/')
            || segment.contains('\\')
            || segment.contains('\0')
        {
            return Err(HachiError::PathEscape(format!(
                "invalid path component '{segment}'"
            )));
        }
        current.push(segment);
        if missing_hit {
            continue;
        }
        let has_more = idx + 1 < components.len();
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(HachiError::PathEscape(format!(
                        "symlink refused at '{}'",
                        current.display()
                    )));
                }
                if has_more && !meta.is_dir() {
                    missing_hit = true;
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                missing_hit = true;
            }
            Err(err) => return Err(HachiError::io(&current, err)),
        }
    }

    if !missing_hit && fs::symlink_metadata(&current).is_ok() {
        let canonical = fs::canonicalize(&current).map_err(|e| HachiError::io(&current, e))?;
        if !canonical.starts_with(&canonical_root) {
            return Err(HachiError::PathEscape(format!(
                "resolved path '{}' leaves repository root '{}'",
                canonical.display(),
                canonical_root.display()
            )));
        }
        Ok(canonical)
    } else {
        Ok(current)
    }
}

/// Walk upward from `start` to locate the consumer repository root.
///
/// Prefers `.code-generation-config/` (refusing a symlinked `.code-generation-config`) and stops
/// at the nearest `.git` repository boundary so an unconfigured nested git repo never climbs out
/// to an enclosing ancestor's `.code-generation-config/`. Fails with `NotFound` if `start` does
/// not exist.
pub fn discover_repo_root(start: &Path) -> Result<PathBuf> {
    let abs = absolutize_path(start)?;
    match fs::symlink_metadata(&abs) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(HachiError::NotFound(format!(
                "repository path '{}' does not exist",
                abs.display()
            )));
        }
        Err(err) => return Err(HachiError::io(&abs, err)),
    }
    let canonical_start = fs::canonicalize(&abs).map_err(|e| HachiError::io(&abs, e))?;
    let start_dir = if canonical_start.is_file() {
        canonical_start
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or(canonical_start)
    } else {
        canonical_start
    };

    let mut cur = start_dir.clone();
    loop {
        let cfg_candidate = cur.join(CONFIG_DIR_NAME);
        if let Ok(meta) = fs::symlink_metadata(&cfg_candidate) {
            if meta.file_type().is_symlink() {
                return Err(HachiError::PathEscape(format!(
                    "symlink refused at '{}'",
                    cfg_candidate.display()
                )));
            }
            if meta.is_dir() {
                return Ok(cur);
            }
        }
        if fs::symlink_metadata(cur.join(".git")).is_ok() {
            return Ok(cur);
        }
        match cur.parent() {
            Some(parent) if parent != cur => cur = parent.to_path_buf(),
            _ => break,
        }
    }

    Ok(start_dir)
}

/// Absolutize a potentially relative path against the current working directory.
pub fn absolutize_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(env::current_dir()
            .map_err(|e| HachiError::io(path, e))?
            .join(path))
    }
}

/// Path to `.code-generation-config/hachi.toml` under `repo_root`.
pub fn manifest_path(repo_root: &Path) -> PathBuf {
    repo_root.join(CONFIG_DIR_NAME).join(MANIFEST_FILE_NAME)
}

/// Open `path` for reading only if it is a regular file, and return it with its length.
///
/// Symlinks and non-regular entries are refused; a FIFO, device or socket is rejected without
/// blocking. On Unix the file is opened with `O_NOFOLLOW | O_NONBLOCK | O_NOCTTY` and its type
/// is checked again on the opened descriptor, so an entry swapped in after the first check is
/// never read in its place. POSIX has no open that accepts only a regular file: a device swapped
/// in between the two checks can be opened (without blocking or becoming the controlling
/// terminal), but it is refused before anything is read.
pub(crate) fn open_regular_file(path: &Path) -> Result<(File, u64)> {
    let not_regular =
        || HachiError::InvalidManifest(format!("'{}' is not a regular file", path.display()));

    let meta = fs::symlink_metadata(path).map_err(|e| HachiError::io(path, e))?;
    if meta.file_type().is_symlink() {
        return Err(HachiError::PathEscape(format!(
            "symlink refused at '{}'",
            path.display()
        )));
    }
    if !meta.is_file() {
        return Err(not_regular());
    }

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    let file = options.open(path).map_err(|e| HachiError::io(path, e))?;
    let opened = file.metadata().map_err(|e| HachiError::io(path, e))?;
    if !opened.is_file() {
        return Err(not_regular());
    }
    Ok((file, opened.len()))
}

/// Read the UTF-8 text of an opened regular file of `len` bytes, refusing more than `max_bytes`.
///
/// `path` only names the file in diagnostics.
pub(crate) fn read_text_capped(
    file: File,
    len: u64,
    path: &Path,
    max_bytes: u64,
) -> Result<String> {
    let too_large = || {
        HachiError::InvalidManifest(format!(
            "file '{}' exceeds {max_bytes} byte safety cap",
            path.display()
        ))
    };
    if len > max_bytes {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| HachiError::io(path, e))?;
    if bytes.len() as u64 > max_bytes {
        return Err(too_large());
    }
    String::from_utf8(bytes).map_err(|e| {
        HachiError::InvalidManifest(format!("file '{}' is not valid UTF-8: {e}", path.display()))
    })
}

/// Read a UTF-8 text file of at most `max_bytes`, refusing symlinks and non-regular entries
/// (see [`open_regular_file`]).
pub(crate) fn read_regular_capped(path: &Path, max_bytes: u64) -> Result<String> {
    let (file, len) = open_regular_file(path)?;
    read_text_capped(file, len, path, max_bytes)
}

/// Whether a pin manifest exists at `path`; `Ok(false)` only when nothing is there.
///
/// A directory, FIFO or other non-regular entry is an error rather than "absent", so a malformed
/// pin never falls back silently to a legacy vendored stack.
pub fn manifest_is_present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(meta) if meta.file_type().is_symlink() => Err(HachiError::PathEscape(format!(
            "refusing to read symlinked manifest '{}'",
            path.display()
        ))),
        Ok(_) => Err(HachiError::InvalidManifest(format!(
            "{} exists but is not a regular file",
            path.display()
        ))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(HachiError::io(path, err)),
    }
}

/// Read and validate `.code-generation-config/hachi.toml`, refusing symlinks.
pub fn read_manifest(path: &Path) -> Result<HachiPin> {
    if let Some(parent) = path.parent()
        && let Ok(pmeta) = fs::symlink_metadata(parent)
        && pmeta.file_type().is_symlink()
    {
        return Err(HachiError::PathEscape(format!(
            "refusing to read manifest from symlink directory '{}'",
            parent.display()
        )));
    }

    let text = read_regular_capped(path, MAX_MANIFEST_BYTES)?;
    let parsed: HachiManifest =
        toml::from_str(&text).map_err(|err| manifest_parse_error(path, &text, &err))?;
    let mut pin = parsed.hachi;
    pin.repo = validate_repo_url(&pin.repo)?;
    pin.version = validate_version_ref(&pin.version)?;
    // A present `sha256`, even a blank one, must be a valid digest.
    pin.sha256 = pin.sha256.as_deref().map(normalize_sha256).transpose()?;
    Ok(pin)
}

/// The manifest shape every parse diagnostic restates.
const MANIFEST_SHAPE: &str =
    "a [hachi] table with string keys `repo` and `version` and an optional string `sha256`";

/// A `hachi.toml` parse diagnostic naming the file, the position and the expected shape.
///
/// The parser's own message is never used: TOML and serde messages quote the offending value or
/// source line, which can be a credential-bearing URL (also one placed under the wrong key).
fn manifest_parse_error(path: &Path, text: &str, err: &toml::de::Error) -> HachiError {
    let position = err.span().map_or(String::new(), |span| {
        let upto = &text.as_bytes()[..span.start.min(text.len())];
        let line = upto.iter().filter(|&&b| b == b'\n').count() + 1;
        let line_start = upto
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |nl| nl + 1);
        // Columns count characters, not UTF-8 bytes, as an editor shows them.
        let column = String::from_utf8_lossy(&upto[line_start..]).chars().count() + 1;
        format!(" at line {line}, column {column}")
    });
    let problem = match toml::from_str::<toml::Table>(text) {
        Err(_) => "TOML syntax error".to_string(),
        Ok(document) => manifest_shape_problem(&document),
    };
    HachiError::InvalidManifest(format!(
        "failed to parse {}{position}: {problem}; expected {MANIFEST_SHAPE}",
        path.display()
    ))
}

/// What is wrong with a syntactically valid manifest, described by key and TOML type only.
fn manifest_shape_problem(document: &toml::Table) -> String {
    let Some(hachi) = document.get("hachi") else {
        return "no [hachi] table".to_string();
    };
    let Some(pin) = hachi.as_table() else {
        return format!("`hachi` is a TOML {}, not a table", hachi.type_str());
    };
    for (key, required) in [("repo", true), ("version", true), ("sha256", false)] {
        match pin.get(key) {
            None if required => return format!("[hachi] has no `{key}`"),
            Some(value) if !value.is_str() => {
                return format!(
                    "[hachi] `{key}` is a TOML {}, not a string",
                    value.type_str()
                );
            }
            _ => {}
        }
    }
    "the [hachi] table does not match the expected shape".to_string()
}

/// Render and atomically write `.code-generation-config/hachi.toml` in strict TOML 1.0.
///
/// Verifies neither the parent directory nor the target manifest file is a symlink, then writes
/// to a sibling temp file (`create_new`) and atomically renames it into place.
pub fn write_manifest(path: &Path, pin: &HachiPin) -> Result<()> {
    let repo = validate_repo_url(&pin.repo)?;
    let version = validate_version_ref(&pin.version)?;
    let sha_opt = pin.sha256.as_deref().map(normalize_sha256).transpose()?;

    let parent = path.parent().ok_or_else(|| {
        HachiError::InvalidManifest(format!("manifest path '{}' has no parent", path.display()))
    })?;
    match fs::symlink_metadata(parent) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(HachiError::PathEscape(format!(
                    "refusing to write manifest inside symlink directory '{}'",
                    parent.display()
                )));
            }
            if !meta.is_dir() {
                return Err(HachiError::InvalidManifest(format!(
                    "manifest parent '{}' is not a directory",
                    parent.display()
                )));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(parent).map_err(|e| HachiError::io(parent, e))?;
        }
        Err(err) => return Err(HachiError::io(parent, err)),
    }

    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(HachiError::PathEscape(format!(
                "refusing to overwrite symlinked manifest '{}'",
                path.display()
            )));
        }
        if meta.is_dir() {
            return Err(HachiError::InvalidManifest(format!(
                "manifest path '{}' is a directory",
                path.display()
            )));
        }
    }

    let mut out = String::new();
    out.push_str("# Stack pin manifest for this repository (S-67).\n");
    out.push_str(
        "# Override locally with HACHI_LOCAL_PATH=/path/to/hachi without editing this file.\n\n",
    );
    out.push_str("[hachi]\n");
    out.push_str(&format!("repo = {}\n", toml_quote(&repo)));
    out.push_str(&format!("version = {}\n", toml_quote(&version)));
    if let Some(sha) = sha_opt {
        out.push_str(&format!("sha256 = {}\n", toml_quote(&sha)));
    }

    atomic_write_no_symlink(path, out.as_bytes())
}

/// Atomically write `bytes` to `path` via a unique sibling temp file and a rename, refusing to
/// overwrite a symlink target.
///
/// When `path` already holds a regular file, the replacement is created owner-only and given that
/// file's access control before it is renamed into place: on Unix its owner, group and permission
/// bits, plus its ACL on macOS (extended ACL) and Linux (POSIX access ACL); on Windows its DACL.
/// Replacing a file therefore never widens who can read or change it. When that access control
/// cannot be given to the replacement (for example a file owned by another user), nothing is
/// replaced and the original stays exactly as it was. A new file gets the usual creation mode.
pub(crate) fn atomic_write_no_symlink(path: &Path, bytes: &[u8]) -> Result<()> {
    atomic_write_with(path, bytes, &access::copy)
}

/// [`atomic_write_no_symlink`] with the original's access control given to the replacement by
/// `keep_access(original, replacement, replacement_path)` (injectable for tests).
fn atomic_write_with(
    path: &Path,
    bytes: &[u8],
    keep_access: &dyn Fn(&Path, &File, &Path) -> Result<()>,
) -> Result<()> {
    let parent = path.parent().ok_or_else(|| {
        HachiError::InvalidManifest(format!("path '{}' has no parent directory", path.display()))
    })?;
    if let Ok(meta) = fs::symlink_metadata(parent)
        && meta.file_type().is_symlink()
    {
        return Err(HachiError::PathEscape(format!(
            "refusing to write inside symlink directory '{}'",
            parent.display()
        )));
    }
    let refuse_symlink = || {
        HachiError::PathEscape(format!(
            "refusing to overwrite symlink '{}'",
            path.display()
        ))
    };
    let replaces = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => return Err(refuse_symlink()),
        Ok(meta) => meta.is_file(),
        Err(_) => false,
    };

    let tmp_path = sibling_temp_path(path, "tmp");
    let written = (|| -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if replaces {
            use std::os::unix::fs::OpenOptionsExt;
            // Owner-only until the original's access control is applied below.
            options.mode(0o600);
        }
        let mut f = options
            .open(&tmp_path)
            .map_err(|e| HachiError::io(&tmp_path, e))?;
        f.write_all(bytes)
            .and_then(|()| f.flush())
            .map_err(|e| HachiError::io(&tmp_path, e))?;
        if replaces {
            keep_access(path, &f, &tmp_path)?;
        }
        Ok(())
    })();
    if let Err(err) = written {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    // Re-check destination right before rename so symlink creation is rejected cleanly.
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(refuse_symlink());
    }

    if let Err(err) = replace_file(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(HachiError::io(path, err));
    }
    Ok(())
}

/// A unique, not yet existing path beside `path` (`.hachi-<label>-<pid>-<seq>-<nanos>`).
pub(crate) fn sibling_temp_path(path: &Path, label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = TMP_NONCE.fetch_add(1, Ordering::Relaxed);
    let name = format!(".hachi-{label}-{}-{seq}-{nanos}", std::process::id());
    path.parent()
        .map_or_else(|| PathBuf::from(&name), |dir| dir.join(&name))
}

/// Move the file `tmp` over `dest` in one native atomic rename.
///
/// On Unix this is `rename(2)`; on Windows the standard library's rename is `MoveFileExW` with
/// `MOVEFILE_REPLACE_EXISTING` (or `SetFileInformationByHandle` with `FileRenameInfoEx` and
/// `FILE_RENAME_FLAG_REPLACE_IF_EXISTS | FILE_RENAME_FLAG_POSIX_SEMANTICS`). Either way `dest`
/// names the original until it names the replacement: it is never moved aside, so a concurrent
/// reader never finds it missing. When the rename fails (a read-only or busy destination on
/// Windows), the error is returned with the original still in place.
pub(crate) fn replace_file(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    fs::rename(tmp, dest)
}

/// Giving a replacement file the access control of the file it replaces.
#[cfg(unix)]
mod access {
    use std::fs::{self, File};
    use std::io;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;

    use crate::error::{HachiError, Result};

    /// Give `replacement` (at `replacement_path`) the owner, group, permission bits and ACL of the
    /// regular file `original`, or fail without changing `original`.
    pub(super) fn copy(original: &Path, replacement: &File, replacement_path: &Path) -> Result<()> {
        let refuse = |what: &str, err: io::Error| {
            HachiError::io(
                original,
                io::Error::new(
                    err.kind(),
                    format!(
                        "cannot give its replacement the same {what} ({err}); the file is left unchanged"
                    ),
                ),
            )
        };
        let want = fs::symlink_metadata(original).map_err(|e| HachiError::io(original, e))?;
        let have = replacement
            .metadata()
            .map_err(|e| HachiError::io(replacement_path, e))?;
        // Owner and group first: changing them can clear the set-user-ID and set-group-ID bits.
        if (have.uid(), have.gid()) != (want.uid(), want.gid()) {
            std::os::unix::fs::fchown(replacement, Some(want.uid()), Some(want.gid()))
                .map_err(|e| refuse("owner and group", e))?;
        }
        acl::copy(original, replacement).map_err(|e| refuse("access control list", e))?;
        replacement
            .set_permissions(fs::Permissions::from_mode(want.mode() & 0o7777))
            .map_err(|e| refuse("permissions", e))?;
        let got = replacement
            .metadata()
            .map_err(|e| HachiError::io(replacement_path, e))?;
        if (got.uid(), got.gid(), got.mode() & 0o7777)
            != (want.uid(), want.gid(), want.mode() & 0o7777)
        {
            return Err(refuse(
                "owner, group and permissions",
                io::Error::other("they did not take effect"),
            ));
        }
        Ok(())
    }

    /// The extended ACL macOS file systems keep (`ACL_TYPE_EXTENDED`), copied exactly: entries
    /// the replacement inherited from its directory are replaced by the original's (none when
    /// the original has none), and the result is checked.
    #[cfg(target_os = "macos")]
    mod acl {
        use std::ffi::{CStr, CString, c_char, c_int, c_void};
        use std::fs::File;
        use std::io;
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;
        use std::path::Path;

        /// `ACL_TYPE_EXTENDED` from `<sys/acl.h>`.
        const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;

        unsafe extern "C" {
            fn acl_get_link_np(path: *const c_char, kind: c_int) -> *mut c_void;
            fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
            fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_int) -> c_int;
            fn acl_init(count: c_int) -> *mut c_void;
            fn acl_to_text(acl: *mut c_void, len: *mut isize) -> *mut c_char;
            fn acl_free(object: *mut c_void) -> c_int;
        }

        /// An ACL owned by this process, freed when dropped.
        struct Acl(*mut c_void);

        impl Drop for Acl {
            fn drop(&mut self) {
                // SAFETY: the ACL was allocated by the ACL library and is freed exactly once.
                unsafe { acl_free(self.0) };
            }
        }

        /// The ACL an `acl_get_*` call returned; `None` when the file has none (`ENOENT`).
        fn owned(raw: *mut c_void) -> io::Result<Option<Acl>> {
            if !raw.is_null() {
                return Ok(Some(Acl(raw)));
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::ENOENT) {
                Ok(None)
            } else {
                Err(err)
            }
        }

        /// The entries of `acl` as text, without the header line; empty for no ACL.
        fn entries(acl: Option<&Acl>) -> io::Result<String> {
            let Some(acl) = acl else {
                return Ok(String::new());
            };
            let mut len: isize = 0;
            // SAFETY: `acl.0` is a valid ACL and `len` a valid out-pointer.
            let text = unsafe { acl_to_text(acl.0, &mut len) };
            if text.is_null() {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `acl_to_text` returned a NUL-terminated string, freed right after.
            let rendered = unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned();
            // SAFETY: the text was allocated by the ACL library and is freed exactly once.
            unsafe { acl_free(text.cast()) };
            Ok(rendered
                .lines()
                .filter(|line| !line.starts_with("!#acl"))
                .collect::<Vec<_>>()
                .join("\n"))
        }

        fn of_path(path: &Path) -> io::Result<Option<Acl>> {
            let c_path = CString::new(path.as_os_str().as_bytes())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in path"))?;
            // SAFETY: `c_path` is NUL-terminated; the symlink itself is never followed.
            owned(unsafe { acl_get_link_np(c_path.as_ptr(), ACL_TYPE_EXTENDED) })
        }

        fn of_file(file: &File) -> io::Result<Option<Acl>> {
            // SAFETY: `file` is an open descriptor.
            owned(unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) })
        }

        pub(super) fn copy(original: &Path, replacement: &File) -> io::Result<()> {
            let wanted = of_path(original)?;
            let wanted_text = entries(wanted.as_ref())?;
            if wanted_text == entries(of_file(replacement)?.as_ref())? {
                return Ok(());
            }
            let acl = match wanted {
                Some(acl) => acl,
                // SAFETY: `acl_init` has no preconditions; a null result is checked.
                None => owned(unsafe { acl_init(0) })?
                    .ok_or_else(|| io::Error::other("cannot create an empty ACL"))?,
            };
            // SAFETY: `replacement` is an open descriptor and `acl.0` a valid ACL.
            if unsafe { acl_set_fd_np(replacement.as_raw_fd(), acl.0, ACL_TYPE_EXTENDED) } != 0 {
                return Err(io::Error::last_os_error());
            }
            if entries(of_file(replacement)?.as_ref())? != wanted_text {
                return Err(io::Error::other("the copied ACL did not take effect"));
            }
            Ok(())
        }
    }

    /// The POSIX access ACL (`system.posix_acl_access`), copied exactly: an access ACL the
    /// replacement inherited from its directory's default ACL is removed when the original has
    /// none.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    mod acl {
        use std::ffi::{CStr, CString};
        use std::fs::File;
        use std::io;
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;
        use std::path::Path;

        const ACCESS_ACL: &CStr = c"system.posix_acl_access";

        /// No such attribute, or a file system without extended attributes.
        fn absent(err: &io::Error) -> bool {
            err.raw_os_error().is_some_and(|code| {
                code == libc::ENODATA || code == libc::ENOTSUP || code == libc::EOPNOTSUPP
            })
        }

        fn read(original: &Path) -> io::Result<Option<Vec<u8>>> {
            let c_path = CString::new(original.as_os_str().as_bytes())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "NUL byte in path"))?;
            for _ in 0..4 {
                // SAFETY: valid NUL-terminated path and name; a null buffer asks for the size.
                let size = unsafe {
                    libc::lgetxattr(
                        c_path.as_ptr(),
                        ACCESS_ACL.as_ptr(),
                        std::ptr::null_mut(),
                        0,
                    )
                };
                if size < 0 {
                    let err = io::Error::last_os_error();
                    return if absent(&err) { Ok(None) } else { Err(err) };
                }
                let mut value = vec![0u8; size.unsigned_abs()];
                // SAFETY: `value` is writable for its whole length.
                let got = unsafe {
                    libc::lgetxattr(
                        c_path.as_ptr(),
                        ACCESS_ACL.as_ptr(),
                        value.as_mut_ptr().cast(),
                        value.len(),
                    )
                };
                if got >= 0 {
                    value.truncate(got.unsigned_abs());
                    return Ok(Some(value));
                }
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::ERANGE) {
                    return if absent(&err) { Ok(None) } else { Err(err) };
                }
                // The ACL grew between the two calls: measure it again.
            }
            Err(io::Error::other(
                "the access control list kept changing while it was read",
            ))
        }

        pub(super) fn copy(original: &Path, replacement: &File) -> io::Result<()> {
            let fd = replacement.as_raw_fd();
            match read(original)? {
                Some(value) => {
                    // SAFETY: valid descriptor and name; `value` is readable for its length.
                    let set = unsafe {
                        libc::fsetxattr(
                            fd,
                            ACCESS_ACL.as_ptr(),
                            value.as_ptr().cast(),
                            value.len(),
                            0,
                        )
                    };
                    if set != 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                None => {
                    // SAFETY: valid descriptor and NUL-terminated name.
                    if unsafe { libc::fremovexattr(fd, ACCESS_ACL.as_ptr()) } != 0 {
                        let err = io::Error::last_os_error();
                        if !absent(&err) {
                            return Err(err);
                        }
                    }
                }
            }
            Ok(())
        }
    }

    /// Other Unix systems: no ACL is copied (owner, group and permission bits still are).
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
    mod acl {
        use std::fs::File;
        use std::io;
        use std::path::Path;

        pub(super) fn copy(_original: &Path, _replacement: &File) -> io::Result<()> {
            Ok(())
        }
    }
}

/// Giving a replacement file the discretionary ACL of the file it replaces.
#[cfg(windows)]
mod access {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::null_mut;

    use crate::error::{HachiError, Result};

    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
    const UNPROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x2000_0000;
    const SE_DACL_PROTECTED: u16 = 0x1000;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetNamedSecurityInfoW(
            object_name: *const u16,
            object_type: u32,
            security_info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut c_void,
            sacl: *mut *mut c_void,
            descriptor: *mut *mut c_void,
        ) -> u32;
        fn SetNamedSecurityInfoW(
            object_name: *const u16,
            object_type: u32,
            security_info: u32,
            owner: *mut c_void,
            group: *mut c_void,
            dacl: *mut c_void,
            sacl: *mut c_void,
        ) -> u32;
        fn GetSecurityDescriptorControl(
            descriptor: *mut c_void,
            control: *mut u16,
            revision: *mut u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// Give the file at `replacement_path` the DACL of `original` (protected from inheritance
    /// exactly when the original's is), or fail without changing `original`.
    pub(super) fn copy(
        original: &Path,
        _replacement: &File,
        replacement_path: &Path,
    ) -> Result<()> {
        copy_dacl(original, replacement_path).map_err(|err| {
            HachiError::io(
                original,
                io::Error::new(
                    err.kind(),
                    format!(
                        "cannot give its replacement the same access control list ({err}); the file is left unchanged"
                    ),
                ),
            )
        })
    }

    fn copy_dacl(original: &Path, replacement: &Path) -> io::Result<()> {
        let (from, to) = (wide(original), wide(replacement));
        let mut dacl: *mut c_void = null_mut();
        let mut descriptor: *mut c_void = null_mut();
        // SAFETY: `from` is NUL-terminated and every out-pointer is valid.
        let status = unsafe {
            GetNamedSecurityInfoW(
                from.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let mut control: u16 = 0;
        let mut revision: u32 = 0;
        // SAFETY: `descriptor` was returned by `GetNamedSecurityInfoW` and is still alive.
        let result = if unsafe {
            GetSecurityDescriptorControl(descriptor, &mut control, &mut revision)
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            let protection = if control & SE_DACL_PROTECTED != 0 {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            // SAFETY: `to` is NUL-terminated and `dacl` points into the live `descriptor`.
            let status = unsafe {
                SetNamedSecurityInfoW(
                    to.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | protection,
                    null_mut(),
                    null_mut(),
                    dacl,
                    null_mut(),
                )
            };
            if status == 0 {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(status as i32))
            }
        };
        // SAFETY: `descriptor` was allocated by `GetNamedSecurityInfoW` and is freed once.
        unsafe { LocalFree(descriptor) };
        result
    }
}

/// No access control to carry over on other platforms.
#[cfg(not(any(unix, windows)))]
mod access {
    use std::fs::File;
    use std::path::Path;

    use crate::error::Result;

    pub(super) fn copy(
        _original: &Path,
        _replacement: &File,
        _replacement_path: &Path,
    ) -> Result<()> {
        Ok(())
    }
}

fn toml_quote(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

/// Determine how `repo_root` should locate its stack tree:
/// 1. `HACHI_LOCAL_PATH` environment override (for testing local uncommitted stack changes).
/// 2. `.code-generation-config/hachi.toml` pinned manifest.
/// 3. Legacy `.code-generation-config/stack/` subtree fallback.
pub fn load_pin_source(repo_root: &Path) -> Result<PinSource> {
    // Strictly verify `.code-generation-config` and `hachi.toml` are not symlinks before reading.
    let _cfg_dir = confine_repo_subpath(repo_root, &[CONFIG_DIR_NAME])?;
    let mpath = confine_repo_subpath(repo_root, &[CONFIG_DIR_NAME, MANIFEST_FILE_NAME])?;
    let maybe_manifest = if manifest_is_present(&mpath)? {
        Some(read_manifest(&mpath)?)
    } else {
        None
    };

    if let Ok(raw_local) = env::var(ENV_LOCAL_PATH) {
        let trimmed = raw_local.trim();
        if !trimmed.is_empty() {
            let local_path = absolutize_path(Path::new(trimmed))?;
            let canonical = fs::canonicalize(&local_path).map_err(|_| {
                HachiError::NotFound(format!(
                    "{ENV_LOCAL_PATH} points to '{}' which does not exist",
                    local_path.display()
                ))
            })?;
            if !canonical.join("_cross_target").is_dir() {
                return Err(HachiError::InvalidManifest(format!(
                    "{ENV_LOCAL_PATH}='{}' is not a valid hachi stack root (missing _cross_target/)",
                    canonical.display()
                )));
            }
            return Ok(PinSource::LocalOverride {
                path: canonical,
                manifest: maybe_manifest,
            });
        }
    }

    if let Some(pin) = maybe_manifest {
        return Ok(PinSource::Manifest {
            pin,
            manifest_path: mpath,
        });
    }

    let legacy_stack = confine_repo_subpath(repo_root, &[CONFIG_DIR_NAME, "stack"])?;
    let legacy_cross =
        confine_repo_subpath(repo_root, &[CONFIG_DIR_NAME, "stack", "_cross_target"])?;
    if fs::symlink_metadata(&legacy_stack)
        .map(|m| m.is_dir())
        .unwrap_or(false)
        && fs::symlink_metadata(&legacy_cross)
            .map(|m| m.is_dir())
            .unwrap_or(false)
    {
        return Ok(PinSource::LegacySubtree {
            stack_root: legacy_stack,
        });
    }

    Err(HachiError::NotFound(format!(
        "neither {} nor {}/stack/ found under {}; run `hachi init` to configure this repository",
        mpath.display(),
        repo_root.join(CONFIG_DIR_NAME).display(),
        repo_root.display()
    )))
}

/// Parse `"Stack version X.Y.Z"` from the top of `STACK.md` if available (refusing symlinks).
pub fn parse_stack_version_from_md(stack_root: &Path) -> Option<String> {
    let text = read_regular_capped(&stack_root.join("STACK.md"), MAX_MANIFEST_BYTES).ok()?;
    stack_version_in_md(&text)
}

/// The `"Stack version X.Y.Z"` token near the top of `STACK.md` text.
pub(crate) fn stack_version_in_md(text: &str) -> Option<String> {
    for line in text.lines().take(12) {
        if let Some(rest) = line.strip_prefix("Stack version ") {
            let token = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches('.');
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "hachi-pin-{label}-{}-{}",
            std::process::id(),
            TMP_NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn redaction_masks_userinfo_and_query_located_in_the_original_url() {
        for (url, shown) in [
            ("https://host/repo.git?token=abc@def", "https://<redacted>"),
            (
                "https://host/repo.git#frag@ment-secret",
                "https://<redacted>",
            ),
            ("https://user:pa?ss@host/repo.git", "https://<redacted>"),
            (
                "https://user:secret@host/repo.git?sig=xyz",
                "https://<redacted>@host/repo.git?<redacted>",
            ),
            (
                "https://host/repo.git?sig=xyz",
                "https://host/repo.git?<redacted>",
            ),
            (
                "https://tok@host/repo.git",
                "https://<redacted>@host/repo.git",
            ),
            ("user:secret@host:org/repo", "<redacted>@host:org/repo"),
            ("git@github.com:org/repo.git", "git@github.com:org/repo.git"),
            ("https://host/repo.git", "https://host/repo.git"),
        ] {
            assert_eq!(redact_repo_url(url), shown, "{url}");
        }
        // Whatever the arrangement, no part of a query or fragment survives.
        for url in [
            "https://host/r.git?a=1@leak-one",
            "https://h/r?x@y#z@leak-two",
            "https://u@h/r?q@leak-three",
        ] {
            let shown = redact_repo_url(url);
            assert!(!shown.contains("leak"), "{url} -> {shown}");
        }
    }

    #[test]
    fn a_supplied_digest_is_validated_even_when_blank() {
        for blank in ["", "   "] {
            let err = normalize_sha256(blank).expect_err("blank digest");
            assert!(err.to_string().contains("blank"), "{err}");
        }
        let dir = scratch("blank-sha");
        let manifest = dir.join("hachi.toml");
        for value in ["\"\"", "\"  \""] {
            fs::write(
                &manifest,
                format!(
                    "[hachi]\nrepo = \"https://example.invalid/stack.git\"\nversion = \"v0.10.0\"\nsha256 = {value}\n"
                ),
            )
            .expect("write manifest");
            let err = read_manifest(&manifest).expect_err("blank sha256 in the pin");
            assert!(err.to_string().contains("blank"), "{err}");
        }
        let pin = HachiPin {
            repo: "https://example.invalid/stack.git".to_string(),
            version: "v0.10.0".to_string(),
            sha256: Some(String::new()),
        };
        assert!(write_manifest(&manifest, &pin).is_err());
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn every_ref_component_follows_git_ref_rules() {
        for good in [
            "v0.10.0",
            "release/0.10",
            "feature/a.b",
            "9e00638d04a867ea7a223d7266542eff1e5e1d8b",
            "main",
        ] {
            assert_eq!(validate_version_ref(good).expect(good), good);
        }
        for bad in [
            "release/.draft",
            ".hidden",
            "a/.b/c",
            "release/x.lock",
            "x.lock/y",
            "a//b",
            "/a",
            "a/",
            "a..b",
            "a.",
            "@",
            "a@{1}",
        ] {
            assert!(validate_version_ref(bad).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn manifest_columns_count_characters() {
        let dir = scratch("columns");
        let manifest = dir.join("hachi.toml");
        // Multi-byte characters precede the syntax error on its line.
        let text = "[hachi]\nrepo = \"https://example.invalid/démo/ünï\" version = 1x\n";
        fs::write(&manifest, text).expect("write");
        let span = toml::from_str::<HachiManifest>(text)
            .expect_err("malformed")
            .span()
            .expect("span");
        let line_start = text[..span.start].rfind('\n').map_or(0, |nl| nl + 1);
        let chars = text[line_start..span.start].chars().count() + 1;
        let bytes = span.start - line_start + 1;
        assert_ne!(
            chars, bytes,
            "the fixture must put multi-byte characters first"
        );
        let message = read_manifest(&manifest).expect_err("malformed").to_string();
        assert!(
            message.contains(&format!("line 2, column {chars}")),
            "{message}"
        );
        assert!(
            !message.contains("démo"),
            "values are never echoed: {message}"
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_replacement_that_cannot_take_the_originals_access_control_replaces_nothing() {
        let dir = scratch("keep-access");
        let path = dir.join("hachi.toml");
        fs::write(&path, "original").expect("write original");
        let refuse = |original: &Path, _: &File, _: &Path| -> Result<()> {
            Err(HachiError::io(
                original,
                std::io::Error::other("cannot give its replacement the same owner"),
            ))
        };
        let err = atomic_write_with(&path, b"replacement", &refuse).expect_err("refused");
        assert!(err.to_string().contains("same owner"), "{err}");
        assert_eq!(fs::read_to_string(&path).expect("read"), "original");
        assert_eq!(entries(&dir), ["hachi.toml"], "no temporary file is left");
        // A new file needs no access control from anywhere.
        atomic_write_with(&dir.join("new.toml"), b"new", &refuse).expect("create");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_failed_rename_leaves_the_original_in_place() {
        let dir = scratch("rename-fails");
        let dest = dir.join("dest");
        fs::create_dir_all(dest.join("occupied")).expect("non-empty directory");
        let tmp = dir.join("tmp");
        fs::write(&tmp, "replacement").expect("write");
        assert!(replace_file(&tmp, &dest).is_err());
        assert!(dest.join("occupied").is_dir(), "the original is untouched");
        assert_eq!(fs::read_to_string(&tmp).expect("tmp"), "replacement");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch("perms");
        for mode in [0o600, 0o640, 0o755] {
            let path = dir.join(format!("file-{mode:o}"));
            fs::write(&path, "before").expect("write");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod");
            atomic_write_no_symlink(&path, b"after").expect("replace");
            assert_eq!(fs::read_to_string(&path).expect("read"), "after");
            let kept = fs::metadata(&path).expect("stat").permissions().mode() & 0o7777;
            assert_eq!(kept, mode, "mode {mode:o} became {kept:o}");
        }
        // A new file gets the ordinary creation mode, not an owner-only one.
        let plain = dir.join("plain");
        fs::write(&plain, "x").expect("write plain");
        let created = dir.join("created");
        atomic_write_no_symlink(&created, b"x").expect("create");
        assert_eq!(
            fs::metadata(&created).expect("stat").permissions().mode() & 0o7777,
            fs::metadata(&plain).expect("stat").permissions().mode() & 0o7777
        );
        assert_eq!(
            entries(&dir)
                .iter()
                .filter(|n| n.starts_with(".hachi-"))
                .count(),
            0
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// A group this user belongs to other than `gid`, if any.
    #[cfg(unix)]
    fn another_group_than(gid: libc::gid_t) -> Option<libc::gid_t> {
        let mut groups: Vec<libc::gid_t> = vec![0; 256];
        // SAFETY: `groups` has room for 256 entries.
        let count = unsafe { libc::getgroups(256, groups.as_mut_ptr()) };
        let count = usize::try_from(count).ok()?;
        groups[..count].iter().copied().find(|&g| g != gid)
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_group() {
        use std::os::unix::fs::MetadataExt;

        let dir = scratch("group");
        let path = dir.join("hachi.toml");
        fs::write(&path, "before").expect("write");
        let original_gid = fs::metadata(&path).expect("stat").gid();
        let Some(other) = another_group_than(original_gid) else {
            fs::remove_dir_all(&dir).expect("cleanup");
            return; // a user in a single group cannot set up this case
        };
        std::os::unix::fs::chown(&path, None, Some(other)).expect("chgrp to another own group");
        atomic_write_no_symlink(&path, b"after").expect("replace");
        assert_eq!(fs::read_to_string(&path).expect("read"), "after");
        assert_eq!(fs::metadata(&path).expect("stat").gid(), other);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(target_os = "macos")]
    fn acl_listing(path: &Path) -> String {
        let out = std::process::Command::new("/bin/ls")
            .arg("-le")
            .arg(path)
            .output()
            .expect("ls -le");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[cfg(target_os = "macos")]
    fn chmod_acl(args: &[&str], path: &Path) {
        let status = std::process::Command::new("/bin/chmod")
            .args(args)
            .arg(path)
            .status()
            .expect("chmod");
        assert!(status.success(), "chmod {args:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_replaced_file_keeps_its_acl_and_never_gains_an_inherited_one() {
        let dir = scratch("acl");
        // A file with an explicit ACL entry keeps it.
        let with_acl = dir.join("with-acl.toml");
        fs::write(&with_acl, "before").expect("write");
        chmod_acl(&["+a", "group:everyone deny write"], &with_acl);
        assert!(acl_listing(&with_acl).contains("deny write"));
        atomic_write_no_symlink(&with_acl, b"after").expect("replace");
        assert_eq!(fs::read_to_string(&with_acl).expect("read"), "after");
        assert!(
            acl_listing(&with_acl).contains("group:everyone deny write"),
            "{}",
            acl_listing(&with_acl)
        );

        // A directory whose ACL is inherited by new files: a file without an ACL stays without.
        let inheriting = dir.join("inheriting");
        fs::create_dir_all(&inheriting).expect("mkdir");
        let plain = inheriting.join("plain.toml");
        fs::write(&plain, "before").expect("write");
        chmod_acl(
            &["+a", "group:everyone allow read,file_inherit"],
            &inheriting,
        );
        let fresh = inheriting.join("fresh.toml");
        fs::write(&fresh, "x").expect("write");
        assert!(
            acl_listing(&fresh).contains("allow read"),
            "new files inherit the entry: {}",
            acl_listing(&fresh)
        );
        atomic_write_no_symlink(&plain, b"after").expect("replace");
        assert!(
            !acl_listing(&plain).contains("allow read"),
            "the replacement widened access: {}",
            acl_listing(&plain)
        );
        chmod_acl(&["-N"], &inheriting);
        fs::remove_dir_all(&dir).expect("cleanup");
    }
}
