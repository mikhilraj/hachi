use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::cache::CacheLease;
use crate::dir::{self, Dir, EntryIdentity, EntryKind};
use crate::error::{HachiError, Result};

/// Default git repository URL for the reusable `hachi` stack.
pub const DEFAULT_STACK_REPO: &str = "https://github.com/mikhilraj/hachi.git";

/// Consumer configuration directory at the root of an application repository.
pub const CONFIG_DIR_NAME: &str = ".hachi";
pub const LEGACY_CONFIG_DIR_NAME: &str = ".code-generation-config";

pub fn is_config_dir_name(name: &str) -> bool {
    matches!(name, CONFIG_DIR_NAME | LEGACY_CONFIG_DIR_NAME)
}

pub(crate) fn strip_config_prefix(path: &str) -> Option<&str> {
    let (name, tail) = path.split_once('/')?;
    is_config_dir_name(name).then_some(tail)
}

// A dangling link or inaccessible .hachi must not silently redirect a read or
// write to the legacy tree. Callers still open the selected entry without following links.
pub(crate) fn config_dir_name(repo_root: &Path) -> &'static str {
    if fs::symlink_metadata(repo_root.join(CONFIG_DIR_NAME))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && fs::symlink_metadata(repo_root.join(LEGACY_CONFIG_DIR_NAME)).is_ok()
    {
        LEGACY_CONFIG_DIR_NAME
    } else {
        CONFIG_DIR_NAME
    }
}

pub fn resolve_config_dir(repo_root: &Path) -> PathBuf {
    repo_root.join(config_dir_name(repo_root))
}

/// Per-repo stack pin manifest filename inside the configuration directory.
pub const MANIFEST_FILE_NAME: &str = "hachi.toml";

/// Environment variable that points directly to a local uncommitted `hachi` checkout.
pub const ENV_LOCAL_PATH: &str = "HACHI_LOCAL_PATH";

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;
static TMP_NONCE: AtomicU64 = AtomicU64::new(0);

/// Parsed `hachi.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HachiManifest {
    #[serde(deserialize_with = "deserialize_pin_table")]
    pub hachi: HachiPin,
}

/// Serde also accepts a struct as a sequence of its fields. Check the TOML shape before
/// deserializing the pin so that every accepted manifest has a table we can rewrite.
fn deserialize_pin_table<'de, D>(deserializer: D) -> std::result::Result<HachiPin, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct PinTable;

    impl<'input> serde::de::Visitor<'input> for PinTable {
        type Value = HachiPin;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a [hachi] table")
        }

        fn visit_map<A>(self, map: A) -> std::result::Result<HachiPin, A::Error>
        where
            A: serde::de::MapAccess<'input>,
        {
            // Forward the original field deserializers to retain their source positions.
            HachiPin::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }

    deserializer.deserialize_map(PinTable)
}

/// `[hachi]` table inside `hachi.toml`.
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

/// Where a consumer repository's stack comes from, found before any cache population.
#[derive(Debug)]
pub(crate) enum PinSource {
    /// `HACHI_LOCAL_PATH`: the checkout at `path`, opened as `stack`.
    LocalOverride {
        path: PathBuf,
        stack: Dir,
        manifest: Option<HachiPin>,
    },
    /// The pin of `hachi.toml`.
    Manifest { pin: HachiPin },
    /// The vendored `stack/` at `stack_root`, opened as `stack`.
    LegacySubtree { stack_root: PathBuf, stack: Dir },
}

/// A [`PinSource`] with the repository's configuration directory as it was opened to find it.
#[derive(Debug)]
pub(crate) struct PinLookup {
    /// The selected config directory, opened once from the repository root without following a
    /// symlink; `None` when the repository has none.
    pub(crate) config: Option<Dir>,
    pub(crate) source: PinSource,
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
    /// `app_root` as opened once while resolving: every product and configuration read goes
    /// through this handle. `None` when the repository has no config directory.
    pub(crate) app_dir: Option<Arc<Dir>>,
    /// `stack_root` as opened while resolving (for a cached pin, the verified `stack/` directory
    /// of its lease): every stack read goes through this handle.
    pub(crate) stack_dir: Arc<Dir>,
}

/// Validate a git repository URL against a strict protocol allowlist and argument injection.
///
/// Permits ONLY:
/// 1. Explicit safe URL schemes: `https://`, `http://`, `ssh://`, `git://`, `file://`.
/// 2. SCP-style SSH remotes: `[user@]host:path`.
///
/// Rejects all external git remote helpers (`<helper>::<address>`), unknown schemes, embedded
/// credentials (any `userinfo@` in `http(s)://` and `file://`, any `user:password@` elsewhere),
/// an ambiguous authority (a `?` or `#`, or more than one `@`, before the first `/` of an
/// `http(s)://`, `ssh://` or `git://` URL), a query string or fragment on those URLs and on SCP-style
/// remotes (where signed URLs carry their tokens), leading `-`, whitespace, control characters,
/// and NUL bytes. Every diagnostic shows the URL through [`redact_repo_url`], so a rejected
/// credential is never echoed.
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
                // The authority runs to the first `/`, which is where git and its SSH transport
                // end it whatever a `?`, `#` or `@` inside suggests: `ssh://review:22?marker@host/`
                // names the user `review:22?marker` (a name and a password) on `host`, not port
                // 22. Such an authority is refused as ambiguous rather than read either way.
                let authority = rest.split('/').next().unwrap_or_default();
                if authority.contains(['?', '#']) || authority.matches('@').count() > 1 {
                    return Err(HachiError::InvalidManifest(format!(
                        "[hachi] repo URL has an ambiguous '?', '#' or '@' before the first '/' of its path: '{shown}'; write it as scheme://[user@]host[:port]/path, without credentials"
                    )));
                }
                let host_port = if let Some((userinfo, hp)) = authority.split_once('@') {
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
                // Signed URLs carry their tokens in the query; git needs neither a query nor a
                // fragment on any of these transports, so neither is ever stored in the pin or
                // shown.
                if rest.contains(['?', '#']) {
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
        // As for URLs, a query or fragment marker (where a token could travel) is never stored.
        if trimmed.contains(['?', '#']) {
            return Err(HachiError::InvalidManifest(format!(
                "[hachi] repo must not carry a '?' or '#': '{shown}'"
            )));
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
/// URL cannot leak a credential through its own error message. The user name of an SCP-style
/// remote (`user@host:path`) is masked like the one of an `ssh://` URL. Everything from the first
/// `?` or `#` (a query string or fragment, where signed URLs carry their tokens) is masked as
/// well.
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
        .filter(|&at| !prefix.is_empty() || rest[..at].contains(':'))
        .or_else(|| {
            // An SCP-style remote's user name ends at the `@` before its host.
            split_scp_remote(rest)
                .filter(|_| prefix.is_empty())
                .and_then(|(user_and_host, _)| user_and_host.find('@'))
        });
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
pub(crate) fn split_scp_remote(url: &str) -> Option<(&str, &str)> {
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
        if let Some(problem) = dir::component_problem(segment) {
            return Err(HachiError::PathEscape(format!(
                "invalid path component '{segment}' below '{}': it is {problem}",
                repo_root.display()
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
/// Prefers `.hachi/` then `.code-generation-config/` (refusing symlinks) and stops
/// at the nearest `.git` repository boundary so an unconfigured nested git repo never climbs out
/// to an enclosing ancestor's configuration directory. Fails with `NotFound` if `start` does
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
        let cfg_candidate = resolve_config_dir(&cur);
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

/// Path to the selected `hachi.toml` under `repo_root`.
pub fn manifest_path(repo_root: &Path) -> PathBuf {
    resolve_config_dir(repo_root).join(MANIFEST_FILE_NAME)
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

/// Read and validate the pin manifest at `path`, refusing a symlink as the manifest or as its
/// directory.
pub fn read_manifest(path: &Path) -> Result<HachiPin> {
    let (dir, name) = open_parent(path)?;
    read_manifest_at(&dir, name)?.ok_or_else(|| {
        HachiError::io(
            path,
            io::Error::new(io::ErrorKind::NotFound, "no pin manifest there"),
        )
    })
}

/// The directory holding `path` (opened without following a symlink as its last component) and
/// the file name `path` ends in.
fn open_parent(path: &Path) -> Result<(Dir, &str)> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str()))
    else {
        return Err(HachiError::InvalidManifest(format!(
            "'{}' does not name a file",
            path.display()
        )));
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    Ok((Dir::open(parent)?, name))
}

/// The validated pin manifest `name` of the opened directory `dir`; `Ok(None)` only when nothing
/// is there.
///
/// A symlink, directory, FIFO or other non-regular entry is an error rather than "absent", so a
/// malformed pin never falls back silently to a legacy vendored stack.
pub(crate) fn read_manifest_at(dir: &Dir, name: &str) -> Result<Option<HachiPin>> {
    Ok(read_manifest_document_at(dir, name)?.map(|manifest| manifest.pin))
}

/// A pin manifest as read: its validated pin and the whole TOML document it came from.
///
/// A rewrite through [`write_manifest_preserving_in`] sets only the pin's own keys, so every
/// other key and table a repository keeps in `hachi.toml` (`[hachi].owner`, `[automation]`, a
/// top-level scalar) survives an upgrade.
pub(crate) struct ManifestDocument {
    pub(crate) pin: HachiPin,
    pub(crate) document: toml::Table,
}

/// [`read_manifest_at`] with the parsed TOML document the pin was taken from.
pub(crate) fn read_manifest_document_at(dir: &Dir, name: &str) -> Result<Option<ManifestDocument>> {
    let path = dir.path().join(name);
    let not_regular = || {
        HachiError::InvalidManifest(format!(
            "{} exists but is not a regular file",
            path.display()
        ))
    };
    match dir.kind(name)? {
        None => return Ok(None),
        Some(EntryKind::File) => {}
        Some(EntryKind::Symlink) => {
            return Err(HachiError::PathEscape(format!(
                "refusing to read symlinked manifest '{}'",
                path.display()
            )));
        }
        Some(_) => return Err(not_regular()),
    }
    let (file, len) = dir.open_file(name)?.ok_or_else(not_regular)?;
    let text = read_text_capped(file, len, &path, MAX_MANIFEST_BYTES)?;
    let document: toml::Table = toml::from_str(&text)
        .map_err(|err| manifest_parse_error(&path, &text, Some(&err), "TOML syntax error"))?;
    let mut pin = parse_pin_table(&document).map_err(|problem| {
        // Values no longer carry source spans. Ask the typed parser for the
        // location only on failure, without echoing any of the source text.
        let err = toml::from_str::<HachiManifest>(&text).err();
        manifest_parse_error(&path, &text, err.as_ref(), &problem)
    })?;
    pin.repo = validate_repo_url(&pin.repo)?;
    pin.version = validate_version_ref(&pin.version)?;
    // A present `sha256`, even a blank one, must be a valid digest.
    pin.sha256 = pin.sha256.as_deref().map(normalize_sha256).transpose()?;
    Ok(Some(ManifestDocument { pin, document }))
}

/// The manifest shape every parse diagnostic restates.
const MANIFEST_SHAPE: &str =
    "a [hachi] table with string keys `repo` and `version` and an optional string `sha256`";

/// Where in `text` the TOML parse error `err` is, as ` at line L, column C` (empty when the
/// parser names no position).
///
/// Diagnostics about a configuration file use this instead of the parser's own message: TOML
/// and serde messages quote the offending value or source line, which can hold a credential (a
/// token-bearing URL, also one placed under the wrong key) that must not reach CLI or MCP output.
pub(crate) fn toml_error_position(text: &str, err: &toml::de::Error) -> String {
    err.span().map_or(String::new(), |span| {
        let upto = &text.as_bytes()[..span.start.min(text.len())];
        let line = upto.iter().filter(|&&b| b == b'\n').count() + 1;
        let line_start = upto
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |nl| nl + 1);
        // Columns count characters, not UTF-8 bytes, as an editor shows them.
        let column = String::from_utf8_lossy(&upto[line_start..]).chars().count() + 1;
        format!(" at line {line}, column {column}")
    })
}

/// A `hachi.toml` parse diagnostic naming the file, the position and the expected shape; the
/// parser's own message is never used (see [`toml_error_position`]).
fn manifest_parse_error(
    path: &Path,
    text: &str,
    err: Option<&toml::de::Error>,
    problem: &str,
) -> HachiError {
    let position = err
        .map(|err| toml_error_position(text, err))
        .unwrap_or_default();
    HachiError::InvalidManifest(format!(
        "failed to parse {}{position}: {problem}; expected {MANIFEST_SHAPE}",
        path.display()
    ))
}

/// Check the TOML types before converting the table. The value deserializer can
/// turn a TOML date or time into a string.
fn parse_pin_table(document: &toml::Table) -> std::result::Result<HachiPin, String> {
    let Some(hachi) = document.get("hachi") else {
        return Err("no [hachi] table".to_string());
    };
    let Some(pin) = hachi.as_table() else {
        return Err(format!(
            "`hachi` is a TOML {}, not a table",
            hachi.type_str()
        ));
    };
    for (key, required) in [("repo", true), ("version", true), ("sha256", false)] {
        match pin.get(key) {
            None if required => return Err(format!("[hachi] has no `{key}`")),
            None | Some(toml::Value::String(_)) => {}
            Some(value) => {
                return Err(format!(
                    "[hachi] `{key}` is a TOML {}, not a string",
                    value.type_str()
                ));
            }
        }
    }
    hachi
        .clone()
        .try_into()
        .map_err(|_| "the [hachi] table does not match the expected shape".to_string())
}

/// Render and atomically write the pin manifest at `path` in strict TOML 1.0, creating its
/// directory when missing; neither that directory nor the manifest may be a symlink (see
/// [`write_manifest_in`]). The pin is validated before anything is created or written.
pub fn write_manifest(path: &Path, pin: &HachiPin) -> Result<()> {
    let text = render_manifest(pin)?;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(err) = fs::symlink_metadata(parent)
    {
        if err.kind() != io::ErrorKind::NotFound {
            return Err(HachiError::io(parent, err));
        }
        fs::create_dir_all(parent).map_err(|e| HachiError::io(parent, e))?;
    }
    let (dir, name) = open_parent(path)?;
    write_manifest_text(&dir, name, &text, Publication::Normal)
}

/// Render and atomically write the pin manifest `name` of the opened directory `dir` (see
/// [`atomic_write_in`]), refusing a symlink or directory in its place.
pub(crate) fn write_manifest_in(
    dir: &Dir,
    name: &str,
    pin: &HachiPin,
    publication: Publication<'_>,
) -> Result<()> {
    let text = render_manifest(pin)?;
    write_manifest_text(dir, name, &text, publication)
}

/// Render and write the pin manifest `name` of the opened directory `dir` as a new file only
/// (see [`create_new_in`]): anything at `name`, even an entry created after the caller looked
/// for one, is refused with [`HachiError::AlreadyExists`] and left exactly as it is.
pub(crate) fn create_manifest_in(dir: &Dir, name: &str, pin: &HachiPin) -> Result<()> {
    let text = render_manifest(pin)?;
    create_new_in(dir, name, &mut text.as_bytes())
}

/// Render and atomically write the pin manifest `name` of the opened directory `dir` with `pin`'s
/// keys set and every other key and table of `document` kept (see [`ManifestDocument`]).
pub(crate) fn write_manifest_preserving_in(
    dir: &Dir,
    name: &str,
    pin: &HachiPin,
    document: &toml::Table,
) -> Result<()> {
    let text = render_manifest_preserving(pin, document)?;
    write_manifest_text(dir, name, &text, Publication::Normal)
}

/// Refuse a rendered manifest this code could not read back: reading one is capped at
/// [`MAX_MANIFEST_BYTES`], so writing a longer one would publish a pin every later command
/// rejects. Checked on the rendered text, before anything is written, because a rewrite can
/// be longer than the manifest it replaces (the header above its first key, a digest line, or
/// the serializer's spelling of a kept table).
fn ensure_manifest_fits(text: &str) -> Result<()> {
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(HachiError::InvalidManifest(format!(
            "the rendered manifest is {} bytes, over the {MAX_MANIFEST_BYTES} byte limit a manifest must be read back under; nothing was written: shorten the manifest's own keys and tables and retry",
            text.len()
        )));
    }
    Ok(())
}

fn write_manifest_text(
    dir: &Dir,
    name: &str,
    text: &str,
    publication: Publication<'_>,
) -> Result<()> {
    ensure_manifest_fits(text)?;
    let path = dir.path().join(name);
    match dir.kind(name)? {
        Some(EntryKind::Symlink) => Err(HachiError::PathEscape(format!(
            "refusing to overwrite symlinked manifest '{}'",
            path.display()
        ))),
        Some(EntryKind::Dir) => Err(HachiError::InvalidManifest(format!(
            "manifest path '{}' is a directory",
            path.display()
        ))),
        _ => publish_in(dir, name, &mut text.as_bytes(), true, publication).map(|_| ()),
    }
}

/// The header every written `hachi.toml` carries above its first key.
const MANIFEST_HEADER: &str = "# Stack pin manifest for this repository (S-67).\n\
# Override locally with HACHI_LOCAL_PATH=/path/to/hachi without editing this file.\n\n";

/// The validated `pin` as `hachi.toml` text.
fn render_manifest(pin: &HachiPin) -> Result<String> {
    let repo = validate_repo_url(&pin.repo)?;
    let version = validate_version_ref(&pin.version)?;
    let sha_opt = pin.sha256.as_deref().map(normalize_sha256).transpose()?;

    let mut out = String::from(MANIFEST_HEADER);
    out.push_str("[hachi]\n");
    out.push_str(&format!("repo = {}\n", toml_quote(&repo)));
    out.push_str(&format!("version = {}\n", toml_quote(&version)));
    if let Some(sha) = sha_opt {
        out.push_str(&format!("sha256 = {}\n", toml_quote(&sha)));
    }
    ensure_manifest_fits(&out)?;
    Ok(out)
}

/// The validated `pin` as `hachi.toml` text, with every key and table `document` holds besides
/// the pin's own `[hachi]` keys (`repo`, `version`, `sha256`) kept.
///
/// The document is re-serialized, so its comments and key order are not carried over; its data
/// is. `sha256` is removed from `[hachi]` when `pin` has none, so a digest never survives an
/// upgrade that unset it.
fn render_manifest_preserving(pin: &HachiPin, document: &toml::Table) -> Result<String> {
    let repo = validate_repo_url(&pin.repo)?;
    let version = validate_version_ref(&pin.version)?;
    let sha_opt = pin.sha256.as_deref().map(normalize_sha256).transpose()?;

    let mut document = document.clone();
    let Some(hachi) = document
        .get_mut("hachi")
        .and_then(|value| value.as_table_mut())
    else {
        return Err(HachiError::InvalidManifest(
            "[hachi] is not a TOML table".to_string(),
        ));
    };
    hachi.insert("repo".to_string(), toml::Value::String(repo));
    hachi.insert("version".to_string(), toml::Value::String(version));
    match sha_opt {
        Some(sha) => {
            hachi.insert("sha256".to_string(), toml::Value::String(sha));
        }
        None => {
            hachi.remove("sha256");
        }
    }
    let body = toml::to_string(&document).map_err(|_| {
        HachiError::InvalidManifest("the manifest could not be rendered as TOML".to_string())
    })?;
    let rendered = format!("{MANIFEST_HEADER}{body}");
    ensure_manifest_fits(&rendered)?;
    Ok(rendered)
}

/// Atomically stream `source` to the entry `name` of the opened directory `dir`, never through a
/// symlink, and with every step relative to that held directory handle.
///
/// When `name` already holds a regular file, the replacement is staged in a private directory
/// created beside it for this one write: its owner's alone from the start (mode `0700` with any
/// inherited ACL removed on Unix, a protected owner-only DACL on Windows), so nobody else can
/// reach the bytes while they are written. The staged file then takes the original's access
/// control (on Unix its owner, group, permission bits and ACL, the extended ACL on macOS and the
/// POSIX access ACL on Linux; on Windows its owner, primary group and DACL) and only then is it
/// renamed over the original, and the private directory removed. Replacing a file therefore
/// never widens who can read or change it, not even while the replacement is written, and it
/// works for an original that denies writing to everyone (mode `0444` or a `deny write` ACL
/// entry), which is never written to. When that access control cannot be given to the
/// replacement (for example a file owned by another user), nothing is replaced and the original
/// stays exactly as it was. A new file is created without replacing anything that appeared at its
/// name meanwhile (see [`create_new_in`]), so it gets the usual creation mode and inherited ACL.
/// A caller that must never replace a file, not even one that appears after it looked, calls
/// [`create_new_in`] itself.
fn atomic_write_in(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    publication: Publication<'_>,
) -> Result<EntryIdentity> {
    atomic_write_with(dir, name, source, &access::copy, publication)
}

/// A durable marker must reach disk before a journaled file becomes visible. Both require
/// an atomic rename: an exclusive copy would publish a different inode before it was ready.
pub(crate) enum Publication<'a> {
    Normal,
    Durable,
    /// Record both possible locations before the rename. The staging components
    /// are relative to the same held directory as the destination.
    Journaled(&'a mut dyn FnMut(EntryIdentity, &[&str]) -> Result<()>),
}

impl Publication<'_> {
    fn prepare(&mut self, staged: &File, path: &Path, staging: &[&str]) -> Result<EntryIdentity> {
        let identity = dir::file_identity(staged).map_err(|e| HachiError::io(path, e))?;
        match self {
            Self::Normal => {}
            Self::Durable => staged.sync_all().map_err(|e| HachiError::io(path, e))?,
            Self::Journaled(record) => record(identity, staging)?,
        }
        Ok(identity)
    }
}

/// Publish a staged file under its descriptor's identity. For durable writes also persist
/// the rename through the held directory on Unix.
pub(crate) fn publish_in(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    replace: bool,
    publication: Publication<'_>,
) -> Result<EntryIdentity> {
    #[cfg(unix)]
    let durable = matches!(publication, Publication::Durable);
    let identity = if replace {
        atomic_write_in(dir, name, source, publication)?
    } else {
        create_new_in_with_identity(dir, name, source, publication)?
    };
    #[cfg(unix)]
    if durable {
        dir.as_fd()
            .try_clone_to_owned()
            .and_then(|fd| File::from(fd).sync_all())
            .map_err(|e| HachiError::io(dir.path(), e))?;
    }
    Ok(identity)
}

/// What the replacement is called inside its private staging directory.
const STAGED_NAME: &str = "replacement";

/// Relative names passed to a journaled publication before the final rename.
pub(crate) fn is_staging_path(parts: &[String]) -> bool {
    match parts {
        [tmp] => tmp.starts_with(".hachi-tmp-") && is_init_artifact(tmp),
        [dir, file] => {
            file == STAGED_NAME && dir.starts_with(".hachi-stage-") && is_init_artifact(dir)
        }
        _ => false,
    }
}

/// Make the directory `dir`, just created private (see [`Dir::create_dir`]), its owner's alone,
/// checked: on Unix mode `0700` without any ACL entry (one inherited from its parent is removed,
/// so nothing created inside inherits one either); on Windows the protected owner-only DACL it
/// was created with.
pub(crate) fn make_private(dir: &Dir) -> Result<()> {
    access::make_private(dir).map_err(|e| HachiError::io(dir.path(), e))
}

/// [`atomic_write_in`] with the original's access control given to the replacement by
/// `keep_access(original, replacement)` (injectable for tests), returning the written file's
/// staging identity (see [`publish_in`]).
fn atomic_write_with(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    keep_access: &dyn Fn(&File, &File) -> io::Result<()>,
    publication: Publication<'_>,
) -> Result<EntryIdentity> {
    let path = dir.path().join(name);
    let original = match dir.kind(name)? {
        None => return create_new_in_with_identity(dir, name, source, publication),
        Some(EntryKind::Symlink) => return Err(symlink_refused(&path)),
        Some(EntryKind::File) => dir.open_file(name)?.map(|(file, _)| file),
        Some(_) => None,
    }
    .ok_or_else(|| {
        HachiError::InvalidManifest(format!(
            "'{}' exists and is not a regular file",
            path.display()
        ))
    })?;
    let (stage, stage_name, identity) =
        stage_replacement(dir, &path, source, original, keep_access, publication)?;
    let replaced = (|| {
        // Checked again right before the rename, so a symlink put there meanwhile is refused.
        if dir.kind(name)? == Some(EntryKind::Symlink) {
            return Err(symlink_refused(&path));
        }
        stage.rename(STAGED_NAME, dir, name)
    })();
    if replaced.is_err() {
        let _ = stage.remove_file(STAGED_NAME);
    }
    let _ = dir.remove_dir(&stage_name);
    replaced.map(|()| identity)
}

fn symlink_refused(path: &Path) -> HachiError {
    HachiError::PathEscape(format!(
        "refusing to overwrite symlink '{}'",
        path.display()
    ))
}

/// Prepare the replacement in a private directory. The caller publishes the staged
/// inode by rename and removes the directory.
fn stage_replacement(
    dir: &Dir,
    path: &Path,
    source: &mut dyn Read,
    original: File,
    keep_access: &dyn Fn(&File, &File) -> io::Result<()>,
    mut publication: Publication<'_>,
) -> Result<(Dir, String, EntryIdentity)> {
    let stage_name = temp_name("stage");
    let stage = dir.create_dir(&stage_name, true)?;
    let prepared = (|| {
        make_private(&stage)?;
        let staged_path = stage.path().join(STAGED_NAME);
        let mut staged = stage.create_file(STAGED_NAME, true)?;
        io::copy(source, &mut staged)
            .and_then(|_| staged.flush())
            .map_err(|e| HachiError::io(&staged_path, e))?;
        keep_access(&original, &staged).map_err(|err| {
            HachiError::io(
                path,
                io::Error::new(err.kind(), format!("{err}; the file is left unchanged")),
            )
        })?;
        // Before publication, from the staging descriptor itself: the rename below keeps this
        // identity, so it names the file this call wrote and no later replacement of `name`.
        publication.prepare(&staged, &staged_path, &[&stage_name, STAGED_NAME])
    })();
    if prepared.is_err() {
        let _ = stage.remove_file(STAGED_NAME);
        let _ = dir.remove_dir(&stage_name);
    }
    prepared.map(|identity| (stage, stage_name, identity))
}

/// Create the new entry `name` of `dir` with what `source` holds, never replacing, nor writing
/// into, anything that is there or appears there meanwhile: a create-only write.
///
/// The bytes go to a temporary file beside it, which is then renamed to `name` in one step that
/// refuses an existing destination (see [`Dir::rename_new`]). A file system that has no such step
/// (exFAT on macOS, for example) gets `name` created exclusively instead, which every file system
/// can do, and the staged bytes copied into it: a reader may then find the file before it is
/// complete, but nothing is ever replaced. Either way an entry at `name`, even one created after
/// the caller looked, is refused with [`HachiError::AlreadyExists`] and left exactly as it is.
/// A staging failure creates no destination. A failed exclusive copy can leave a partial file.
pub(crate) fn create_new_in(dir: &Dir, name: &str, source: &mut dyn Read) -> Result<()> {
    create_new_in_with_identity(dir, name, source, Publication::Normal).map(|_| ())
}

/// [`create_new_in`] that also returns the written file's identity, taken from its staging file
/// descriptor before the no-replace rename publishes it (see
/// [`publish_in`]). On the exclusive-create path the identity comes from the
/// created file's own descriptor, which no rename follows.
fn create_new_in_with_identity(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    publication: Publication<'_>,
) -> Result<EntryIdentity> {
    create_new_with(dir, name, source, publication, &|dir, from, to| {
        dir.rename_new(from, dir, to)
    })
}

/// [`create_new_in`] with the no-replace rename `rename_new(dir, from, to)` (injectable for
/// tests), returning the written file's staging identity.
fn create_new_with(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    mut publication: Publication<'_>,
    rename_new: &dyn Fn(&Dir, &str, &str) -> Result<()>,
) -> Result<EntryIdentity> {
    let tmp = temp_name("tmp");
    let path = dir.path().join(&tmp);
    let staged_identity = {
        let mut staged = dir.create_file(&tmp, false)?;
        io::copy(source, &mut staged)
            .and_then(|_| staged.flush())
            .map_err(|e| HachiError::io(&path, e))
            .and_then(|()| publication.prepare(&staged, &path, &[&tmp]))
    };
    let identity = match staged_identity {
        Ok(identity) => identity,
        Err(err) => {
            let _ = dir.remove_file(&tmp);
            return Err(err);
        }
    };
    let published = match rename_new(dir, &tmp, name) {
        Ok(()) => return Ok(identity),
        Err(HachiError::Io { source, .. })
            if source.kind() == io::ErrorKind::Unsupported
                && matches!(publication, Publication::Normal) =>
        {
            copy_into_new(dir, &tmp, name)
        }
        Err(err) => Err(err),
    };
    let _ = dir.remove_file(&tmp);
    published.map_err(|err| match err {
        HachiError::Io { source, .. } if source.kind() == io::ErrorKind::AlreadyExists => {
            HachiError::AlreadyExists(format!(
                "'{}' already exists (another writer published it first)",
                dir.path().join(name).display()
            ))
        }
        other => other,
    })
}

/// Copy the staged file `staged` of `dir` into its entry `name`, created exclusively, for a file
/// system that cannot rename without replacing (see [`create_new_in`]), returning the created
/// file's identity from its own descriptor. An entry already there is an error of kind
/// `AlreadyExists`.
fn copy_into_new(dir: &Dir, staged: &str, name: &str) -> Result<EntryIdentity> {
    let (mut source, _) = dir.open_file(staged)?.ok_or_else(|| {
        HachiError::io(
            dir.path().join(staged),
            io::Error::new(io::ErrorKind::NotFound, "the staged file disappeared"),
        )
    })?;
    copy_exclusively(dir, name, &mut source)
}

/// Never unlink `name` on failure. Another writer can replace it between an identity check
/// and removal, or edit the same file in place.
fn copy_exclusively(dir: &Dir, name: &str, source: &mut impl Read) -> Result<EntryIdentity> {
    let mut file = dir.create_file(name, false)?;
    io::copy(source, &mut file)
        .and_then(|_| file.flush())
        .map_err(|err| {
            HachiError::io(
                dir.path().join(name),
                io::Error::new(
                    err.kind(),
                    format!(
                        "{err}. The destination may be incomplete. Inspect it before retrying."
                    ),
                ),
            )
        })?;
    dir::file_identity(&file).map_err(|e| HachiError::io(dir.path().join(name), e))
}

/// A unique name for a temporary entry: `.hachi-<label>-<pid>-<seq>-<nanos>`.
pub(crate) fn temp_name(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = TMP_NONCE.fetch_add(1, Ordering::Relaxed);
    format!(".hachi-{label}-{}-{seq}-{nanos}", std::process::id())
}

/// Temporary entries that can be left in a template tree by an interrupted write.
/// A matching name excludes an entry from queries, but never authorizes its removal.
pub(crate) fn is_init_artifact(name: &str) -> bool {
    let mut parts = name.rsplitn(4, '-');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    }) && parts.next().is_some_and(|prefix| {
        // Include volumes that compare uppercase names (e.g. dotless i) and
        // volumes that apply full case folding (e.g. the st ligature).
        matches!(
            crate::casefold::case_fold(&prefix.to_uppercase()).as_str(),
            ".hachi-tmp" | ".hachi-stage" | ".hachi-retired" | ".hachi-rollback"
        )
    })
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

/// Giving a replacement file the access control of the file it replaces, and keeping a staging
/// directory private.
#[cfg(unix)]
mod access {
    use std::fs::{self, File};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use crate::acl;
    use crate::dir::Dir;

    /// Make the freshly created staging directory `stage` its owner's alone: no ACL entry (one
    /// inherited from the directory it was created in is removed, so nothing created inside
    /// inherits one either) and mode `0700`, both checked.
    pub(super) fn make_private(stage: &Dir) -> io::Result<()> {
        let fd = stage.as_fd().as_raw_fd();
        acl::clear(fd)?;
        // SAFETY: `fd` is the open directory descriptor of `stage`.
        if unsafe { libc::fchmod(fd, 0o700) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `stat` is plain data that `fstat` fills in.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is open and `stat` is a valid out-pointer.
        if unsafe { libc::fstat(fd, &mut stat) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: reads the effective user ID only.
        let owner = unsafe { libc::geteuid() };
        if stat.st_uid != owner || stat.st_mode & 0o7777 != 0o700 {
            return Err(io::Error::other(
                "the staging directory could not be made private to its owner",
            ));
        }
        Ok(())
    }

    /// Give `replacement` the owner, group, permission bits and ACL of the regular file
    /// `original`, or fail.
    pub(super) fn copy(original: &File, replacement: &File) -> io::Result<()> {
        let refuse = |what: &str, err: io::Error| {
            io::Error::new(
                err.kind(),
                format!("cannot give its replacement the same {what} ({err})"),
            )
        };
        let want = original.metadata()?;
        let have = replacement.metadata()?;
        // Owner and group first: changing them can clear the set-user-ID and set-group-ID bits.
        if (have.uid(), have.gid()) != (want.uid(), want.gid()) {
            std::os::unix::fs::fchown(replacement, Some(want.uid()), Some(want.gid()))
                .map_err(|e| refuse("owner and group", e))?;
        }
        acl::copy(original, replacement).map_err(|e| refuse("access control list", e))?;
        replacement
            .set_permissions(fs::Permissions::from_mode(want.mode() & 0o7777))
            .map_err(|e| refuse("permissions", e))?;
        let got = replacement.metadata()?;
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
}

/// Giving a replacement file the owner, primary group and DACL of the file it replaces.
#[cfg(windows)]
mod access {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;

    use crate::dir::Dir;

    const SE_FILE_OBJECT: u32 = 1;
    const OWNER_SECURITY_INFORMATION: u32 = 0x0000_0001;
    const GROUP_SECURITY_INFORMATION: u32 = 0x0000_0002;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
    const UNPROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x2000_0000;
    const SE_DACL_PROTECTED: u16 = 0x1000;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetSecurityInfo(
            handle: *mut c_void,
            object_type: u32,
            security_info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut c_void,
            sacl: *mut *mut c_void,
            descriptor: *mut *mut c_void,
        ) -> u32;
        fn SetKernelObjectSecurity(
            handle: *mut c_void,
            security_info: u32,
            descriptor: *mut c_void,
        ) -> i32;
        fn GetSecurityDescriptorControl(
            descriptor: *mut c_void,
            control: *mut u16,
            revision: *mut u32,
        ) -> i32;
        fn EqualSid(first: *mut c_void, second: *mut c_void) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    /// The owner, primary group and DACL of an open file, as `GetSecurityInfo` reported them;
    /// the three pointers point into `descriptor`, which is freed when this is dropped.
    struct Security {
        descriptor: *mut c_void,
        owner: *mut c_void,
        group: *mut c_void,
        dacl: *mut c_void,
        protected: bool,
    }

    impl Drop for Security {
        fn drop(&mut self) {
            // SAFETY: `descriptor` was allocated by `GetSecurityInfo` and is freed exactly once.
            unsafe { LocalFree(self.descriptor) };
        }
    }

    impl Security {
        fn of(file: &File) -> io::Result<Self> {
            let (mut owner, mut group, mut dacl) = (null_mut(), null_mut(), null_mut());
            let mut descriptor = null_mut();
            // SAFETY: `file` is an open handle with `READ_CONTROL`; every out-pointer is valid.
            let status = unsafe {
                GetSecurityInfo(
                    file.as_raw_handle(),
                    SE_FILE_OBJECT,
                    OWNER_SECURITY_INFORMATION
                        | GROUP_SECURITY_INFORMATION
                        | DACL_SECURITY_INFORMATION,
                    &mut owner,
                    &mut group,
                    &mut dacl,
                    null_mut(),
                    &mut descriptor,
                )
            };
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            let mut security = Self {
                descriptor,
                owner,
                group,
                dacl,
                protected: false,
            };
            let (mut control, mut revision) = (0u16, 0u32);
            // SAFETY: `descriptor` is the live security descriptor just returned.
            if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0
            {
                return Err(io::Error::last_os_error());
            }
            security.protected = control & SE_DACL_PROTECTED != 0;
            Ok(security)
        }
    }

    /// Whether the SIDs `a` and `b` are equal (two absent ones included).
    fn same_sid(a: *mut c_void, b: *mut c_void) -> bool {
        match (a.is_null(), b.is_null()) {
            (true, true) => true,
            // SAFETY: both are valid SIDs inside live security descriptors.
            (false, false) => unsafe { EqualSid(a, b) != 0 },
            _ => false,
        }
    }

    /// The revision, entry count and entries of the ACL `acl` (each entry as long as its header
    /// says); `None` for an absent DACL.
    ///
    /// # Safety
    ///
    /// `acl` is null or points to a valid ACL that outlives the returned bytes.
    unsafe fn acl_entries<'a>(acl: *mut c_void) -> Option<(u8, u16, &'a [u8])> {
        if acl.is_null() {
            return None;
        }
        let base = acl.cast::<u8>().cast_const();
        // `ACL`: `AclRevision` (u8) at 0, `AclSize` (u16) at 2, `AceCount` (u16) at 4, then the
        // entries, each starting with an `ACE_HEADER` whose `AceSize` (u16) is at 2.
        // SAFETY: the header and every entry header read lie within the ACL's `AclSize` bytes.
        unsafe {
            let revision = base.read();
            let size = usize::from(base.add(2).cast::<u16>().read_unaligned());
            let count = base.add(4).cast::<u16>().read_unaligned();
            let mut used = 8usize;
            for _ in 0..count {
                if used + 4 > size {
                    break;
                }
                let entry = usize::from(base.add(used + 2).cast::<u16>().read_unaligned());
                if entry < 4 || used + entry > size {
                    break;
                }
                used += entry;
            }
            Some((
                revision,
                count,
                std::slice::from_raw_parts(base.add(8), used - 8),
            ))
        }
    }

    /// Give `replacement` the owner, primary group and DACL of `original` (protected from
    /// inheritance exactly when the original's is), check all of them, or fail.
    ///
    /// They are set as the original has them with the low-level `SetKernelObjectSecurity`,
    /// which computes no inheritance: the original's inherited entries stay as they are instead
    /// of being replaced by those of the private staging directory. The owner and group are set
    /// only where they differ, which needs the right to give the file that owner (for example a
    /// file owned by another user needs a privilege); without it nothing is replaced.
    pub(super) fn copy(original: &File, replacement: &File) -> io::Result<()> {
        let refuse = |err: io::Error| {
            io::Error::new(
                err.kind(),
                format!(
                    "cannot give its replacement the same owner, group and access control list ({err})"
                ),
            )
        };
        let want = Security::of(original).map_err(refuse)?;
        let have = Security::of(replacement).map_err(refuse)?;
        let mut info = DACL_SECURITY_INFORMATION
            | if want.protected {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
        if !same_sid(want.owner, have.owner) {
            info |= OWNER_SECURITY_INFORMATION;
        }
        if !same_sid(want.group, have.group) {
            info |= GROUP_SECURITY_INFORMATION;
        }
        drop(have);
        // SAFETY: `replacement` is open with `WRITE_DAC` and `WRITE_OWNER`, and `want.descriptor`
        // is a live security descriptor holding the owner, group and DACL to set.
        if unsafe { SetKernelObjectSecurity(replacement.as_raw_handle(), info, want.descriptor) }
            == 0
        {
            return Err(refuse(io::Error::last_os_error()));
        }
        let got = Security::of(replacement).map_err(refuse)?;
        // SAFETY: both DACLs (or nulls) belong to live security descriptors.
        let same_dacl = unsafe { acl_entries(want.dacl) == acl_entries(got.dacl) };
        if same_sid(want.owner, got.owner)
            && same_sid(want.group, got.group)
            && same_dacl
            && want.protected == got.protected
        {
            Ok(())
        } else {
            Err(refuse(io::Error::other("they did not take effect")))
        }
    }

    /// Nothing more to do: the staging directory was created with an owner-only, protected DACL
    /// (see [`Dir::create_dir`]).
    pub(super) fn make_private(_stage: &Dir) -> io::Result<()> {
        Ok(())
    }
}

/// No access control to carry over on other platforms.
#[cfg(not(any(unix, windows)))]
mod access {
    use std::fs::File;
    use std::io;

    use crate::dir::Dir;

    pub(super) fn copy(_original: &File, _replacement: &File) -> io::Result<()> {
        Ok(())
    }

    pub(super) fn make_private(_stage: &Dir) -> io::Result<()> {
        Ok(())
    }
}

fn toml_quote(value: &str) -> String {
    toml::Value::String(value.to_string()).to_string()
}

/// Determine how `repo_root` locates its stack tree:
/// 1. `HACHI_LOCAL_PATH` environment override (for testing local uncommitted stack changes).
/// 2. The selected config directory’s `hachi.toml` pin.
/// 3. Its vendored `stack/` subtree fallback.
///
/// The repository root is opened once, and its config directory once below it, without
/// following a symlink. The manifest and the legacy `stack/` are then found through that
/// configuration directory's handle, which the lookup returns for every later product and
/// configuration read: nothing is reopened by path, so a query reads exactly the roots checked
/// here.
pub(crate) fn load_pin_source(repo_root: &Path) -> Result<PinLookup> {
    let repo = Dir::open(repo_root)?;
    let config = repo.open_dir(config_dir_name(repo_root))?;
    let manifest = match &config {
        Some(cfg) => read_manifest_at(cfg, MANIFEST_FILE_NAME)?,
        None => None,
    };

    if let Some(local) = local_path_override() {
        let local_path = absolutize_path(&local)?;
        let canonical = fs::canonicalize(&local_path).map_err(|_| {
            HachiError::NotFound(format!(
                "{ENV_LOCAL_PATH} points to '{}' which does not exist",
                local_path.display()
            ))
        })?;
        let stack = Dir::open(&canonical)?;
        if stack.open_dir("_cross_target")?.is_none() {
            return Err(HachiError::InvalidManifest(format!(
                "{ENV_LOCAL_PATH}='{}' is not a valid hachi stack root (missing _cross_target/)",
                canonical.display()
            )));
        }
        return Ok(PinLookup {
            config,
            source: PinSource::LocalOverride {
                path: canonical,
                stack,
                manifest,
            },
        });
    }

    if let Some(pin) = manifest {
        return Ok(PinLookup {
            config,
            source: PinSource::Manifest { pin },
        });
    }

    if let Some(cfg) = &config
        && let Some(stack) = cfg.open_dir("stack")?
        && stack.open_dir("_cross_target")?.is_some()
    {
        let stack_root = cfg.path().join("stack");
        return Ok(PinLookup {
            config,
            source: PinSource::LegacySubtree { stack_root, stack },
        });
    }

    Err(HachiError::NotFound(format!(
        "neither {} nor {}/stack/ found under {}; run `hachi init` to configure this repository",
        manifest_path(repo_root).display(),
        resolve_config_dir(repo_root).display(),
        repo_root.display()
    )))
}

/// The stack checkout `HACHI_LOCAL_PATH` names, when it is set and not blank.
///
/// It is read as the operating system gives it, so a path that is not UTF-8 (a Unix file name
/// can be any bytes) is used as given rather than ignored, which would silently resolve another
/// stack. Whitespace around a UTF-8 value is trimmed.
pub(crate) fn local_path_override() -> Option<PathBuf> {
    let raw = env::var_os(ENV_LOCAL_PATH)?;
    let value = match raw.to_str() {
        Some(text) => OsString::from(text.trim()),
        None => raw,
    };
    (!value.is_empty()).then(|| PathBuf::from(value))
}

/// The `Stack version X.Y.Z` of the `STACK.md` in the opened stack root `stack`, if it has a
/// readable one.
pub(crate) fn stack_version_in_dir(stack: &Dir) -> Option<String> {
    let (file, len) = stack.open_file("STACK.md").ok()??;
    let text = read_text_capped(
        file,
        len,
        &stack.path().join("STACK.md"),
        MAX_MANIFEST_BYTES,
    )
    .ok()?;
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
    use std::io::Write;

    use super::*;

    #[test]
    fn artifact_names_match_unicode_case_aliases_but_require_numeric_suffixes() {
        assert!(is_init_artifact(".hachi-ſtage-123-2-456"));
        assert!(is_init_artifact(".hachi-ﬆage-123-2-456"));
        assert!(is_init_artifact(".hachı-tmp-123-2-456"));
        assert!(is_init_artifact(".hachi-rollbacK-123-2-456"));
        assert!(!is_init_artifact(".hachi-ſtage-123-notes-456"));
    }

    fn scratch(label: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "hachi-pin-{label}-{}-{}",
            std::process::id(),
            TMP_NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// [`atomic_write_in`] for the file at `path`.
    #[cfg(unix)]
    fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
        let dir = Dir::open(path.parent().expect("parent")).expect("open the directory");
        atomic_write_in(
            &dir,
            path.file_name().unwrap().to_str().unwrap(),
            &mut &*bytes,
            Publication::Normal,
        )
        .map(|_| ())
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
            // An SCP-style user name is masked like an `ssh://` one; a host alone is shown.
            (
                "git@github.com:org/repo.git",
                "<redacted>@github.com:org/repo.git",
            ),
            ("deploy@[::1]:org/repo.git", "<redacted>@[::1]:org/repo.git"),
            ("github.com:org/repo.git", "github.com:org/repo.git"),
            ("[::1]:org/repo.git", "[::1]:org/repo.git"),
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
    fn a_pin_must_be_a_table_even_when_the_array_has_all_its_fields() {
        let dir = scratch("array-pin");
        let manifest = dir.join(MANIFEST_FILE_NAME);
        for digest in [String::new(), format!(", \"{}\"", "ab".repeat(32))] {
            let text =
                format!("hachi = [\"https://example.invalid/stack.git\", \"v0.10.0\"{digest}]\n");
            assert!(toml::from_str::<HachiManifest>(&text).is_err());
            fs::write(&manifest, &text).expect("write manifest");
            let err = read_manifest(&manifest).expect_err("array instead of a table");
            let message = err.to_string();
            assert!(message.contains("`hachi` is a TOML array"), "{message}");
            assert!(message.contains("at line 1, column "), "{message}");
            assert!(!message.contains("example.invalid"), "{message}");
        }
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_wrong_pin_field_type_points_to_its_value() {
        let dir = scratch("pin-type");
        let manifest = dir.join(MANIFEST_FILE_NAME);
        let text = "[hachi]\nrepo = \"https://example.invalid/stack.git\"\nversion = 7\n";
        fs::write(&manifest, text).expect("write manifest");
        let err = read_manifest(&manifest).expect_err("integer version");
        assert!(err.to_string().contains("at line 3, column 11"), "{err}");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn pin_fields_reject_toml_dates_and_times() {
        let dir = scratch("pin-datetime");
        let manifest = dir.join(MANIFEST_FILE_NAME);
        let quoted = "[hachi]\nrepo = '12:34:56'\nversion = '2026-12-12'\ncreated = 2026-12-12\n";
        fs::write(&manifest, quoted).expect("write manifest");
        let pin = read_manifest(&manifest).expect("quoted strings and an unrelated date");
        assert_eq!(pin.repo, "12:34:56");
        assert_eq!(pin.version, "2026-12-12");

        for (key, text) in [
            ("version", quoted.replace("'2026-12-12'", "2026-12-12")),
            ("repo", quoted.replace("'12:34:56'", "12:34:56")),
            ("sha256", format!("{quoted}sha256 = 2026-12-12T12:34:56Z\n")),
        ] {
            fs::write(&manifest, text).expect("write manifest");
            let err = read_manifest(&manifest).expect_err("unquoted date or time");
            let message = err.to_string();
            assert!(
                message.contains(&format!("`{key}` is a TOML datetime")),
                "{message}"
            );
            assert!(!message.contains("12:34:56"), "{message}");
        }
        fs::remove_dir_all(&dir).expect("cleanup");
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
    fn a_rewrite_keeps_every_manifest_key_and_table_the_pin_does_not_own() {
        let dir = scratch("preserve-extra-data");
        let manifest = dir.join("hachi.toml");
        fs::write(
            &manifest,
            r##"title = "platform settings"

[hachi]
repo = "https://example.invalid/stack.git"
version = "v0.9.0"
owner = "platform-team"

[automation]
enabled = true
schedule = ["nightly", "release"]

[automation.notify]
channel = "#releases"
"##,
        )
        .expect("write manifest");
        let held = Dir::open(&dir).expect("open");
        let loaded = read_manifest_document_at(&held, "hachi.toml")
            .expect("read document")
            .expect("a manifest");
        assert_eq!(loaded.pin.version, "v0.9.0");
        let pin = HachiPin {
            repo: loaded.pin.repo.clone(),
            version: "v0.10.0".to_string(),
            sha256: Some("ab".repeat(32)),
        };
        write_manifest_preserving_in(&held, "hachi.toml", &pin, &loaded.document).expect("rewrite");

        let text = fs::read_to_string(&manifest).expect("read");
        for kept in [
            "title = \"platform settings\"",
            "owner = \"platform-team\"",
            "[automation]",
            "enabled = true",
            "\"nightly\"",
            "\"release\"",
            "[automation.notify]",
            "channel = \"#releases\"",
            "version = \"v0.10.0\"",
        ] {
            assert!(text.contains(kept), "missing {kept:?} in:\n{text}");
        }
        let again = read_manifest_document_at(&held, "hachi.toml")
            .expect("read rewritten manifest")
            .expect("a manifest");
        assert_eq!(again.pin, pin);
        assert_eq!(
            again
                .document
                .get("automation")
                .and_then(|value| value.get("enabled"))
                .and_then(toml::Value::as_bool),
            Some(true)
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_rewrite_that_would_outgrow_the_read_limit_writes_nothing() {
        let dir = scratch("oversized-rewrite");
        let manifest = dir.join("hachi.toml");
        let limit = usize::try_from(MAX_MANIFEST_BYTES).expect("limit fits");
        // A manifest just under the limit it is read under, with no header and no digest: the
        // rewrite adds both, so the rendered text is over the limit and would be unreadable
        // by every later command.
        let prefix = "[hachi]\nrepo = \"https://example.invalid/stack.git\"\nversion = \"v0.9.0\"\n\n[extra]\nnote = \"";
        let suffix = "\"\n";
        let note_len = limit - prefix.len() - suffix.len() - 8;
        let original = format!("{prefix}{}{suffix}", "a".repeat(note_len));
        assert_eq!(original.len(), limit - 8);
        fs::write(&manifest, &original).expect("write manifest");
        let held = Dir::open(&dir).expect("open");
        let loaded = read_manifest_document_at(&held, "hachi.toml")
            .expect("read document")
            .expect("a manifest");
        let pin = HachiPin {
            repo: loaded.pin.repo.clone(),
            version: "v0.10.0".to_string(),
            sha256: Some("ab".repeat(32)),
        };
        let err = write_manifest_preserving_in(&held, "hachi.toml", &pin, &loaded.document)
            .expect_err("the rendered manifest is over the read limit");
        assert!(err.to_string().contains("2097152"), "{err}");
        assert!(err.to_string().contains("nothing was written"), "{err}");
        // The existing manifest is byte for byte as it was, and still readable.
        assert_eq!(fs::read_to_string(&manifest).expect("read"), original);
        let again = read_manifest_document_at(&held, "hachi.toml")
            .expect("read back")
            .expect("a manifest");
        assert_eq!(again.pin.version, "v0.9.0");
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
        let refuse = |_: &File, _: &File| -> io::Result<()> {
            Err(io::Error::other(
                "cannot give its replacement the same owner",
            ))
        };
        let held = Dir::open(&dir).expect("open");
        let err = atomic_write_with(
            &held,
            "hachi.toml",
            &mut &b"replacement"[..],
            &refuse,
            Publication::Normal,
        )
        .expect_err("refused");
        assert!(err.to_string().contains("same owner"), "{err}");
        assert!(err.to_string().contains("left unchanged"), "{err}");
        assert_eq!(fs::read_to_string(&path).expect("read"), "original");
        assert_eq!(
            entries(&dir),
            ["hachi.toml"],
            "no staging directory or temporary file is left"
        );
        // A new file needs no access control from anywhere.
        atomic_write_with(
            &held,
            "new.toml",
            &mut &b"new"[..],
            &refuse,
            Publication::Normal,
        )
        .expect("create");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_copy_streams_through_a_fixed_buffer_into_new_and_replaced_files() {
        /// 32 MiB of one byte, handed out in whatever pieces the reader asks for, noting the
        /// largest piece asked for.
        struct Source {
            left: usize,
            largest_request: usize,
        }
        impl Read for Source {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.largest_request = self.largest_request.max(buf.len());
                let n = buf.len().min(self.left);
                buf[..n].fill(b'x');
                self.left -= n;
                Ok(n)
            }
        }
        const LEN: usize = 32 * 1024 * 1024;
        let dir = scratch("stream");
        let held = Dir::open(&dir).expect("open");
        fs::write(dir.join("replaced.bin"), "before").expect("write original");
        for name in ["created.bin", "replaced.bin"] {
            let mut source = Source {
                left: LEN,
                largest_request: 0,
            };
            atomic_write_in(&held, name, &mut source, Publication::Normal).expect("copy");
            assert_eq!(
                fs::metadata(dir.join(name)).expect("stat").len(),
                LEN as u64
            );
            assert!(
                source.largest_request <= 64 * 1024,
                "{name}: the copy asked for {} bytes at once",
                source.largest_request
            );
        }
        // A source that fails part-way creates and replaces nothing.
        let failing = |name: &str| {
            let mut source = io::Read::chain(&b"partial"[..], FailingReader);
            atomic_write_in(&held, name, &mut source, Publication::Normal)
                .expect_err("a failed read")
        };
        failing("never.bin");
        failing("replaced.bin");
        assert!(!dir.join("never.bin").exists());
        assert_eq!(
            fs::metadata(dir.join("replaced.bin")).expect("stat").len(),
            LEN as u64
        );
        assert_eq!(entries(&dir), ["created.bin", "replaced.bin"]);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// A reader whose every read fails.
    struct FailingReader;

    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("the source failed"))
        }
    }

    #[test]
    fn publishing_a_new_file_refuses_an_existing_destination() {
        let dir = scratch("publish-new");
        let held = Dir::open(&dir).expect("open");
        let tmp = ".hachi-publish-tmp";
        held.create_file(tmp, false)
            .expect("stage")
            .write_all(b"new")
            .expect("write staged bytes");
        fs::write(dir.join("taken.toml"), "existing").expect("write");
        let err = held
            .rename_new(tmp, &held, "taken.toml")
            .expect_err("no clobber");
        assert!(
            matches!(&err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::AlreadyExists),
            "{err}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("taken.toml")).expect("read"),
            "existing"
        );
        // A new file whose name another writer took first is refused, never replaced, and its
        // temporary file is removed.
        let err = create_new_in(&held, "taken.toml", &mut &b"mine"[..]).expect_err("taken");
        assert!(
            matches!(&err, HachiError::AlreadyExists(message) if message.contains("another writer published it first")),
            "{err}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("taken.toml")).expect("read"),
            "existing"
        );
        assert_eq!(entries(&dir), [tmp, "taken.toml"]);
        create_new_in(&held, "free.toml", &mut &b"mine"[..]).expect("a free name");
        assert_eq!(
            fs::read_to_string(dir.join("free.toml")).expect("read"),
            "mine"
        );
        let _ = held.remove_file(tmp);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn the_returned_identity_is_the_staging_identity_from_before_publication() {
        let dir = scratch("staging-identity");
        let held = Dir::open(&dir).expect("open");
        // A create-only write: the identity observed on the staging file, inside the rename
        // step and so before publication, is exactly the identity the write returns.
        let seen_before_rename = std::cell::Cell::new(None);
        let observing = |dir: &Dir, from: &str, to: &str| {
            let (staged, _) = dir
                .open_file(from)
                .expect("open staged file")
                .expect("staged file is there");
            seen_before_rename.set(Some(
                crate::dir::file_identity(&staged).expect("staging identity"),
            ));
            drop(staged);
            dir.rename_new(from, dir, to)
        };
        let created = create_new_with(
            &held,
            "created.toml",
            &mut &b"mine"[..],
            Publication::Normal,
            &observing,
        )
        .expect("a free name");
        assert_eq!(Some(created), seen_before_rename.get());
        assert_eq!(
            held.file_identity("created.toml")
                .expect("identity")
                .expect("a regular file"),
            created
        );
        // A file another writer puts at the destination after publication (the very same
        // bytes under a new identity) is not the file the returned identity names: a caller
        // that recorded the staging identity rejects it instead of adopting it, as a lookup
        // of the destination after publication would have done.
        fs::write(dir.join("replacement.toml"), b"mine").expect("write replacement");
        fs::rename(dir.join("replacement.toml"), dir.join("created.toml"))
            .expect("replace the published file");
        let adopted = held
            .file_identity("created.toml")
            .expect("identity")
            .expect("a regular file");
        assert_ne!(adopted, created, "the replacement was adopted as ours");
        // A replacing write keeps the same promise through its private staging directory.
        fs::write(dir.join("replaced.toml"), b"old").expect("write original");
        let replaced = publish_in(
            &held,
            "replaced.toml",
            &mut &b"new"[..],
            true,
            Publication::Durable,
        )
        .expect("replace");
        assert_eq!(
            held.file_identity("replaced.toml")
                .expect("identity")
                .expect("a regular file"),
            replaced
        );
        fs::write(dir.join("replacement.toml"), b"new").expect("write replacement");
        fs::rename(dir.join("replacement.toml"), dir.join("replaced.toml"))
            .expect("replace the published file");
        assert_ne!(
            held.file_identity("replaced.toml")
                .expect("identity")
                .expect("a regular file"),
            replaced,
            "the replacement was adopted as ours"
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_create_only_write_never_replaces_a_file_that_appears_meanwhile() {
        let dir = scratch("create-only");
        let held = Dir::open(&dir).expect("open");
        let editor_saves = |dir: &Dir, to: &str| {
            fs::write(dir.path().join(to), "the editor's").expect("an editor saves first");
        };
        // The file appears between the caller's look and the final rename.
        let racing = |dir: &Dir, from: &str, to: &str| {
            editor_saves(dir, to);
            dir.rename_new(from, dir, to)
        };
        // A file system with no no-replace rename (exFAT on macOS).
        let unsupported = |dir: &Dir, _: &str, to: &str| -> Result<()> {
            Err(HachiError::io(
                dir.path().join(to),
                io::Error::new(io::ErrorKind::Unsupported, "no such rename"),
            ))
        };
        let racing_unsupported = |dir: &Dir, from: &str, to: &str| {
            editor_saves(dir, to);
            unsupported(dir, from, to)
        };
        type Rename<'a> = &'a dyn Fn(&Dir, &str, &str) -> Result<()>;
        let renames: [(&str, Rename); 2] = [
            ("racing", &racing),
            ("racing without a way", &racing_unsupported),
        ];
        for (label, rename) in renames {
            let name = format!("{}.toml", label.replace(' ', "-"));
            let err = create_new_with(&held, &name, &mut &b"mine"[..], Publication::Normal, rename)
                .expect_err("a file appeared");
            assert!(
                matches!(err, HachiError::AlreadyExists(_)),
                "{label}: {err}"
            );
            assert_eq!(
                fs::read_to_string(dir.join(&name)).expect("read"),
                "the editor's",
                "{label}: the file that appeared was replaced"
            );
        }

        // A journaled staging identity cannot be transferred by exclusive copying.
        let err = create_new_with(
            &held,
            "journaled.toml",
            &mut &b"mine"[..],
            Publication::Journaled(&mut |_, _| Ok(())),
            &unsupported,
        )
        .expect_err("an atomic rename is required");
        assert!(
            matches!(err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::Unsupported)
        );
        assert!(!dir.join("journaled.toml").exists());

        // Without a way to rename without replacing, a free name is created exclusively in place.
        create_new_with(
            &held,
            "free.toml",
            &mut &b"mine"[..],
            Publication::Normal,
            &unsupported,
        )
        .expect("free");
        assert_eq!(
            fs::read_to_string(dir.join("free.toml")).expect("read"),
            "mine"
        );
        #[cfg(unix)]
        {
            // A symlink there is refused, never followed.
            std::os::unix::fs::symlink(dir.join("outside.toml"), dir.join("link.toml"))
                .expect("symlink");
            let err = create_new_with(
                &held,
                "link.toml",
                &mut &b"mine"[..],
                Publication::Normal,
                &unsupported,
            )
            .expect_err("a symlink");
            assert!(matches!(err, HachiError::AlreadyExists(_)), "{err}");
            assert!(
                !dir.join("outside.toml").exists(),
                "the symlink was followed"
            );
            fs::remove_file(dir.join("link.toml")).expect("remove symlink");
        }
        // A failed read creates nothing, and no temporary file is left behind either way.
        let mut failing = io::Read::chain(&b"partial"[..], FailingReader);
        create_new_with(
            &held,
            "never.toml",
            &mut failing,
            Publication::Normal,
            &unsupported,
        )
        .expect_err("failed read");
        assert_eq!(
            entries(&dir),
            ["free.toml", "racing-without-a-way.toml", "racing.toml"]
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_failed_exclusive_copy_leaves_the_destination_in_place() {
        let dir = scratch("exclusive-copy");
        let held = Dir::open(&dir).expect("open");
        let mut failing = io::Read::chain(&b"partial"[..], FailingReader);
        let err = copy_exclusively(&held, "partial", &mut failing).expect_err("failed copy");
        assert!(err.to_string().contains("the source failed"), "{err}");
        assert_eq!(
            fs::read(dir.join("partial")).expect("partial file"),
            b"partial"
        );

        // Even a matching file identity cannot establish ownership of an in-place edit.
        struct EditThenFail<'a>(&'a Path);
        impl Read for EditThenFail<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                fs::write(self.0, b"editor's save").expect("edit the open file");
                FailingReader.read(buf)
            }
        }
        let dest = held.path().join("edited");
        let err = copy_exclusively(&held, "edited", &mut EditThenFail(&dest))
            .expect_err("failed copy after edit");
        assert!(
            matches!(&err, HachiError::Io { path, .. } if path == &dest),
            "{err}"
        );
        assert_eq!(fs::read(&dest).expect("edited file"), b"editor's save");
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
        // A read-only original (0444) is replaced too: it is never written to.
        for mode in [0o600, 0o640, 0o755, 0o444] {
            let path = dir.join(format!("file-{mode:o}"));
            fs::write(&path, "before").expect("write");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod");
            atomic_write(&path, b"after").expect("replace");
            assert_eq!(fs::read_to_string(&path).expect("read"), "after");
            let kept = fs::metadata(&path).expect("stat").permissions().mode() & 0o7777;
            assert_eq!(kept, mode, "mode {mode:o} became {kept:o}");
        }
        // A new file gets the ordinary creation mode, not an owner-only one.
        let plain = dir.join("plain");
        fs::write(&plain, "x").expect("write plain");
        let created = dir.join("created");
        atomic_write(&created, b"x").expect("create");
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
        atomic_write(&path, b"after").expect("replace");
        assert_eq!(fs::read_to_string(&path).expect("read"), "after");
        assert_eq!(fs::metadata(&path).expect("stat").gid(), other);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// The ACL entries `ls -led` shows for `path` (every line after the first), exactly as this
    /// host renders their principals.
    #[cfg(target_os = "macos")]
    fn acl_entries(path: &Path) -> Vec<String> {
        let out = std::process::Command::new("/bin/ls")
            .arg("-led")
            .arg(path)
            .output()
            .expect("ls -led");
        assert!(out.status.success(), "ls -led {}", path.display());
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .map(|line| line.trim().to_string())
            .collect()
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
        // A file with an explicit ACL entry, one that denies writing even to its owner, keeps
        // exactly the entries it had. They are compared as this host renders them, whatever
        // name (or UUID) it shows for the principal.
        let with_acl = dir.join("with-acl.toml");
        fs::write(&with_acl, "before").expect("write");
        chmod_acl(&["+a", "group:everyone deny write"], &with_acl);
        let before = acl_entries(&with_acl);
        assert_eq!(before.len(), 1, "{before:?}");
        assert!(before[0].contains("deny write"), "{before:?}");
        atomic_write(&with_acl, b"after").expect("replace");
        assert_eq!(fs::read_to_string(&with_acl).expect("read"), "after");
        assert_eq!(acl_entries(&with_acl), before);

        // A directory whose ACL is inherited by new files: a file without an ACL stays without.
        let inheriting = dir.join("inheriting");
        fs::create_dir_all(&inheriting).expect("mkdir");
        let plain = inheriting.join("plain.toml");
        fs::write(&plain, "before").expect("write");
        chmod_acl(
            &[
                "+a",
                "group:everyone allow read,list,search,file_inherit,directory_inherit",
            ],
            &inheriting,
        );
        let fresh = inheriting.join("fresh.toml");
        fs::write(&fresh, "x").expect("write");
        assert!(
            !acl_entries(&fresh).is_empty(),
            "new files inherit the entry"
        );
        assert!(acl_entries(&plain).is_empty());
        // While the bytes are written, they sit in a private staging directory that inherited
        // nothing from `inheriting`: nobody else can reach them before the access control is
        // copied.
        let held = Dir::open(&inheriting).expect("open");
        let checked = std::cell::Cell::new(false);
        let inspect = |original: &File, replacement: &File| -> io::Result<()> {
            let stages: Vec<PathBuf> = fs::read_dir(&inheriting)
                .expect("list")
                .map(|entry| entry.expect("entry").path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(".hachi-stage-"))
                })
                .collect();
            assert_eq!(stages.len(), 1, "{stages:?}");
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::symlink_metadata(&stages[0])
                .expect("stat")
                .permissions()
                .mode();
            assert_eq!(mode & 0o7777, 0o700, "the staging directory is not private");
            assert!(
                acl_entries(&stages[0]).is_empty(),
                "the staging directory inherited an ACL"
            );
            assert!(acl_entries(&stages[0].join(STAGED_NAME)).is_empty());
            checked.set(true);
            access::copy(original, replacement)
        };
        atomic_write_with(
            &held,
            "plain.toml",
            &mut &b"after"[..],
            &inspect,
            Publication::Normal,
        )
        .expect("replace");
        assert!(checked.get(), "the replacement was never staged");
        assert_eq!(fs::read_to_string(&plain).expect("read"), "after");
        assert!(
            acl_entries(&plain).is_empty(),
            "the replacement widened access: {:?}",
            acl_entries(&plain)
        );
        assert_eq!(
            entries(&inheriting),
            ["fresh.toml", "plain.toml"],
            "the staging directory is removed"
        );
        chmod_acl(&["-N"], &inheriting);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn replacement_bytes_are_staged_in_an_owner_only_directory() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch("stage");
        let path = dir.join("hachi.toml");
        fs::write(&path, "before").expect("write");
        // Others may read the destination directory; the staged bytes must still be out of reach.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let held = Dir::open(&dir).expect("open");
        let inspect = |original: &File, replacement: &File| -> io::Result<()> {
            let stage = fs::read_dir(&dir)
                .expect("list")
                .map(|entry| entry.expect("entry").path())
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(".hachi-stage-"))
                })
                .expect("a staging directory");
            let stage_mode = fs::metadata(&stage).expect("stat").permissions().mode() & 0o7777;
            assert_eq!(stage_mode, 0o700);
            let staged = replacement.metadata().expect("stat").permissions().mode() & 0o777;
            assert_eq!(
                staged & 0o077,
                0,
                "the staged file is readable by others: {staged:o}"
            );
            access::copy(original, replacement)
        };
        atomic_write_with(
            &held,
            "hachi.toml",
            &mut &b"after"[..],
            &inspect,
            Publication::Normal,
        )
        .expect("replace");
        assert_eq!(fs::read_to_string(&path).expect("read"), "after");
        assert_eq!(
            fs::metadata(&path).expect("stat").permissions().mode() & 0o7777,
            0o600
        );
        assert_eq!(entries(&dir), ["hachi.toml"]);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn ambiguous_authorities_queries_and_fragments_are_refused_on_every_transport() {
        const MARKER: &str = "marker";
        for bad in [
            format!("ssh://review:22?{MARKER}@example.invalid/repo.git"),
            format!("ssh://review:22#{MARKER}@example.invalid/repo.git"),
            format!("git://example.invalid?{MARKER}/repo.git"),
            format!("ssh://a@{MARKER}@example.invalid/repo.git"),
            format!("ssh://git@example.invalid/repo.git?{MARKER}"),
            format!("git://example.invalid/repo.git#{MARKER}"),
            format!("https://user:pa?{MARKER}@example.invalid/x.git"),
            format!("git@example.invalid:org/repo.git?{MARKER}"),
        ] {
            let err = validate_repo_url(&bad).expect_err(&bad);
            assert!(!err.to_string().contains(MARKER), "leaked: {err}");
        }
        for good in [
            "ssh://git@example.invalid/team/hachi.git",
            "ssh://example.invalid:2222/team/hachi.git",
            "git://example.invalid/hachi.git",
            "https://example.invalid/@team/hachi.git",
            "git@example.invalid:org/repo.git",
            "file:///srv/releases/hachi#1.git",
        ] {
            assert!(validate_repo_url(good).is_ok(), "must stay valid: {good}");
        }
    }

    #[test]
    fn confined_repository_paths_reject_colon_components() {
        let root = scratch("colon-components");
        for bad in ["C:evil", "hachi.toml:stream", "C:", "a:b"] {
            let err = confine_repo_subpath(&root, &[bad]).expect_err(bad);
            assert!(matches!(err, HachiError::PathEscape(_)), "{bad}: {err}");
            assert!(err.to_string().contains("':'"), "{bad}: {err}");
        }
        fs::remove_dir_all(&root).expect("cleanup");
    }
}
