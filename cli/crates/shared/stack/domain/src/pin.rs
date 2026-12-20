//! Repository, revision and digest rules for stack pins.

use std::net::Ipv6Addr;

use shared_kernel_domain::error::{HachiError, Result};

/// A validated pin with normalized fields. A missing digest differs from a blank one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinSpec {
    repo: String,
    version: String,
    sha256: Option<String>,
}

impl PinSpec {
    pub fn validate(repo: &str, version: &str, sha256: Option<&str>) -> Result<Self> {
        Ok(Self {
            repo: validate_repo_url(repo)?,
            version: validate_version_ref(version)?,
            sha256: sha256.map(normalize_sha256).transpose()?,
        })
    }

    pub fn into_parts(self) -> (String, String, Option<String>) {
        (self.repo, self.version, self.sha256)
    }
}

/// Default git repository URL for the reusable `hachi` stack.
pub const DEFAULT_STACK_REPO: &str = "https://github.com/mikhilraj/hachi.git";

/// Consumer configuration directory at the root of an application repository.
pub const CONFIG_DIR_NAME: &str = ".hachi";
pub const LEGACY_CONFIG_DIR_NAME: &str = ".code-generation-config";

pub fn is_config_dir_name(name: &str) -> bool {
    matches!(name, CONFIG_DIR_NAME | LEGACY_CONFIG_DIR_NAME)
}

pub fn strip_config_prefix(path: &str) -> Option<&str> {
    let (name, tail) = path.split_once('/')?;
    is_config_dir_name(name).then_some(tail)
}

/// Per-repo stack pin manifest filename inside the configuration directory.
pub const MANIFEST_FILE_NAME: &str = "hachi.toml";

/// Environment variable that points directly to a local uncommitted `hachi` checkout.
pub const ENV_LOCAL_PATH: &str = "HACHI_LOCAL_PATH";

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
pub fn split_scp_remote(url: &str) -> Option<(&str, &str)> {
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
    if !is_sha256_hex(stripped) {
        return Err(HachiError::InvalidManifest(format!(
            "sha256 must be 64 hex characters (optionally prefixed with 'sha256:'); the value given has {} character(s)",
            raw.trim().chars().count()
        )));
    }
    Ok(stripped.to_string())
}

/// The lowercase commit ID when `version` is a full git object ID (40 or 64 hex digits).
///
/// Such a pin names one immutable commit. It is fetched by object ID, never through a remote
/// branch or tag that merely shares its spelling, and the resolved commit must equal it.
pub fn pinned_commit_id(version: &str) -> Option<String> {
    (matches!(version.len(), 40 | 64) && version.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| version.to_ascii_lowercase())
}

/// Whether `text` is a SHA-256 digest in hex: exactly 64 hex digits.
pub fn is_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The `"Stack version X.Y.Z"` token near the top of `STACK.md` text.
pub fn stack_version_in_md(text: &str) -> Option<String> {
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
    fn only_a_full_object_id_is_a_commit_pin() {
        assert_eq!(
            pinned_commit_id("9E00638D04A867EA7A223D7266542EFF1E5E1D8B").as_deref(),
            Some("9e00638d04a867ea7a223d7266542eff1e5e1d8b")
        );
        assert_eq!(pinned_commit_id(&"a".repeat(64)), Some("a".repeat(64)));
        for not_an_id in [
            "v0.10.0".to_string(),
            "main".to_string(),
            "9e00638".to_string(),
            "a".repeat(39),
            "a".repeat(41),
            "a".repeat(63),
            "g".repeat(40),
        ] {
            assert_eq!(pinned_commit_id(&not_an_id), None, "{not_an_id}");
        }
    }
}
