use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
pub(crate) use shared_platform_infrastructure::publication::{
    Publication, publish_in, replace_file, temp_name,
};
use shared_platform_infrastructure::publication::{STAGED_NAME, create_new_in};

use crate::cache::CacheLease;
use crate::dir::{self, Dir, EntryKind};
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
/// [`publish_in`]), refusing a symlink or directory in its place.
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
        let dir = env::temp_dir().join(temp_name(label));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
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
