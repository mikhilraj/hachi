//! Shared wiring, MSRV, source-pin, reference-edge, and owner-registry validators used
//! identically by `install.rs` (`preview`/`apply`) and `verify.rs` so preview and verify
//! never disagree.

use crate::glob::{CargoGlob, is_excluded_path_with_literals};
use crate::kernel::{
    CANONICAL_KERNEL_DIR, CANONICAL_KERNEL_PKG, KernelPortDecision, evaluate_kernel_port_for_block,
    normalize_joined_rel_path,
};
use crate::ports::{
    CatalogStore, CrateDepEdgeSpec, CrateDepKind, CrateDepObserved, CratePackageObserved,
    DigestPort, PhysicalPathKey, WorkspaceDepObserved, WorkspacePackageFields, WorkspaceStore,
    WorkspaceWiringSnapshot,
};
use blocks_domain::model::{
    BlockManifest, BlocksLock, CopyMapping, CopySource, InstallMode, LocalOwner, LockedBlock,
    ReferenceSpec, WorkspaceLocalView, check_path_component_hygiene, join_workspace_rel_path,
    managed_crate_paths_overlap_normalized, normalize_notice_path, normalize_repo_rel_path,
    normalize_workspace_root,
};
use blocks_domain::semver::{Version, msrv_compatible};
use shared_kernel_domain::error::Result;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::Ipv6Addr;

/// Computes the canonical sorted dependency edges for a catalog-managed owning crate
/// (`crates/shared/<slot>/<layer>/Cargo.toml`). Shared identically by `install.rs` and
/// `verify.rs` so canonical manifest bytes never diverge.
pub(crate) fn canonical_infra_dep_edges(
    domain_pkg_name: &str,
    mode: InstallMode,
    ref_spec: Option<&ReferenceSpec>,
    enabled_features: &BTreeSet<String>,
) -> Vec<CrateDepEdgeSpec> {
    let mut edges = vec![CrateDepEdgeSpec {
        workspace_key: domain_pkg_name.to_string(),
        features: Vec::new(),
        target_cfg: None,
    }];
    if mode == InstallMode::Reference
        && let Some(spec) = ref_spec
    {
        let mut normal_feats = Vec::new();
        let mut target_feats: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for feat in enabled_features {
            if let Some(cfg) = spec.target_gated_features.get(feat) {
                target_feats
                    .entry(cfg.clone())
                    .or_default()
                    .push(feat.clone());
            } else {
                normal_feats.push(feat.clone());
            }
        }
        edges.push(CrateDepEdgeSpec {
            workspace_key: spec.package_name.clone(),
            features: normal_feats,
            target_cfg: None,
        });
        for (cfg, feats) in target_feats {
            edges.push(CrateDepEdgeSpec {
                workspace_key: spec.package_name.clone(),
                features: feats,
                target_cfg: Some(cfg),
            });
        }
    }
    edges
}

fn ws_cargo_manifest_path(ws_root: &str) -> String {
    join_workspace_rel_path(ws_root, "Cargo.toml")
}

fn member_cargo_manifest_path(ws_root: &str, member: &str) -> String {
    if member == "." {
        ws_cargo_manifest_path(ws_root)
    } else {
        normalize_joined_rel_path(ws_root, &format!("{member}/Cargo.toml"))
            .unwrap_or_else(|| join_workspace_rel_path(ws_root, &format!("{member}/Cargo.toml")))
    }
}

/// Returns `true` for all valid Cargo Rust editions (`2015`, `2018`, `2021`, `2024`).
pub(crate) fn is_valid_cargo_edition(edition: &str) -> bool {
    matches!(edition, "2015" | "2018" | "2021" | "2024")
}

/// Returns `true` for Rust editions supported by generated catalog crates (`2018`, `2021`, `2024`).
pub(crate) fn is_supported_generated_edition(edition: &str) -> bool {
    matches!(edition, "2018" | "2021" | "2024")
}

/// Validates `[workspace.package].edition` when present: generated crates inherit
/// `edition.workspace = true`, which fails `cargo check` under Rust edition `"2015"` (or any
/// unknown/non-string edition). Allows `"2018"`, `"2021"`, `"2024"`, or omitted `edition`.
pub(crate) fn validate_workspace_package_edition(
    ws_root: &str,
    block_id: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<String> {
    let mut issues = Vec::new();
    if !wiring.workspace_package.has_edition {
        return issues;
    }
    let ws_cargo = ws_cargo_manifest_path(ws_root);
    if wiring.workspace_package.invalid_edition {
        issues.push(format!(
            "{ws_cargo} [workspace.package].edition must be a supported Rust edition string ('2018', '2021', or '2024') for block '{block_id}'"
        ));
    } else if let Some(ed) = wiring.workspace_package.edition.as_deref()
        && !is_supported_generated_edition(ed)
    {
        issues.push(format!(
            "{ws_cargo} [workspace.package].edition '{ed}' is unsupported for generated crates of block '{block_id}' (expected '2018', '2021', or '2024'; edition '2015' cannot compile generated crate imports)"
        ));
    }
    issues
}

/// Expected pinned external source coordinates for a `reference`-mode block dependency.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ExpectedReferencePin<'a> {
    GitRev { git: &'a str, rev: &'a str },
    Version { version: &'a str },
}

/// Returns the minimum Rust version (MSRV) required by Cargo for a given Rust edition.
pub(crate) fn edition_min_rust_version(edition: &str) -> Option<&'static str> {
    match edition {
        "2024" => Some("1.85.0"),
        "2021" => Some("1.56.0"),
        "2018" => Some("1.31.0"),
        _ => None,
    }
}

/// Resolves the effective Cargo package edition for a crate (honoring `edition.workspace = true`).
pub(crate) fn effective_crate_edition<'a>(
    pkg: &'a CratePackageObserved,
    ws_package: &'a WorkspacePackageFields,
) -> Option<&'a str> {
    if pkg.edition_workspace {
        ws_package.edition.as_deref()
    } else {
        pkg.edition.as_deref()
    }
}

/// Resolves the effective Cargo `rust-version` for a crate (honoring `rust-version.workspace = true`).
pub(crate) fn effective_crate_rust_version<'a>(
    pkg: &'a CratePackageObserved,
    ws_package: &'a WorkspacePackageFields,
) -> Option<&'a str> {
    if pkg.rust_version_workspace {
        ws_package.rust_version.as_deref()
    } else {
        pkg.rust_version.as_deref()
    }
}

/// Resolves the normalized Cargo package name (`_` -> `-`) for a crate dependency edge.
///
/// Matches Cargo semantics: when `edge.workspace == true`, Cargo ignores any stale member-level
/// `package = "..."` override and resolves the package name strictly from
/// `[workspace.dependencies.<key>]`.
pub(crate) fn resolve_edge_crate_name(
    edge: &CrateDepObserved,
    wiring: &WorkspaceWiringSnapshot,
) -> String {
    if edge.workspace {
        if let Some(ws_dep) = wiring.workspace_dep_keys.get(&edge.key)
            && let Some(alias) = ws_dep.package_alias.as_deref()
        {
            return alias.replace('_', "-");
        }
        return edge.key.replace('_', "-");
    }
    if let Some(alias) = edge.package_alias.as_deref() {
        return alias.replace('_', "-");
    }
    edge.key.replace('_', "-")
}

pub(crate) fn format_dep_edge(edge: &CrateDepObserved) -> String {
    match &edge.target_cfg {
        Some(cfg) => format!("target.'{cfg}'.{}:{}", edge.kind.as_str(), edge.key),
        None => format!("{}:{}", edge.kind.as_str(), edge.key),
    }
}

/// Validates `[workspace.package].rust-version` AND effective `[package].rust-version`
/// across the root package (`"."`) and ALL effective workspace members (honoring
/// `rust-version.workspace = true` inheritance vs explicit string overrides).
pub(crate) fn validate_effective_workspace_msrv(
    ws_root: &str,
    block_id: &str,
    required_msrv: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<String> {
    validate_effective_workspace_msrv_excluding(
        ws_root,
        block_id,
        required_msrv,
        wiring,
        &BTreeSet::new(),
    )
}

/// Like [`validate_effective_workspace_msrv`], optionally skipping `excluded_members` (used
/// during pre-projection compatibility checks to ignore replaceable crates of the block being
/// upgraded while still evaluating the final projected manifests on `proposed_wiring`).
pub(crate) fn validate_effective_workspace_msrv_excluding(
    ws_root: &str,
    block_id: &str,
    required_msrv: &str,
    wiring: &WorkspaceWiringSnapshot,
    excluded_members: &BTreeSet<String>,
) -> Vec<String> {
    let mut issues = Vec::new();
    let ws_cargo = ws_cargo_manifest_path(ws_root);
    if let Some(ws_msrv) = wiring.workspace_package.rust_version.as_deref() {
        match msrv_compatible(required_msrv, ws_msrv) {
            Ok(true) => {}
            Ok(false) => issues.push(format!(
                "{ws_cargo} [workspace.package].rust-version '{ws_msrv}' is lower than block '{block_id}' required MSRV '{required_msrv}'"
            )),
            Err(err) => issues.push(format!(
                "{ws_cargo} [workspace.package].rust-version '{ws_msrv}' could not be compared against MSRV '{required_msrv}': {err}"
            )),
        }
    }

    for (member, pkg) in &wiring.crate_packages {
        if excluded_members.contains(member) {
            continue;
        }
        if pkg.rust_version_workspace {
            // Inherits `[workspace.package].rust-version`, already checked above.
            continue;
        }
        let Some(explicit_msrv) = pkg.rust_version.as_deref() else {
            continue;
        };
        let manifest_label = format!("{} [package]", member_cargo_manifest_path(ws_root, member));
        match msrv_compatible(required_msrv, explicit_msrv) {
            Ok(true) => {}
            Ok(false) => issues.push(format!(
                "{manifest_label}.rust-version '{explicit_msrv}' is lower than block '{block_id}' required MSRV '{required_msrv}'"
            )),
            Err(err) => issues.push(format!(
                "{manifest_label}.rust-version '{explicit_msrv}' could not be compared against MSRV '{required_msrv}': {err}"
            )),
        }
    }
    issues
}

/// Validates that EVERY generated Rust crate of `block` in `(mode, use_kernel_port)`:
/// - includes a file mapping with normalized destination `"src/lib.rs"`, AND
/// - does NOT map any file to a reserved generated destination (`"Cargo.toml"`, case-insensitively).
///
/// Shared identically by `install` preflight and `verify`.
pub(crate) fn validate_generated_crate_file_mappings(
    ws_root: &str,
    block: &BlockManifest,
    slot: &str,
    mode: InstallMode,
    use_kernel_port: bool,
) -> Vec<(String, String, String)> {
    let mut issues = Vec::new();
    let check_crate = |crate_dir: &str,
                       crate_role: &str,
                       mappings: &[CopyMapping],
                       out: &mut Vec<(String, String, String)>| {
        let mut has_lib_rs = false;
        let mut seen_dests: BTreeSet<String> = BTreeSet::new();
        for mapping in mappings {
            let norm_dest = normalize_repo_rel_path(&mapping.dest);
            if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
                out.push((
                    format!("{crate_dir}/{norm_dest}"),
                    "reserved_generated_dest".into(),
                    format!(
                        "block '{}' {crate_role} mapping '{}' targets reserved generated destination '{}'",
                        block.id, mapping.source, mapping.dest
                    ),
                ));
                continue;
            }
            if !seen_dests.insert(norm_dest.clone()) {
                out.push((
                    format!("{crate_dir}/{norm_dest}"),
                    "duplicate_generated_dest".into(),
                    format!(
                        "block '{}' {crate_role} declares duplicate mapping destination '{norm_dest}'",
                        block.id
                    ),
                ));
            }
            if norm_dest == "src/lib.rs" {
                has_lib_rs = true;
            }
        }
        if !has_lib_rs {
            out.push((
                format!("{crate_dir}/src/lib.rs"),
                "missing_crate_entrypoint".into(),
                format!(
                    "block '{}' {crate_role} crate at '{crate_dir}' is missing required Rust library entry point 'src/lib.rs'",
                    block.id
                ),
            ));
        }
    };

    if !use_kernel_port && !block.port_copy_files.is_empty() {
        let domain_dir = block.rust_crate_rel_dir(ws_root, slot, "domain");
        check_crate(
            &domain_dir,
            "port_copy_files",
            &block.port_copy_files,
            &mut issues,
        );
    }

    let infra_dir = block.rust_crate_rel_dir(ws_root, slot, &block.layer);
    match mode {
        InstallMode::Reference => {
            if let Some(spec) = block.reference.as_ref() {
                let (role, mappings) = if use_kernel_port && !spec.kernel_facade_files.is_empty() {
                    (
                        "reference.kernel_facade_files",
                        spec.kernel_facade_files.as_slice(),
                    )
                } else {
                    ("reference.facade_files", spec.facade_files.as_slice())
                };
                if !mappings.is_empty() {
                    check_crate(&infra_dir, role, mappings, &mut issues);
                }
            }
        }
        InstallMode::Copy => {
            let (role, mappings) = if use_kernel_port && !block.kernel_copy_files.is_empty() {
                ("kernel_copy_files", block.kernel_copy_files.as_slice())
            } else {
                ("copy_files", block.copy_files.as_slice())
            };
            if !mappings.is_empty() {
                check_crate(&infra_dir, role, mappings, &mut issues);
            }
        }
        InstallMode::Create => {}
    }

    issues
}

/// Resolves the normalized NOTICE digest pinned in `manifest.distribution_files` for
/// `manifest.provenance.notice_path`. Returns `Ok(None)` when `notice_path` is empty,
/// `Ok(Some(sha256))` when pinned, or `Err` on malformed/unpinned `notice_path`.
/// Shared identically by `install` and `verify`.
pub(crate) fn resolve_expected_notice_sha256(
    manifest: &BlockManifest,
) -> std::result::Result<Option<String>, String> {
    let norm = normalize_notice_path(&manifest.provenance.notice_path).map_err(|reason| {
        format!(
            "block '{}' has invalid provenance.notice_path '{}': {reason}",
            manifest.id, manifest.provenance.notice_path
        )
    })?;
    if norm.is_empty() {
        return Ok(None);
    }
    manifest
        .distribution_files
        .iter()
        .find(|f| normalize_repo_rel_path(&f.path) == norm)
        .map(|f| Some(f.sha256.clone()))
        .ok_or_else(|| {
            format!(
                "block '{}' declares provenance.notice_path '{}' ('{norm}') which is not pinned in [[distribution_files]]",
                manifest.id, manifest.provenance.notice_path
            )
        })
}

/// Validates a Cargo-compatible Git dependency URL without external crates:
/// - Non-empty, with zero ASCII/Unicode whitespace or control characters anywhere.
/// - Explicit valid Git transport scheme (`https`, `http`, `ssh`, `git`, `file`) followed by `://`.
/// - Valid RFC 3986 authority (optional userinfo, non-empty host or IPv6 literal, optional valid
///   `u16` port) for network schemes, or empty/`localhost` host + non-empty absolute path for
///   `file://` URLs.
/// - Rejects plain filesystem paths (`/abs/path`), SCP-style `git@host:org/repo`, empty strings,
///   whitespace, backslashes, and forbidden URL delimiters so Cargo `url::Url::parse` never fails.
pub(crate) fn validate_cargo_git_url(raw: &str) -> std::result::Result<(), String> {
    if raw.is_empty() {
        return Err("git URL must not be empty".into());
    }
    if raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("git URL must not contain whitespace or control characters".into());
    }
    if raw.contains('\\') {
        return Err("git URL must not contain backslashes".into());
    }
    let Some((scheme, rest)) = raw.split_once("://") else {
        return Err(
            "git URL must include an explicit scheme with '://' (e.g. https://... or file:///...)"
                .into(),
        );
    };
    let scheme_lower = scheme.to_ascii_lowercase();
    if !matches!(
        scheme_lower.as_str(),
        "https" | "http" | "ssh" | "git" | "file"
    ) {
        return Err(format!(
            "unsupported git URL scheme '{scheme}' (expected https, http, ssh, git, or file)"
        ));
    }

    let (auth_and_path, query_or_frag) = match rest.find(['?', '#']) {
        Some(idx) => (&rest[..idx], Some(&rest[idx..])),
        None => (rest, None),
    };

    let has_forbidden_url_char = |s: &str| {
        s.chars()
            .any(|c| matches!(c, '<' | '>' | '"' | '{' | '}' | '|' | '^' | '`'))
    };
    if let Some(qf) = query_or_frag
        && has_forbidden_url_char(qf)
    {
        return Err("git URL query/fragment contains forbidden characters".into());
    }

    if scheme_lower == "file" {
        let Some((host, path_tail)) = auth_and_path.split_once('/') else {
            return Err("file:// git URL must include an absolute path (e.g. file:///path)".into());
        };
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return Err(format!(
                "file:// git URL host '{host}' is invalid (expected empty host as in file:///path or localhost)"
            ));
        }
        if path_tail.is_empty() {
            return Err("file:// git URL path must not be empty".into());
        }
        if has_forbidden_url_char(path_tail) {
            return Err("file:// git URL path contains forbidden characters".into());
        }
        return Ok(());
    }

    let (authority, path_opt) = match auth_and_path.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (auth_and_path, None),
    };
    if authority.is_empty() {
        return Err(format!("{scheme}:// git URL must include a non-empty host"));
    }
    if let Some(path) = path_opt
        && has_forbidden_url_char(path)
    {
        return Err("git URL path contains forbidden characters".into());
    }

    let host_port = match authority.split_once('@') {
        Some((userinfo, hp)) => {
            if userinfo.is_empty() || hp.contains('@') {
                return Err("git URL contains empty or ambiguous '@' userinfo".into());
            }
            if !userinfo.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(
                        b,
                        b'-' | b'.'
                            | b'_'
                            | b'~'
                            | b'!'
                            | b'$'
                            | b'&'
                            | b'\''
                            | b'('
                            | b')'
                            | b'*'
                            | b'+'
                            | b','
                            | b';'
                            | b'='
                            | b':'
                            | b'%'
                    )
            }) {
                return Err("git URL userinfo contains invalid characters".into());
            }
            hp
        }
        None => authority,
    };

    if host_port.is_empty() {
        return Err("git URL host must not be empty".into());
    }
    if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((ipv6, after_close)) = after_open.split_once(']') else {
            return Err("git URL has unclosed IPv6 host bracket '['".into());
        };
        if ipv6.parse::<Ipv6Addr>().is_err() {
            return Err(format!("git URL contains invalid IPv6 host '[{ipv6}]'"));
        }
        if !after_close.is_empty() {
            let Some(port_str) = after_close.strip_prefix(':') else {
                return Err("git URL has unexpected characters after IPv6 host".into());
            };
            validate_url_port(port_str)?;
        }
    } else {
        let (host, port_opt) = match host_port.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (host_port, None),
        };
        validate_whatwg_non_bracketed_host(host)?;
        if let Some(port_str) = port_opt {
            validate_url_port(port_str)?;
        }
    }

    Ok(())
}

/// Validates a non-bracketed URL host using WHATWG URL host/IPv4 semantics (matching Cargo's
/// `url` crate):
/// - Strips at most one trailing `.` (FQDN root dot), rejecting empty labels (`..`, leading `.`).
/// - If the final label is a number (all ASCII digits or `0x...` hex), the ENTIRE host MUST parse
///   as a valid WHATWG IPv4 address (1–4 parts, decimal/octal/hex, each non-final part `<= 255`,
///   final part `< 256^(5 - n)`), rejecting invalid IPv4 addresses (`192.0.2.999`, `08.0.0.1`)
///   AND numeric-TLD domains (`git.123`, `git.0x1`, `git.08`).
/// - Otherwise every dot-separated label must be a valid non-empty ASCII host label (no leading
///   or trailing `-`, only ASCII alphanumeric / `-` / `_`).
fn validate_whatwg_non_bracketed_host(host: &str) -> std::result::Result<(), String> {
    if host.is_empty() {
        return Err("git URL host must not be empty".into());
    }
    let mut parts: Vec<&str> = host.split('.').collect();
    if parts.last() == Some(&"") {
        parts.pop();
    }
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return Err(format!("git URL contains invalid host '{host}'"));
    }

    let last = *parts.last().expect("non-empty parts");
    if whatwg_label_is_number(last) {
        validate_whatwg_ipv4(host, &parts)
    } else {
        for label in &parts {
            if label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            {
                return Err(format!("git URL contains invalid host '{host}'"));
            }
            if label.len() >= 4 && label[..4].eq_ignore_ascii_case("xn--") {
                validate_idna_punycode_label(host, label)?;
            }
        }
        Ok(())
    }
}

const PUNY_BASE: u32 = 36;
const PUNY_TMIN: u32 = 1;
const PUNY_TMAX: u32 = 26;
const PUNY_SKEW: u32 = 38;
const PUNY_DAMP: u32 = 700;
const PUNY_INITIAL_BIAS: u32 = 72;
const PUNY_INITIAL_N: u32 = 0x80;

fn punycode_adapt(delta: u32, num_points: u32, first_time: bool) -> u32 {
    let mut d = if first_time {
        delta / PUNY_DAMP
    } else {
        delta >> 1
    };
    d += d / num_points;
    let mut k = 0u32;
    while d > ((PUNY_BASE - PUNY_TMIN) * PUNY_TMAX) / 2 {
        d /= PUNY_BASE - PUNY_TMIN;
        k += PUNY_BASE;
    }
    k + (((PUNY_BASE - PUNY_TMIN + 1) * d) / (d + PUNY_SKEW))
}

fn punycode_digit_value(b: u8) -> Option<u32> {
    match b {
        b'a'..=b'z' => Some((b - b'a') as u32),
        b'0'..=b'9' => Some((b - b'0') as u32 + 26),
        _ => None,
    }
}

fn punycode_encode_digit(d: u32) -> Option<char> {
    match d {
        0..=25 => Some((b'a' + d as u8) as char),
        26..=35 => Some((b'0' + (d - 26) as u8) as char),
        _ => None,
    }
}

fn punycode_decode(encoded: &str) -> Option<Vec<char>> {
    if encoded.is_empty() || encoded.len() > 255 {
        return None;
    }
    let (basic, delta_part) = match encoded.rfind('-') {
        Some(delim) => {
            let b = &encoded[..delim];
            let d = &encoded[delim + 1..];
            if b.is_empty() || d.is_empty() {
                return None;
            }
            (b, d)
        }
        None => ("", encoded),
    };
    let mut output: Vec<char> = basic.chars().collect();
    if output.iter().any(|c| !c.is_ascii()) {
        return None;
    }

    let mut n = PUNY_INITIAL_N;
    let mut i = 0u32;
    let mut bias = PUNY_INITIAL_BIAS;
    let bytes = delta_part.as_bytes();
    let mut pos = 0usize;

    while pos < bytes.len() {
        let oldi = i;
        let mut w = 1u32;
        let mut k = PUNY_BASE;
        loop {
            if pos >= bytes.len() {
                return None;
            }
            let digit = punycode_digit_value(bytes[pos])?;
            pos += 1;
            let inc = digit.checked_mul(w)?;
            i = i.checked_add(inc)?;
            let t = if k <= bias {
                PUNY_TMIN
            } else if k >= bias + PUNY_TMAX {
                PUNY_TMAX
            } else {
                k - bias
            };
            if digit < t {
                break;
            }
            w = w.checked_mul(PUNY_BASE - t)?;
            k = k.checked_add(PUNY_BASE)?;
        }
        let out_len_plus_1 = (output.len() as u32).checked_add(1)?;
        bias = punycode_adapt(i - oldi, out_len_plus_1, oldi == 0);
        n = n.checked_add(i / out_len_plus_1)?;
        i %= out_len_plus_1;
        let ch = char::from_u32(n)?;
        if ch.is_ascii() || output.len() >= 255 {
            return None;
        }
        output.insert(i as usize, ch);
        i = i.checked_add(1)?;
    }

    if !output.iter().any(|c| !c.is_ascii()) {
        return None;
    }
    Some(output)
}

fn punycode_encode(input: &[char]) -> Option<String> {
    let mut out = String::new();
    let mut basic_count = 0u32;
    for &ch in input {
        if ch.is_ascii() {
            out.push(ch);
            basic_count += 1;
        }
    }
    let mut handled = basic_count;
    if basic_count > 0 {
        out.push('-');
    }
    let mut n = PUNY_INITIAL_N;
    let mut delta = 0u32;
    let mut bias = PUNY_INITIAL_BIAS;
    let total = input.len() as u32;

    while handled < total {
        let min_cp = input
            .iter()
            .map(|&c| c as u32)
            .filter(|&cp| cp >= n)
            .min()?;
        delta = delta.checked_add((min_cp - n).checked_mul(handled + 1)?)?;
        n = min_cp;
        for &ch in input {
            let cp = ch as u32;
            if cp < n {
                delta = delta.checked_add(1)?;
            } else if cp == n {
                let mut q = delta;
                let mut k = PUNY_BASE;
                loop {
                    let t = if k <= bias {
                        PUNY_TMIN
                    } else if k >= bias + PUNY_TMAX {
                        PUNY_TMAX
                    } else {
                        k - bias
                    };
                    if q < t {
                        break;
                    }
                    let digit = t + ((q - t) % (PUNY_BASE - t));
                    out.push(punycode_encode_digit(digit)?);
                    q = (q - t) / (PUNY_BASE - t);
                    k = k.checked_add(PUNY_BASE)?;
                }
                out.push(punycode_encode_digit(q)?);
                bias = punycode_adapt(delta, handled + 1, handled == basic_count);
                delta = 0;
                handled += 1;
            }
        }
        delta = delta.checked_add(1)?;
        n = n.checked_add(1)?;
    }
    Some(out)
}

fn is_valid_uts46_decoded_char(ch: char) -> bool {
    if ch.is_ascii() {
        return matches!(ch, 'a'..='z' | '0'..='9' | '-' | '_');
    }
    let cp = ch as u32;
    if ch.is_control() || ch.is_whitespace() {
        return false;
    }
    // Reject Latin-1 C1 controls, punctuation, symbols, uppercase letters, and fractions:
    // the only valid UTS #46 NonTransitional code points in U+0080..=U+00FF are U+00DF..=U+00F6
    // and U+00F8..=U+00FF.
    if (0x0080..=0x00DF).contains(&cp) && cp != 0x00DF {
        return false;
    }
    if cp == 0x00F7 {
        return false;
    }
    // Reject Unicode noncharacters, private-use planes, and default-ignorable formatting chars.
    if (cp & 0xFFFE) == 0xFFFE
        || (0xFDD0..=0xFDEF).contains(&cp)
        || (0xE000..=0xF8FF).contains(&cp)
        || (0xF0000..=0xFFFFD).contains(&cp)
        || (0x100000..=0x10FFFD).contains(&cp)
        || (0x200B..=0x200F).contains(&cp)
        || (0x202A..=0x202E).contains(&cp)
        || (0x2060..=0x206F).contains(&cp)
        || cp == 0xFEFF
    {
        return false;
    }
    // Reject any uppercase / titlecase / case-mapped character (UTS #46 A-labels decode strictly
    // to already case-folded U-labels).
    let mut lower = ch.to_lowercase();
    if lower.next() != Some(ch) || lower.next().is_some() {
        return false;
    }
    true
}

/// Validates an RFC 3492 / UTS #46 Punycode `xn--` host label (matching Cargo's `url`/`idna`
/// international domain name validation).
fn validate_idna_punycode_label(host: &str, label: &str) -> std::result::Result<(), String> {
    let lower = label.to_ascii_lowercase();
    let encoded = &lower[4..];
    let Some(decoded) = punycode_decode(encoded) else {
        return Err(format!(
            "git URL contains invalid international domain name label '{label}' in host '{host}'"
        ));
    };
    if decoded.is_empty()
        || decoded.first() == Some(&'-')
        || decoded.last() == Some(&'-')
        || (decoded.len() >= 4 && decoded[2] == '-' && decoded[3] == '-')
    {
        return Err(format!(
            "git URL contains invalid international domain name label '{label}' in host '{host}'"
        ));
    }
    // Reject leading combining diacritical marks and non-NFC Latin diacritics following ASCII letters.
    if matches!(decoded[0] as u32, 0x0300..=0x036F) {
        return Err(format!(
            "git URL contains invalid international domain name label '{label}' in host '{host}'"
        ));
    }
    for (idx, &ch) in decoded.iter().enumerate() {
        if !is_valid_uts46_decoded_char(ch) {
            return Err(format!(
                "git URL contains invalid international domain name label '{label}' in host '{host}'"
            ));
        }
        if idx > 0 && matches!(ch as u32, 0x0300..=0x036F) && decoded[idx - 1].is_ascii_alphabetic()
        {
            return Err(format!(
                "git URL contains non-NFC international domain name label '{label}' in host '{host}'"
            ));
        }
    }
    if punycode_encode(&decoded).as_deref() != Some(encoded) {
        return Err(format!(
            "git URL contains non-canonical Punycode label '{label}' in host '{host}'"
        ));
    }
    Ok(())
}

fn whatwg_label_is_number(label: &str) -> bool {
    if label.is_empty() {
        return false;
    }
    if label.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some(hex) = label
        .strip_prefix("0x")
        .or_else(|| label.strip_prefix("0X"))
    {
        return hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    false
}

fn parse_whatwg_ipv4_number(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        if hex.is_empty() {
            return Some(0);
        }
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return u64::from_str_radix(hex, 16).ok();
    }
    if part.len() >= 2 && part.starts_with('0') {
        if !part.bytes().all(|b| matches!(b, b'0'..=b'7')) {
            return None;
        }
        return u64::from_str_radix(part, 8).ok();
    }
    if !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

fn validate_whatwg_ipv4(host: &str, parts: &[&str]) -> std::result::Result<(), String> {
    if parts.is_empty() || parts.len() > 4 {
        return Err(format!("git URL contains invalid IPv4 host '{host}'"));
    }
    let mut nums = Vec::with_capacity(parts.len());
    for part in parts {
        let Some(n) = parse_whatwg_ipv4_number(part) else {
            return Err(format!("git URL contains invalid IPv4 host '{host}'"));
        };
        nums.push(n);
    }
    let n = nums.len();
    for &octet in &nums[..n - 1] {
        if octet > 255 {
            return Err(format!("git URL contains invalid IPv4 host '{host}'"));
        }
    }
    let last_limit: u64 = match n {
        1 => u32::MAX as u64,
        2 => (1u64 << 24) - 1,
        3 => (1u64 << 16) - 1,
        4 => 255,
        _ => unreachable!(),
    };
    if nums[n - 1] > last_limit {
        return Err(format!("git URL contains invalid IPv4 host '{host}'"));
    }
    Ok(())
}

fn validate_url_port(port_str: &str) -> std::result::Result<(), String> {
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("git URL contains invalid port '{port_str}'"));
    }
    if port_str.parse::<u16>().is_err() {
        return Err(format!("git URL port '{port_str}' exceeds 65535"));
    }
    Ok(())
}

/// Validates an existing `[workspace.dependencies].<ref_pkg>` entry against all source selector
/// conflicts (`tag`, `branch`, `path`, `version`, `registry`, `registry-index`, `git`, `rev`,
/// `package`, `features`, `default-features`, invalid git URL, and malformed keys).
///
/// When `prev_locked` is `Some(...)` (previewing an upgrade/reinstall of an already-locked
/// reference block), an existing clean entry matching `prev_locked` is also permitted.
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_reference_workspace_dep(
    ws_root: &str,
    ref_pkg: &str,
    block_id: &str,
    expected: ExpectedReferencePin<'_>,
    prev_locked: Option<ExpectedReferencePin<'_>>,
    expected_default_features: bool,
    prev_locked_default_features: Option<bool>,
    obs: &WorkspaceDepObserved,
) -> Vec<String> {
    let mut issues = Vec::new();
    let prefix = format!(
        "{} [workspace.dependencies].{ref_pkg}",
        ws_cargo_manifest_path(ws_root)
    );

    if !obs.invalid_keys.is_empty() {
        issues.push(format!(
            "{prefix} has invalid selector/configuration key value(s) ({:?}) conflicting with '{block_id}'",
            obs.invalid_keys
        ));
    }
    if obs.package_alias.is_some() {
        issues.push(format!(
            "{prefix} has unexpected package alias '{:?}' conflicting with pinned block '{block_id}'",
            obs.package_alias
        ));
    }
    if obs.path.is_some() {
        issues.push(format!(
            "{prefix} must not override pinned source with local path '{:?}' for '{block_id}'",
            obs.path
        ));
    }
    if obs.tag.is_some() {
        issues.push(format!(
            "{prefix} must not specify conflicting git tag '{:?}' alongside pinned source for '{block_id}'",
            obs.tag
        ));
    }
    if obs.branch.is_some() {
        issues.push(format!(
            "{prefix} must not specify conflicting git branch '{:?}' alongside pinned source for '{block_id}'",
            obs.branch
        ));
    }
    if obs.registry.is_some() {
        issues.push(format!(
            "{prefix} must not specify conflicting registry '{:?}' for '{block_id}'",
            obs.registry
        ));
    }
    if obs.registry_index.is_some() {
        issues.push(format!(
            "{prefix} must not specify conflicting registry-index '{:?}' for '{block_id}'",
            obs.registry_index
        ));
    }
    if !obs.features.is_empty() || obs.has_features_key {
        issues.push(format!(
            "{prefix} must not declare features workspace-wide ({:?}); only the single owning crate controls optional features for '{block_id}'",
            obs.features
        ));
    }
    let observed_default_features = obs.default_features.unwrap_or(true);
    if observed_default_features != expected_default_features
        && prev_locked_default_features != Some(observed_default_features)
    {
        if !expected_default_features {
            issues.push(format!(
                "{prefix} must explicitly set default-features = false for '{block_id}' (found {:?})",
                obs.default_features
            ));
        } else {
            issues.push(format!(
                "{prefix} sets default-features = false, but '{block_id}' requires default-features = true"
            ));
        }
    }
    if let Some(git_url) = obs.git.as_deref()
        && let Err(reason) = validate_cargo_git_url(git_url)
    {
        issues.push(format!(
            "{prefix} has invalid git URL '{git_url}' for '{block_id}': {reason}"
        ));
    }
    if let ExpectedReferencePin::GitRev { git, .. } = expected
        && obs.git.as_deref() != Some(git)
        && let Err(reason) = validate_cargo_git_url(git)
    {
        issues.push(format!(
            "{prefix} expected git URL '{git}' for '{block_id}' is invalid: {reason}"
        ));
    }

    let matches_pin = |pin: ExpectedReferencePin<'_>| match pin {
        ExpectedReferencePin::GitRev { git, rev } => {
            obs.git.as_deref() == Some(git)
                && obs.rev.as_deref() == Some(rev)
                && obs.version.is_none()
        }
        ExpectedReferencePin::Version { version } => {
            obs.version.as_deref() == Some(version) && obs.git.is_none() && obs.rev.is_none()
        }
    };

    if matches_pin(expected) || prev_locked.is_some_and(matches_pin) {
        return issues;
    }

    match expected {
        ExpectedReferencePin::Version { version } => {
            if obs.version.as_deref() != Some(version) {
                issues.push(format!(
                    "{prefix} version '{:?}' != expected '{version}' for '{block_id}'",
                    obs.version
                ));
            }
            if obs.git.is_some() || obs.rev.is_some() {
                issues.push(format!(
                    "{prefix} declares git/rev while pinned as version '{version}' for '{block_id}'"
                ));
            }
        }
        ExpectedReferencePin::GitRev { git, rev } => {
            if obs.git.as_deref() != Some(git) {
                issues.push(format!(
                    "{prefix} git '{:?}' != expected '{git}' for '{block_id}'",
                    obs.git
                ));
            }
            if obs.rev.as_deref() != Some(rev) {
                issues.push(format!(
                    "{prefix} rev '{:?}' != expected '{rev}' for '{block_id}'",
                    obs.rev
                ));
            }
            if obs.version.is_some() {
                issues.push(format!(
                    "{prefix} declares version '{:?}' while pinned as git-rev for '{block_id}'",
                    obs.version
                ));
            }
        }
    }

    issues
}

/// Validates ALL dependency edges targeting `ref_pkg` across EVERY effective workspace member
/// (normal, dev, build, and `[target.<cfg>.*]`).
///
/// Returns `(manifest_rel_path, message)` tuples so both `preview` (`InstallConflict`) and
/// `verify` (`wiring_issues`) enforce the exact same single-owner reference-edge contract.
pub(crate) fn validate_reference_crate_edges(
    ws_root: &str,
    owner_path: &str,
    ref_pkg: &str,
    expected_normal_features: &BTreeSet<String>,
    expected_target_features: &BTreeMap<String, BTreeSet<String>>,
    require_owner_edge_present: bool,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<(String, String)> {
    let mut issues = Vec::new();
    let ref_pkg_norm = ref_pkg.replace('_', "-");
    let mut owner_normal_edges: Vec<&CrateDepObserved> = Vec::new();

    for (member, edges) in &wiring.crate_dep_edges {
        let member_manifest = member_cargo_manifest_path(ws_root, member);
        for edge in edges {
            let resolved = resolve_edge_crate_name(edge, wiring);
            if resolved != ref_pkg_norm {
                continue;
            }
            if member == owner_path {
                if edge.kind != CrateDepKind::Normal {
                    issues.push((
                        member_manifest.clone(),
                        format!(
                            "{member_manifest} must not declare {} edge on pinned reference crate '{ref_pkg}' (only normal single-owner edges are permitted)",
                            format_dep_edge(edge)
                        ),
                    ));
                } else {
                    owner_normal_edges.push(edge);
                    if edge.key != ref_pkg
                        || !edge.workspace
                        || edge.optional == Some(true)
                        || edge.version.is_some()
                        || edge.git.is_some()
                        || edge.rev.is_some()
                        || edge.branch.is_some()
                        || edge.tag.is_some()
                        || edge.path.is_some()
                        || edge.registry.is_some()
                        || edge.registry_index.is_some()
                        || edge.package_alias.is_some()
                        || edge.default_features == Some(true)
                        || !edge.extra_keys.is_empty()
                        || !edge.invalid_keys.is_empty()
                    {
                        issues.push((
                            member_manifest.clone(),
                            format!(
                                "{member_manifest} edge '{}' on '{ref_pkg}' must inherit strictly via required `workspace = true` without optional/source/alias/default-features/extra overrides",
                                format_dep_edge(edge)
                            ),
                        ));
                    }
                }
            } else {
                issues.push((
                    member_manifest.clone(),
                    format!(
                        "non-owner crate {member_manifest} must not depend on single-owner reference crate '{ref_pkg}' via '{}'",
                        format_dep_edge(edge)
                    ),
                ));
            }
        }
    }

    let owner_manifest = member_cargo_manifest_path(ws_root, owner_path);
    if require_owner_edge_present && owner_normal_edges.is_empty() {
        issues.push((
            owner_manifest.clone(),
            format!("{owner_manifest} is missing dependency edge on '{ref_pkg}'"),
        ));
        return issues;
    }
    if require_owner_edge_present && !owner_normal_edges.iter().any(|e| e.target_cfg.is_none()) {
        issues.push((
            owner_manifest.clone(),
            format!("{owner_manifest} is missing unconditional [dependencies] edge on '{ref_pkg}'"),
        ));
    }

    let observed_normal: BTreeSet<String> = owner_normal_edges
        .iter()
        .filter(|e| e.target_cfg.is_none())
        .flat_map(|e| e.features.iter().cloned())
        .collect();
    let mut observed_by_cfg: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for edge in owner_normal_edges.iter().filter(|e| e.target_cfg.is_some()) {
        let cfg = edge.target_cfg.clone().unwrap();
        observed_by_cfg
            .entry(cfg)
            .or_default()
            .extend(edge.features.iter().cloned());
    }

    if require_owner_edge_present {
        if observed_normal != *expected_normal_features {
            issues.push((
                owner_manifest.clone(),
                format!(
                    "{owner_manifest} normal features for '{ref_pkg}' ({observed_normal:?}) != locked ({expected_normal_features:?})"
                ),
            ));
        }
        if observed_by_cfg != *expected_target_features {
            issues.push((
                owner_manifest.clone(),
                format!(
                    "{owner_manifest} target-gated features for '{ref_pkg}' ({observed_by_cfg:?}) != locked ({expected_target_features:?})"
                ),
            ));
        }
    } else {
        // In preview, reject any pre-existing unauthorized features on the owner edge (since
        // non-destructive patching unions features and would otherwise fail immediate verify).
        let extra_normal: Vec<&String> = observed_normal
            .difference(expected_normal_features)
            .collect();
        if !extra_normal.is_empty() {
            issues.push((
                owner_manifest.clone(),
                format!(
                    "{owner_manifest} declares unauthorized normal feature(s) {extra_normal:?} on '{ref_pkg}' (allowed: {expected_normal_features:?})"
                ),
            ));
        }
        for (cfg, feats) in &observed_by_cfg {
            let allowed = expected_target_features.get(cfg);
            let extras: Vec<&String> = feats
                .iter()
                .filter(|f| !allowed.is_some_and(|set| set.contains(*f)))
                .collect();
            if !extras.is_empty() {
                issues.push((
                    owner_manifest.clone(),
                    format!(
                        "{owner_manifest} declares unauthorized target.'{cfg}' feature(s) {extras:?} on '{ref_pkg}'"
                    ),
                ));
            }
        }
    }

    issues
}

/// Controls strictness of `<ws_root>/dependency-owners.toml` validation across pre-install,
/// pre-upgrade (prior state), and post-projection / `verify` (exact final state) phases.
#[derive(Clone, Copy, Debug)]
pub(crate) enum OwnerRegistryMode<'a> {
    /// Pre-install check against live `existing_wiring`: entry may be absent; if present, must
    /// match managed identity and have no unexpected extras outside `expected_owns`.
    PreInstall,
    /// Pre-upgrade check against PRIOR live `existing_wiring`: entry MUST already exist with
    /// matching prior identity/notice and contain every crate in `required_prior_owns` without
    /// unexpected extras outside `expected_owns` (permitting legitimate `wraps_external` additions
    /// introduced in the target upgrade version).
    PriorUpgrade {
        required_prior_owns: &'a BTreeSet<String>,
    },
    /// Final projected or `verify` check: entry MUST exist and match `expected_owns` and
    /// `expected_notice_sha256` exactly.
    ExactMatch,
}

/// Validates `<ws_root>/dependency-owners.toml` for legacy `external` vs managed `owns_external`
/// conflicts on the target `[owners.<owner_key>]` entry AND incompatible external-crate
/// ownership across other `[owners.*]` entries.
///
/// Returns `(path, code, message)` tuples shared by `preview` and `verify`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_owner_registry_conflicts(
    ws_root: &str,
    block_id: &str,
    owner_key: &str,
    expected_crate_path: &str,
    expected_package: &str,
    expected_mode: &str,
    expected_owns: &BTreeSet<String>,
    incompatible_externals: &[String],
    ref_pkg: Option<&str>,
    expected_notice_sha256: Option<&str>,
    wiring: &WorkspaceWiringSnapshot,
    check_mode: OwnerRegistryMode<'_>,
) -> Vec<(String, String, String)> {
    let mut issues = Vec::new();
    let owners_path = join_workspace_rel_path(ws_root, "dependency-owners.toml");
    let must_exist = !matches!(check_mode, OwnerRegistryMode::PreInstall);

    match wiring.owner_entries.get(owner_key) {
        Some(owner) if owner.is_legacy_array => {
            issues.push((
                owners_path.clone(),
                "owner_registry_conflict".into(),
                format!(
                    "{owners_path} [owners.{owner_key}] is a legacy string-array entry ({:?}); refusing to overwrite unrelated owner entry for '{block_id}'",
                    owner.owns_external
                ),
            ));
        }
        Some(owner) => {
            if owner.has_legacy_external_key {
                issues.push((
                    owners_path.clone(),
                    "owner_registry_conflict".into(),
                    format!(
                        "{owners_path} [owners.{owner_key}] declares legacy 'external' field ({:?}) conflicting with catalog-managed 'owns_external' for '{block_id}'; remove or migrate legacy 'external' first",
                        owner.legacy_external
                    ),
                ));
            }
            if owner.crate_path.as_deref() != Some(expected_crate_path) {
                issues.push((
                    owners_path.clone(),
                    "owner_registry_conflict".into(),
                    format!(
                        "{owners_path} [owners.{owner_key}].crate_path '{:?}' != expected '{expected_crate_path}' for '{block_id}'; refusing to overwrite unrelated owner entry",
                        owner.crate_path
                    ),
                ));
            }
            if owner.package.as_deref() != Some(expected_package) {
                issues.push((
                    owners_path.clone(),
                    "owner_registry_conflict".into(),
                    format!(
                        "{owners_path} [owners.{owner_key}].package '{:?}' != expected '{expected_package}' for '{block_id}'; refusing to overwrite unrelated owner entry",
                        owner.package
                    ),
                ));
            }
            if let Some(existing_bid) = owner.block_id.as_deref() {
                if existing_bid != block_id {
                    issues.push((
                        owners_path.clone(),
                        "owner_registry_conflict".into(),
                        format!(
                            "{owners_path} [owners.{owner_key}] is already managed by block '{existing_bid}', conflicting with '{block_id}'"
                        ),
                    ));
                }
            } else if must_exist {
                issues.push((
                    owners_path.clone(),
                    "owner_registry_conflict".into(),
                    format!(
                        "{owners_path} [owners.{owner_key}].block_id 'None' != expected '{block_id}'"
                    ),
                ));
            }
            if let Some(existing_mode) = owner.mode.as_deref() {
                if existing_mode != expected_mode {
                    issues.push((
                        owners_path.clone(),
                        "owner_registry_conflict".into(),
                        format!(
                            "{owners_path} [owners.{owner_key}].mode '{existing_mode}' != expected '{expected_mode}' for '{block_id}'"
                        ),
                    ));
                }
            } else if must_exist {
                issues.push((
                    owners_path.clone(),
                    "owner_registry_conflict".into(),
                    format!(
                        "{owners_path} [owners.{owner_key}].mode 'None' != expected '{expected_mode}'"
                    ),
                ));
            }
            if must_exist {
                match (expected_notice_sha256, owner.notice_sha256.as_deref()) {
                    (Some(expected), Some(actual)) if actual == expected => {}
                    (Some(expected), actual) => {
                        issues.push((
                            owners_path.clone(),
                            "owner_registry_conflict".into(),
                            format!(
                                "{owners_path} [owners.{owner_key}].notice_sha256 '{actual:?}' != expected '{expected}' for '{block_id}'"
                            ),
                        ));
                    }
                    (None, Some(actual)) => {
                        issues.push((
                            owners_path.clone(),
                            "owner_registry_conflict".into(),
                            format!(
                                "{owners_path} [owners.{owner_key}].notice_sha256 '{actual}' is unexpected for '{block_id}' (no NOTICE file pinned)"
                            ),
                        ));
                    }
                    (None, None) => {}
                }
            }
            let observed_owns: BTreeSet<String> = owner.owns_external.iter().cloned().collect();
            if owner.owns_external.len() != observed_owns.len() {
                issues.push((
                    owners_path.clone(),
                    "owner_registry_conflict".into(),
                    format!(
                        "{owners_path} [owners.{owner_key}].owns_external contains duplicate entries ({:?})",
                        owner.owns_external
                    ),
                ));
            } else {
                match check_mode {
                    OwnerRegistryMode::ExactMatch => {
                        if observed_owns != *expected_owns {
                            issues.push((
                                owners_path.clone(),
                                "owner_registry_conflict".into(),
                                format!(
                                    "{owners_path} [owners.{owner_key}].owns_external ({:?}) != expected managed set ({:?})",
                                    owner.owns_external, expected_owns
                                ),
                            ));
                        }
                    }
                    OwnerRegistryMode::PriorUpgrade {
                        required_prior_owns,
                    } => {
                        let missing_required: Vec<&String> =
                            required_prior_owns.difference(&observed_owns).collect();
                        if !missing_required.is_empty() {
                            issues.push((
                                owners_path.clone(),
                                "owner_registry_conflict".into(),
                                format!(
                                    "{owners_path} [owners.{owner_key}].owns_external ({:?}) is missing required prior owned crate(s) ({missing_required:?}) for '{block_id}'",
                                    owner.owns_external
                                ),
                            ));
                        }
                        let extras: Vec<&String> =
                            observed_owns.difference(expected_owns).collect();
                        if !extras.is_empty() {
                            issues.push((
                                owners_path.clone(),
                                "owner_registry_conflict".into(),
                                format!(
                                    "{owners_path} [owners.{owner_key}].owns_external contains unexpected entries ({extras:?}) outside managed set ({expected_owns:?}) for '{block_id}'"
                                ),
                            ));
                        }
                    }
                    OwnerRegistryMode::PreInstall => {
                        let extras: Vec<&String> =
                            observed_owns.difference(expected_owns).collect();
                        if !extras.is_empty() {
                            issues.push((
                                owners_path.clone(),
                                "owner_registry_conflict".into(),
                                format!(
                                    "{owners_path} [owners.{owner_key}].owns_external contains unexpected entries ({extras:?}) outside managed set ({expected_owns:?}) for '{block_id}'"
                                ),
                            ));
                        }
                    }
                }
            }
        }
        None if must_exist => {
            issues.push((
                owners_path.clone(),
                "owner_registry_conflict".into(),
                format!("{owners_path} is missing [owners.{owner_key}]"),
            ));
        }
        None => {}
    }

    // Check all OTHER owner registry rows (`owns_external` AND legacy `external`) for
    // incompatible external crates or conflicting ownership of `ref_pkg`.
    let mut forbidden_norms: BTreeSet<String> = incompatible_externals
        .iter()
        .map(|s| s.replace('_', "-"))
        .collect();
    if let Some(pkg) = ref_pkg {
        forbidden_norms.insert(pkg.replace('_', "-"));
    }
    if !forbidden_norms.is_empty() {
        for (other_key, entry) in &wiring.owner_entries {
            if other_key == owner_key {
                continue;
            }
            for declared in entry
                .owns_external
                .iter()
                .chain(entry.legacy_external.iter())
            {
                let norm = declared.replace('_', "-");
                if forbidden_norms.contains(&norm) {
                    issues.push((
                        owners_path.clone(),
                        "incompatible_owner".into(),
                        format!(
                            "incompatible external owner: {owners_path} [owners.{other_key}] already owns '{declared}' alongside block '{block_id}'"
                        ),
                    ));
                }
            }
        }
    }

    issues
}

/// Checks physical shared owners AND all effective workspace member dependency edges for
/// `incompatible_external_owners`, scoped strictly to the target's effective `ws_root`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_incompatible_external_owners(
    ws_root: &str,
    target: &str,
    slot: &str,
    owner_path: &str,
    block_id: &str,
    incompatible_externals: &[String],
    local_owners: &[LocalOwner],
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<(String, String)> {
    let mut issues = Vec::new();
    let mut reported: BTreeSet<(String, String)> = BTreeSet::new();

    for forbidden in incompatible_externals {
        let forbidden_norm = forbidden.replace('_', "-");
        for existing in local_owners {
            if existing.target == target
                && existing.workspace_root == ws_root
                && existing.slot != slot
                && existing
                    .owns_external
                    .iter()
                    .any(|e| e.replace('_', "-") == forbidden_norm)
                && reported.insert((forbidden_norm.clone(), existing.crate_path.clone()))
            {
                issues.push((
                    existing.crate_path.clone(),
                    format!(
                        "incompatible external owner: external crate '{forbidden}' is already owned by '{}' ({}); reuse that owner or perform an explicit migration before installing '{block_id}'",
                        existing.crate_path, existing.package_name
                    ),
                ));
            }
        }
        for (member, edges) in &wiring.crate_dep_edges {
            if member == owner_path {
                continue;
            }
            let member_repo_path = normalize_joined_rel_path(ws_root, member)
                .unwrap_or_else(|| join_workspace_rel_path(ws_root, member));
            let member_manifest = member_cargo_manifest_path(ws_root, member);
            for edge in edges {
                let resolved = resolve_edge_crate_name(edge, wiring);
                if resolved == forbidden_norm
                    && reported.insert((forbidden_norm.clone(), member_repo_path.clone()))
                {
                    issues.push((
                        member_manifest.clone(),
                        format!(
                            "incompatible external owner: '{member_manifest}' depends on '{forbidden}' via '{}' alongside block '{block_id}'",
                            format_dep_edge(edge)
                        ),
                    ));
                    break;
                }
            }
        }
    }

    issues
}

/// Exact canonical predicate for a managed local workspace path dependency: the table must
/// declare strictly `{ path = "<expected_rel_path>" }` with zero extra, malformed, or empty
/// keys (including `features = []`). Shared identically by `install`, `verify`, and `kernel`.
pub(crate) fn is_canonical_local_workspace_dep(
    obs: &WorkspaceDepObserved,
    expected_rel_path: &str,
) -> bool {
    obs.path.as_deref() == Some(expected_rel_path)
        && obs.invalid_keys.is_empty()
        && obs.extra_keys.is_empty()
        && !obs.has_features_key
        && obs.features.is_empty()
        && obs.version.is_none()
        && obs.git.is_none()
        && obs.rev.is_none()
        && obs.branch.is_none()
        && obs.tag.is_none()
        && obs.registry.is_none()
        && obs.registry_index.is_none()
        && obs.package_alias.is_none()
        && obs.default_features.is_none()
}

/// Validates an existing `[workspace.dependencies].<dep_key>` entry for a catalog-managed local
/// workspace crate (`shared-<slot>-domain` or `shared-<slot>-<layer>`).
///
/// The entry must match the exact canonical `{ path = "<expected_rel_path>" }` with NO
/// conflicting keys (`version`, `git`, `rev`, `branch`, `tag`, `package`, `registry`,
/// `registry-index`, `features` (including empty `features = []`), `default-features`,
/// `optional`, extra/unknown keys, or malformed/duplicate keys).
pub(crate) fn validate_local_workspace_dep(
    ws_root: &str,
    dep_key: &str,
    expected_rel_path: &str,
    block_id: &str,
    obs: &WorkspaceDepObserved,
) -> Vec<String> {
    if is_canonical_local_workspace_dep(obs, expected_rel_path) {
        return Vec::new();
    }
    let mut issues = Vec::new();
    let prefix = format!(
        "{} [workspace.dependencies].{dep_key}",
        ws_cargo_manifest_path(ws_root)
    );

    if obs.path.as_deref() != Some(expected_rel_path) {
        issues.push(format!(
            "{prefix} path '{:?}' != expected '{expected_rel_path}' for managed crate of '{block_id}'",
            obs.path
        ));
    }
    if !obs.invalid_keys.is_empty() {
        issues.push(format!(
            "{prefix} has invalid selector/configuration key(s) ({:?}) conflicting with managed local crate for '{block_id}'",
            obs.invalid_keys
        ));
    }
    if !obs.extra_keys.is_empty() {
        issues.push(format!(
            "{prefix} has unexpected extra key(s) ({:?}) conflicting with canonical local path '{expected_rel_path}' for '{block_id}'",
            obs.extra_keys
        ));
    }
    if obs.has_features_key || !obs.features.is_empty() {
        issues.push(format!(
            "{prefix} must not declare 'features' ({:?}) on managed local path dependency '{expected_rel_path}' for '{block_id}'",
            obs.features
        ));
    }
    if obs.version.is_some()
        || obs.git.is_some()
        || obs.rev.is_some()
        || obs.branch.is_some()
        || obs.tag.is_some()
        || obs.registry.is_some()
        || obs.registry_index.is_some()
        || obs.package_alias.is_some()
        || obs.default_features.is_some()
    {
        issues.push(format!(
            "{prefix} has unexpected source/alias/default-features override ({obs:?}) conflicting with canonical local path '{expected_rel_path}' for '{block_id}'"
        ));
    }

    issues
}

/// Validates that no unrelated effective workspace member (root `[package]`, explicit member,
/// glob-expanded member, or implicit path-dep member) declares any managed package name
/// (`shared-<slot>-domain`, `shared-<slot>-<layer>`, or reused `shared-kernel-domain`) at a
/// different path, and that an existing crate at the managed path does not declare a different
/// `[package].name`.
pub(crate) fn validate_managed_package_name_collisions(
    ws_root: &str,
    managed_crates: &[(&str, &str)],
    check_reused_kernel: bool,
    block_id: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<(String, String)> {
    let mut issues = Vec::new();

    for &(expected_member, managed_pkg) in managed_crates {
        let managed_norm = managed_pkg.replace('_', "-");
        for (member, pkg) in &wiring.crate_packages {
            let Some(actual_name) = pkg.name.as_deref() else {
                continue;
            };
            let member_manifest = member_cargo_manifest_path(ws_root, member);
            if member == expected_member {
                if actual_name != managed_pkg {
                    issues.push((
                        member_manifest.clone(),
                        format!(
                            "{member_manifest} [package].name '{actual_name}' != expected managed package '{managed_pkg}' for block '{block_id}'"
                        ),
                    ));
                }
            } else if actual_name.replace('_', "-") == managed_norm {
                issues.push((
                    member_manifest.clone(),
                    format!(
                        "duplicate workspace package name '{actual_name}': unrelated member '{member_manifest}' already declares managed package '{managed_pkg}' required by block '{block_id}'"
                    ),
                ));
            }
        }
    }

    if check_reused_kernel {
        let kernel_norm = CANONICAL_KERNEL_PKG.replace('_', "-");
        for (member, pkg) in &wiring.crate_packages {
            let Some(actual_name) = pkg.name.as_deref() else {
                continue;
            };
            if actual_name.replace('_', "-") == kernel_norm {
                let norm_dir = normalize_joined_rel_path(ws_root, member);
                if norm_dir.as_deref() != Some(CANONICAL_KERNEL_DIR) {
                    let member_manifest = member_cargo_manifest_path(ws_root, member);
                    issues.push((
                        member_manifest.clone(),
                        format!(
                            "duplicate workspace package name '{actual_name}': workspace member '{member_manifest}' collides with reused canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' for block '{block_id}'"
                        ),
                    ));
                }
            }
        }
    }

    issues
}

/// Validates that NO two effective workspace members (existing, newly visible via un-exclusion,
/// or planned) collide on package name — catching BOTH exact duplicates AND Cargo-normalized
/// `name.replace('-', "_")` collisions across ALL members in `wiring.crate_packages`.
/// Shared identically by `install` preview (on `proposed_wiring`) and `verify`.
pub(crate) fn validate_all_workspace_package_collisions(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<(String, String)> {
    let mut by_norm: BTreeMap<String, Vec<(&str, &str)>> = BTreeMap::new();
    for (member, pkg) in &wiring.crate_packages {
        let Some(name) = pkg.name.as_deref() else {
            continue;
        };
        by_norm
            .entry(name.replace('-', "_"))
            .or_default()
            .push((member.as_str(), name));
    }

    let mut issues = Vec::new();
    for members in by_norm.values() {
        if members.len() < 2 {
            continue;
        }
        let (first_member, first_name) = members[0];
        let first_manifest = member_cargo_manifest_path(ws_root, first_member);
        for &(other_member, other_name) in &members[1..] {
            let other_manifest = member_cargo_manifest_path(ws_root, other_member);
            issues.push((
                other_manifest.clone(),
                format!(
                    "duplicate workspace package name '{other_name}' in '{other_manifest}' collides with '{first_name}' in '{first_manifest}'"
                ),
            ));
        }
    }
    issues
}

const MAX_BOUNDED_DIAG_ISSUES: usize = 16;
const MAX_BOUNDED_DIAG_BYTES: usize = 4 * 1024;
const BOUNDED_DIAG_NOTICE_RESERVE: usize = 112;
const BOUNDED_DIAG_BODY_BUDGET: usize = MAX_BOUNDED_DIAG_BYTES - BOUNDED_DIAG_NOTICE_RESERVE;
const MAX_BOUNDED_DIAG_TOKEN_BYTES: usize = 128;

fn validate_workspace_package_metadata(
    ws_cargo: &str,
    ws_package: &WorkspacePackageFields,
    push_issue: &mut impl FnMut(String, String),
) {
    let ws_cargo_tok = truncate_overlap_token(ws_cargo, MAX_BOUNDED_DIAG_TOKEN_BYTES);
    if ws_package.invalid_edition {
        push_issue(
            ws_cargo.to_string(),
            format!(
                "{ws_cargo_tok} [workspace.package].edition must be a Rust edition string ('2015', '2018', '2021', or '2024')"
            ),
        );
    }
    if ws_package.invalid_rust_version {
        push_issue(
            ws_cargo.to_string(),
            format!(
                "{ws_cargo_tok} [workspace.package].rust-version must be a valid Cargo MSRV string (e.g. '1.89')"
            ),
        );
    } else if let Some(ws_rv) = ws_package.rust_version.as_deref()
        && let Err(err) = Version::parse_msrv(ws_rv)
    {
        push_issue(
            ws_cargo.to_string(),
            format!(
                "{ws_cargo_tok} [workspace.package].rust-version '{ws_rv}' is not a valid Cargo MSRV: {err}"
            ),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_single_crate_cargo_rules(
    manifest_path: &str,
    ws_cargo: &str,
    pkg: &CratePackageObserved,
    edges: &[CrateDepObserved],
    ws_package: &WorkspacePackageFields,
    has_workspace_lints: bool,
    ws_deps: &BTreeMap<String, WorkspaceDepObserved>,
    check_enclosing_ws_inheritance: bool,
    push_issue: &mut impl FnMut(String, String),
) {
    let manifest_tok = truncate_overlap_token(manifest_path, MAX_BOUNDED_DIAG_TOKEN_BYTES);
    let ws_cargo_tok = truncate_overlap_token(ws_cargo, MAX_BOUNDED_DIAG_TOKEN_BYTES);

    for bad in &pkg.invalid_workspace_fields {
        if bad == "lints" {
            push_issue(
                manifest_path.to_string(),
                format!(
                    "{manifest_tok} [lints].workspace must be `true` with no additional lint tables or keys (Cargo rejects `workspace = false`, non-boolean, or lint overrides alongside `workspace = true`)"
                ),
            );
        } else {
            push_issue(
                manifest_path.to_string(),
                format!(
                    "{manifest_tok} [package].{bad}.workspace must be `true` (Cargo rejects `workspace = false`, non-boolean, or extra keys)"
                ),
            );
        }
    }

    if pkg.invalid_edition && !pkg.invalid_workspace_fields.iter().any(|f| f == "edition") {
        push_issue(
            manifest_path.to_string(),
            format!(
                "{manifest_tok} [package].edition must be a Rust edition string ('2015', '2018', '2021', or '2024') or `{{ workspace = true }}`"
            ),
        );
    }
    if pkg.invalid_rust_version
        && !pkg
            .invalid_workspace_fields
            .iter()
            .any(|f| f == "rust-version")
    {
        push_issue(
            manifest_path.to_string(),
            format!(
                "{manifest_tok} [package].rust-version must be a valid Cargo MSRV string (e.g. '1.89') or `{{ workspace = true }}`"
            ),
        );
    }

    if check_enclosing_ws_inheritance {
        for field in pkg.all_inherited_package_fields() {
            if !ws_package.has_field(field) {
                push_issue(
                    manifest_path.to_string(),
                    format!(
                        "{manifest_tok} inherits [package].{field}.workspace = true, but {ws_cargo_tok} [workspace.package] lacks '{field}'"
                    ),
                );
            }
        }
        if pkg.lints_workspace && !has_workspace_lints {
            push_issue(
                manifest_path.to_string(),
                format!(
                    "{manifest_tok} inherits [lints] workspace = true, but {ws_cargo_tok} lacks [workspace.lints]"
                ),
            );
        }
    }

    for invalid_target in &pkg.invalid_target_declarations {
        let tgt_tok = truncate_overlap_token(invalid_target, MAX_BOUNDED_DIAG_TOKEN_BYTES);
        push_issue(
            manifest_path.to_string(),
            format!("{manifest_tok}: {tgt_tok}"),
        );
    }
    for missing_target in &pkg.missing_explicit_targets {
        push_issue(
            manifest_path.to_string(),
            format!("{manifest_tok}: {missing_target}"),
        );
    }
    if pkg.missing_cargo_target
        && pkg.missing_explicit_targets.is_empty()
        && pkg.invalid_target_declarations.is_empty()
    {
        push_issue(
            manifest_path.to_string(),
            format!(
                "{manifest_tok}: no Cargo targets specified in manifest (add src/lib.rs, src/main.rs, or an explicit target section)"
            ),
        );
    }

    let eff_edition = effective_crate_edition(pkg, ws_package);
    let eff_rust_version = effective_crate_rust_version(pkg, ws_package);

    if let Some(ed) = eff_edition
        && !is_valid_cargo_edition(ed)
    {
        let ed_tok = truncate_overlap_token(ed, MAX_BOUNDED_DIAG_TOKEN_BYTES);
        push_issue(
            manifest_path.to_string(),
            format!(
                "{manifest_tok}: unsupported Rust edition '{ed_tok}' (Cargo supports only '2015', '2018', '2021', or '2024')"
            ),
        );
    }

    if eff_edition == Some("2024") {
        if pkg.uses_deprecated_project_section {
            push_issue(
                manifest_path.to_string(),
                format!(
                    "{manifest_tok}: `[project]` is rejected by Cargo in Edition 2024 (use `[package]`)"
                ),
            );
        }
        for dep_tbl in &pkg.deprecated_2024_dep_tables {
            let tbl_tok = truncate_overlap_token(dep_tbl, MAX_BOUNDED_DIAG_TOKEN_BYTES);
            push_issue(
                manifest_path.to_string(),
                format!(
                    "{manifest_tok}: deprecated underscored table '[{tbl_tok}]' is rejected by Cargo in Edition 2024 (use hyphenated dependency table names)"
                ),
            );
        }
        for target_field in &pkg.deprecated_2024_target_fields {
            let field_tok = truncate_overlap_token(target_field, MAX_BOUNDED_DIAG_TOKEN_BYTES);
            push_issue(
                manifest_path.to_string(),
                format!(
                    "{manifest_tok}: deprecated underscored target key '{field_tok}' is rejected by Cargo in Edition 2024"
                ),
            );
        }
        for edge in edges {
            let edge_lbl = format_dep_edge(edge);
            let edge_tok = truncate_overlap_token(&edge_lbl, MAX_BOUNDED_DIAG_TOKEN_BYTES);
            if edge.uses_underscore_default_features {
                push_issue(
                    manifest_path.to_string(),
                    format!(
                        "{manifest_tok} dependency '{edge_tok}' uses deprecated `default_features` which is rejected by Cargo in Edition 2024 (use `default-features`)"
                    ),
                );
            }
            if edge.workspace
                && let Some(ws_dep) = ws_deps.get(&edge.key)
            {
                if ws_dep.uses_underscore_default_features {
                    push_issue(
                        manifest_path.to_string(),
                        format!(
                            "{manifest_tok} dependency '{edge_tok}' inherits deprecated `default_features` from {ws_cargo_tok} [workspace.dependencies] which is rejected by Cargo in Edition 2024"
                        ),
                    );
                }
                if edge.default_features == Some(false) && ws_dep.default_features != Some(false) {
                    push_issue(
                        manifest_path.to_string(),
                        format!(
                            "{manifest_tok} dependency '{edge_tok}' sets `default-features = false` in Edition 2024 while {ws_cargo_tok} [workspace.dependencies].{} has default features enabled (Cargo rejects disabling inherited default features in Edition 2024)",
                            truncate_overlap_token(&edge.key, MAX_BOUNDED_DIAG_TOKEN_BYTES)
                        ),
                    );
                }
            }
        }
    }

    if let Some(rv) = eff_rust_version {
        if let Err(err) = Version::parse_msrv(rv) {
            push_issue(
                manifest_path.to_string(),
                format!("{manifest_tok}: invalid rust-version '{rv}': {err}"),
            );
        } else if let Some(ed) = eff_edition
            && let Some(min_rv) = edition_min_rust_version(ed)
            && !msrv_compatible(min_rv, rv).unwrap_or(false)
        {
            push_issue(
                manifest_path.to_string(),
                format!(
                    "{manifest_tok}: rust-version '{rv}' is incompatible with minimum Rust version '{min_rv}' required by edition '{ed}'"
                ),
            );
        }
    }
}

/// Validates `[workspace.package]` metadata, EVERY effective workspace member, AND EVERY
/// referenced external local path crate (against its own enclosing workspace when present) for:
/// - `[workspace.package]` and `[package]` `edition` / `rust-version` type and value validity
/// - `[package].<field>.workspace = true` inheritance across all 16 Cargo inheritable fields
/// - `[lints] workspace = true` (requiring `[workspace.lints]` and rejecting extra lint keys/tables)
/// - Target declarations (`[lib]`, `[[bin]]`, `[[example]]`, `[[test]]`, `[[bench]]`, required
///   non-empty `name`, and missing Cargo targets)
/// - Edition 2024 deprecated manifest keys (`[project]`, `dev_dependencies`, `build_dependencies`,
///   `crate_type`, `proc_macro`, `default_features`, and disabling inherited workspace
///   `default-features`)
/// - Cargo Edition / `rust-version` MSRV floors (`2024 => 1.85.0`, `2021 => 1.56.0`, `2018 => 1.31.0`)
///
/// Diagnostics are deduplicated and strictly count- and byte-bounded (`<= 4 KiB`).
/// Shared identically by `install` preview (on `proposed_wiring`) and `verify`.
pub(crate) fn validate_all_workspace_inheritance(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<(String, String)> {
    let ws_cargo = ws_cargo_manifest_path(ws_root);
    let ws_cargo_tok = truncate_overlap_token(&ws_cargo, MAX_BOUNDED_DIAG_TOKEN_BYTES);
    let mut issues: Vec<(String, String)> = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut emitted_bytes = 0usize;
    let mut omitted = 0usize;

    let mut push_bounded = |path: String, msg: String| {
        if !seen.insert((path.clone(), msg.clone())) {
            return;
        }
        if issues.len() >= MAX_BOUNDED_DIAG_ISSUES
            || emitted_bytes.saturating_add(msg.len()) > BOUNDED_DIAG_BODY_BUDGET
        {
            omitted = omitted.saturating_add(1);
            return;
        }
        emitted_bytes = emitted_bytes.saturating_add(msg.len());
        issues.push((path, msg));
    };

    validate_workspace_package_metadata(&ws_cargo, &wiring.workspace_package, &mut push_bounded);

    for (member, pkg) in &wiring.crate_packages {
        let member_manifest = member_cargo_manifest_path(ws_root, member);
        let edges = wiring
            .crate_dep_edges
            .get(member)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        validate_single_crate_cargo_rules(
            &member_manifest,
            &ws_cargo,
            pkg,
            edges,
            &wiring.workspace_package,
            wiring.has_workspace_lints,
            &wiring.workspace_dep_keys,
            true,
            &mut push_bounded,
        );
    }

    let empty_ws_pkg = WorkspacePackageFields::default();
    for (norm_dir, local) in &wiring.path_dep_crates {
        let ext_manifest = if norm_dir.is_empty() || norm_dir == "." {
            "Cargo.toml".to_string()
        } else {
            format!("{norm_dir}/Cargo.toml")
        };
        let ext_ws_cargo = local
            .enclosing_workspace_root
            .as_deref()
            .map(ws_cargo_manifest_path)
            .unwrap_or_else(|| ws_cargo.clone());
        let ws_pkg = local
            .enclosing_workspace_package
            .as_ref()
            .unwrap_or(&empty_ws_pkg);
        if let Some(enclosing_pkg) = local.enclosing_workspace_package.as_ref() {
            validate_workspace_package_metadata(&ext_ws_cargo, enclosing_pkg, &mut push_bounded);
        }
        // When `enclosing_workspace_error.is_some()`, workspace discovery failure is already
        // reported in `malformed_manifests`; still validate standalone crate rules (lints
        // overrides, targets, explicit Edition 2024 tables, and explicit edition/MSRV floors).
        let check_ws_inh = local.enclosing_workspace_error.is_none();
        validate_single_crate_cargo_rules(
            &ext_manifest,
            &ext_ws_cargo,
            &local.package,
            &local.edges,
            ws_pkg,
            local.enclosing_has_workspace_lints,
            &local.enclosing_workspace_deps,
            check_ws_inh,
            &mut push_bounded,
        );
    }

    if omitted > 0 {
        let notice = format!(
            "{ws_cargo_tok}: additional workspace inheritance/manifest rule diagnostics omitted: {omitted}"
        );
        let remaining = MAX_BOUNDED_DIAG_BYTES.saturating_sub(emitted_bytes);
        issues.push((
            ws_cargo,
            truncate_overlap_token(&notice, remaining).into_owned(),
        ));
    }

    issues
}

/// Validates that no planned directory (including every intermediate ancestor directory created
/// under `ws_root`, e.g. `crates/shared`) will match a `[workspace].members` glob (honoring
/// Cargo's exact literal-member-overrides-exclude precedence across existing AND planned literal
/// members) without receiving or already having a `Cargo.toml`.
pub(crate) fn validate_planned_workspace_glob_conflicts(
    ws_root: &str,
    planned_repo_paths: &[&str],
    planned_new_members: &[String],
    has_existing_cargo: impl Fn(&str) -> Result<bool>,
    block_id: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Result<Vec<(String, String)>> {
    if wiring.workspace_member_globs.is_empty() {
        return Ok(Vec::new());
    }
    let member_globs: Vec<CargoGlob> = wiring
        .workspace_member_globs
        .iter()
        .filter_map(|p| CargoGlob::parse(p).ok())
        .collect();
    if member_globs.is_empty() {
        return Ok(Vec::new());
    }
    let ws_prefix = if ws_root == "." {
        String::new()
    } else {
        format!("{ws_root}/")
    };
    let mut planned_dirs: BTreeSet<String> = BTreeSet::new();
    let mut planned_cargo_dirs: BTreeSet<String> = BTreeSet::new();

    for &repo_path in planned_repo_paths {
        let rel_file = if ws_prefix.is_empty() {
            if repo_path.starts_with(".hachi/") {
                continue;
            }
            repo_path.trim_start_matches("./")
        } else {
            let Some(stripped) = repo_path.strip_prefix(&ws_prefix) else {
                continue;
            };
            stripped
        };
        let segs: Vec<&str> = rel_file
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        if segs.len() < 2 {
            continue;
        }
        let dir_count = segs.len() - 1;
        for depth in 1..=dir_count {
            planned_dirs.insert(segs[..depth].join("/"));
        }
        if segs[dir_count] == "Cargo.toml" {
            planned_cargo_dirs.insert(segs[..dir_count].join("/"));
        }
    }

    let mut effective_literal_members = wiring.workspace_literal_members.clone();
    effective_literal_members.extend(planned_new_members.iter().cloned());

    let mut issues = Vec::new();
    let ws_cargo_path = ws_cargo_manifest_path(ws_root);
    for dir_rel in planned_dirs {
        if is_excluded_path_with_literals(
            &dir_rel,
            &wiring.workspace_excludes,
            &effective_literal_members,
        ) {
            continue;
        }
        let seg_refs: Vec<&str> = dir_rel.split('/').collect();
        if member_globs
            .iter()
            .any(|g| g.matches_entry(&seg_refs, true))
            && !planned_cargo_dirs.contains(&dir_rel)
            && !has_existing_cargo(&dir_rel)?
        {
            issues.push((
                ws_cargo_path.clone(),
                format!(
                    "planned directory '{dir_rel}' under '{ws_root}' matches [workspace].members glob without a Cargo.toml (which breaks Cargo); narrow [workspace].members before installing '{block_id}'"
                ),
            ));
        }
    }

    Ok(issues)
}

/// Validates that EVERY `[workspace].members` glob matches at least one raw filesystem path
/// (counted BEFORE `[workspace].exclude` or `Cargo.toml` filtering, matching Cargo semantics)
/// OR at least one planned new member path during install preview/apply.
pub(crate) fn validate_unmatched_workspace_member_globs(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
    planned_new_members: &[String],
) -> Vec<(String, String)> {
    if wiring.workspace_member_globs.is_empty() {
        return Vec::new();
    }
    let mut effective_literal_members = wiring.workspace_literal_members.clone();
    effective_literal_members.extend(planned_new_members.iter().cloned());
    let ws_cargo_path = ws_cargo_manifest_path(ws_root);
    let mut issues = Vec::new();
    for raw_glob in &wiring.workspace_member_globs {
        let Ok(glob) = CargoGlob::parse(raw_glob) else {
            continue;
        };
        let raw_hits = match wiring.workspace_member_glob_raw_hits.get(raw_glob) {
            Some(&count) => count,
            None => wiring
                .workspace_members
                .iter()
                .filter(|member| {
                    if is_excluded_path_with_literals(
                        member,
                        &wiring.workspace_excludes,
                        &effective_literal_members,
                    ) {
                        return false;
                    }
                    let segs: Vec<&str> = member
                        .split('/')
                        .filter(|s| !s.is_empty() && *s != ".")
                        .collect();
                    !segs.is_empty() && glob.matches_entry(&segs, true)
                })
                .count(),
        };
        let planned_hits = planned_new_members
            .iter()
            .filter(|member| {
                let segs: Vec<&str> = member
                    .split('/')
                    .filter(|s| !s.is_empty() && *s != ".")
                    .collect();
                !segs.is_empty() && glob.matches_entry(&segs, true)
            })
            .count();
        if raw_hits == 0 && planned_hits == 0 {
            issues.push((
                ws_cargo_path.clone(),
                format!(
                    "{ws_cargo_path} [workspace].members glob '{raw_glob}' matched zero paths (Cargo rejects unmatched member globs)"
                ),
            ));
        }
    }
    issues
}

/// Extracts all workspace-relative directory paths (including every intermediate ancestor
/// directory, e.g. `crates`, `crates/shared`, `crates/shared/observability`, ...) and file paths
/// under `ws_root` produced by `planned_repo_paths` and `planned_new_members`.
pub(crate) fn extract_planned_dirs_and_files(
    ws_root: &str,
    planned_repo_paths: &[&str],
    planned_new_members: &[String],
) -> (BTreeSet<String>, BTreeSet<String>) {
    let ws_prefix = if ws_root == "." {
        String::new()
    } else {
        format!("{ws_root}/")
    };
    let mut planned_dirs: BTreeSet<String> = BTreeSet::new();
    let mut planned_files: BTreeSet<String> = BTreeSet::new();

    for &repo_path in planned_repo_paths {
        let rel_file = if ws_prefix.is_empty() {
            if repo_path.starts_with(".hachi/") {
                continue;
            }
            repo_path.trim_start_matches("./")
        } else {
            let Some(stripped) = repo_path.strip_prefix(&ws_prefix) else {
                continue;
            };
            stripped
        };
        let segs: Vec<&str> = rel_file
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        if segs.is_empty() {
            continue;
        }
        planned_files.insert(segs.join("/"));
        if segs.len() >= 2 {
            let dir_count = segs.len() - 1;
            for depth in 1..=dir_count {
                planned_dirs.insert(segs[..depth].join("/"));
            }
        }
    }

    for member in planned_new_members {
        let segs: Vec<&str> = member
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        for depth in 1..=segs.len() {
            planned_dirs.insert(segs[..depth].join("/"));
        }
    }

    (planned_dirs, planned_files)
}

const MAX_DEFAULT_MEMBER_ISSUES: usize = 16;
const MAX_DEFAULT_MEMBER_DIAG_BYTES: usize = 4 * 1024;
const DEFAULT_MEMBER_NOTICE_RESERVE: usize = 112;
const DEFAULT_MEMBER_BODY_BUDGET: usize =
    MAX_DEFAULT_MEMBER_DIAG_BYTES - DEFAULT_MEMBER_NOTICE_RESERVE;
const MAX_DEFAULT_MEMBER_TOKEN_BYTES: usize = 128;

/// Validates `[workspace].default-members` (literals & globs) against BOTH existing and planned
/// directories/members:
/// - Every literal `default-members` entry (other than `"."` on a workspace root) and every
///   existing or planned directory matched by a `default-members` glob MUST be an effective
///   workspace member (existing, implicit path-dep, or planned — never an absent or excluded
///   non-member).
/// - Every `default-members` glob MUST match at least one existing or planned filesystem path.
/// - Diagnostics are deduplicated per non-member path and strictly count- and byte-bounded
///   (`<= 4 KiB` per workspace).
pub(crate) fn validate_workspace_default_members(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
    planned_repo_paths: &[&str],
    planned_new_members: &[String],
) -> Vec<(String, String)> {
    if wiring.workspace_default_member_literals.is_empty()
        && wiring.workspace_default_member_globs.is_empty()
    {
        return Vec::new();
    }

    let ws_cargo_path = ws_cargo_manifest_path(ws_root);
    let ws_cargo_tok = truncate_overlap_token(&ws_cargo_path, MAX_DEFAULT_MEMBER_TOKEN_BYTES);
    let ws_root_tok = truncate_overlap_token(ws_root, MAX_DEFAULT_MEMBER_TOKEN_BYTES);
    let mut effective_members: BTreeSet<&str> = BTreeSet::new();
    effective_members.insert(".");
    for m in &wiring.workspace_members {
        effective_members.insert(m.as_str());
    }
    for m in planned_new_members {
        effective_members.insert(m.as_str());
    }

    let (planned_dirs, planned_files) =
        extract_planned_dirs_and_files(ws_root, planned_repo_paths, planned_new_members);

    let parsed_member_globs: Vec<CargoGlob> = wiring
        .workspace_member_globs
        .iter()
        .filter_map(|raw| CargoGlob::parse(raw).ok())
        .collect();
    let mut effective_literal_members = wiring.workspace_literal_members.clone();
    effective_literal_members.extend(planned_new_members.iter().cloned());

    // Cargo tolerates an excluded path matched by `default-members` ONLY when that path exists
    // on disk (or is planned to be created) AND is covered by BOTH `[workspace].exclude` (not
    // overridden by a literal member) AND a `[workspace].members` glob.
    let is_tolerated_excluded = |rel: &str, is_dir: bool| -> bool {
        if !is_excluded_path_with_literals(
            rel,
            &wiring.workspace_excludes,
            &effective_literal_members,
        ) {
            return false;
        }
        let segs: Vec<&str> = rel
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        !segs.is_empty()
            && parsed_member_globs
                .iter()
                .any(|g| g.matches_entry(&segs, is_dir))
    };

    let mut issues: Vec<(String, String)> = Vec::new();
    let mut reported_non_member_dirs: BTreeSet<String> = BTreeSet::new();
    let mut reported_unmatched_globs: BTreeSet<String> = BTreeSet::new();
    let mut emitted_bytes = 0usize;
    let mut omitted = 0usize;

    let mut push_bounded = |msg: String| {
        if issues.len() >= MAX_DEFAULT_MEMBER_ISSUES
            || emitted_bytes.saturating_add(msg.len()) > DEFAULT_MEMBER_BODY_BUDGET
        {
            omitted = omitted.saturating_add(1);
            return;
        }
        emitted_bytes = emitted_bytes.saturating_add(msg.len());
        issues.push((ws_cargo_path.clone(), msg));
    };

    for lit in &wiring.workspace_default_member_literals {
        if !effective_members.contains(lit.as_str()) {
            let existing_or_planned_is_dir = wiring
                .workspace_default_member_existing_literals
                .get(lit)
                .copied()
                .or_else(|| {
                    if planned_dirs.contains(lit) {
                        Some(true)
                    } else if planned_files.contains(lit) {
                        Some(false)
                    } else {
                        None
                    }
                });
            if let Some(is_dir) = existing_or_planned_is_dir
                && is_tolerated_excluded(lit, is_dir)
            {
                continue;
            }
            if reported_non_member_dirs.insert(lit.clone()) {
                let lit_tok = truncate_overlap_token(lit, MAX_DEFAULT_MEMBER_TOKEN_BYTES);
                push_bounded(format!(
                    "{ws_cargo_tok} [workspace].default-members entry '{lit_tok}' is not a workspace member (Cargo rejects non-member default-members)"
                ));
            }
        }
    }

    for (dir_rel, first_glob) in &wiring.workspace_default_member_matched_dirs {
        if !effective_members.contains(dir_rel.as_str())
            && !is_tolerated_excluded(dir_rel, true)
            && reported_non_member_dirs.insert(dir_rel.clone())
        {
            let glob_tok = truncate_overlap_token(first_glob, MAX_DEFAULT_MEMBER_TOKEN_BYTES);
            let dir_tok = truncate_overlap_token(dir_rel, MAX_DEFAULT_MEMBER_TOKEN_BYTES);
            push_bounded(format!(
                "{ws_cargo_tok} [workspace].default-members glob '{glob_tok}' matched '{dir_tok}' which is not a workspace member (Cargo rejects non-member default-members)"
            ));
        }
    }
    if wiring.workspace_default_member_matched_dirs_overflow > 0 {
        push_bounded(format!(
            "{ws_cargo_tok} [workspace].default-members glob expansion exceeded directory recording limit ({} additional matched directories omitted)",
            wiring.workspace_default_member_matched_dirs_overflow
        ));
    }

    let parsed_globs: Vec<(&str, CargoGlob)> = wiring
        .workspace_default_member_globs
        .iter()
        .filter_map(|raw| CargoGlob::parse(raw).ok().map(|g| (raw.as_str(), g)))
        .collect();

    let mut planned_hits_by_glob = vec![0usize; parsed_globs.len()];
    for dir_rel in &planned_dirs {
        let segs: Vec<&str> = dir_rel.split('/').collect();
        let mut first_matching_glob: Option<&str> = None;
        for (idx, (raw_glob, glob)) in parsed_globs.iter().enumerate() {
            if glob.matches_entry(&segs, true) {
                planned_hits_by_glob[idx] += 1;
                if first_matching_glob.is_none() {
                    first_matching_glob = Some(*raw_glob);
                }
            }
        }
        if let Some(raw_glob) = first_matching_glob
            && !effective_members.contains(dir_rel.as_str())
            && !is_tolerated_excluded(dir_rel, true)
            && reported_non_member_dirs.insert(dir_rel.clone())
        {
            let glob_tok = truncate_overlap_token(raw_glob, MAX_DEFAULT_MEMBER_TOKEN_BYTES);
            let dir_tok = truncate_overlap_token(dir_rel, MAX_DEFAULT_MEMBER_TOKEN_BYTES);
            push_bounded(format!(
                "planned directory '{dir_tok}' under '{ws_root_tok}' matches [workspace].default-members glob '{glob_tok}' but is not a workspace member (which breaks Cargo)"
            ));
        }
    }
    for file_rel in &planned_files {
        let segs: Vec<&str> = file_rel.split('/').collect();
        for (idx, (_, glob)) in parsed_globs.iter().enumerate() {
            if glob.matches_entry(&segs, false) {
                planned_hits_by_glob[idx] += 1;
            }
        }
    }

    for (idx, &(raw_glob, _)) in parsed_globs.iter().enumerate() {
        let existing_raw_hits = wiring
            .workspace_default_member_glob_raw_hits
            .get(raw_glob)
            .copied()
            .unwrap_or(0);
        if existing_raw_hits == 0
            && planned_hits_by_glob[idx] == 0
            && reported_unmatched_globs.insert(raw_glob.to_string())
        {
            let glob_tok = truncate_overlap_token(raw_glob, MAX_DEFAULT_MEMBER_TOKEN_BYTES);
            push_bounded(format!(
                "{ws_cargo_tok} [workspace].default-members glob '{glob_tok}' matched zero paths (Cargo rejects unmatched default-members globs)"
            ));
        }
    }

    if omitted > 0 {
        let notice = format!(
            "{ws_cargo_tok}: additional [workspace].default-members diagnostics omitted: {omitted}"
        );
        let remaining = MAX_DEFAULT_MEMBER_DIAG_BYTES.saturating_sub(emitted_bytes);
        issues.push((
            ws_cargo_path,
            truncate_overlap_token(&notice, remaining).into_owned(),
        ));
    }

    issues
}

/// Validates that NO planned or managed directory/crate under independent child `ws_root` would
/// be matched/captured by any enclosing ancestor `[workspace]`'s `[workspace].members` or
/// `[workspace].default-members` globs or literals (honoring ancestor `[workspace].exclude` and
/// literal-member-overrides-exclude precedence), AND fails closed when an unexcluded enclosing
/// ancestor workspace contains unsupported/unparsed patterns (e.g. `..`) or symlink aliases into
/// `ws_root`. Diagnostics are strictly deduplicated and count-/byte-bounded (`<= 4 KiB`).
pub(crate) fn validate_enclosing_ancestor_workspace_captures(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
    candidate_dirs_in_ws: &BTreeSet<String>,
    block_id: &str,
) -> Vec<(String, String)> {
    validate_enclosing_ancestor_workspace_captures_scoped(
        ws_root,
        wiring,
        candidate_dirs_in_ws,
        block_id,
        true,
    )
}

/// Validates workspace-root-level enclosing ancestor conflicts (unparsed patterns + symlink
/// aliases) optionally gated by `include_workspace_level` (so `verify` emits full workspace-level
/// ancestor diagnostics ONCE per physical workspace root while still checking every row's managed
/// directories within a strict `<= 4 KiB` budget).
pub(crate) fn validate_enclosing_ancestor_workspace_captures_scoped(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
    candidate_dirs_in_ws: &BTreeSet<String>,
    block_id: &str,
    include_workspace_level: bool,
) -> Vec<(String, String)> {
    if wiring.ancestor_workspaces.is_empty() {
        return Vec::new();
    }

    let ws_root_tok = truncate_overlap_token(ws_root, MAX_BOUNDED_DIAG_TOKEN_BYTES);
    let mut issues: Vec<(String, String)> = Vec::new();
    let mut reported: BTreeSet<(String, String, &'static str)> = BTreeSet::new();
    let mut emitted_bytes = 0usize;
    let mut omitted = 0usize;
    let mut upstream_omitted = 0usize;

    let mut push_bounded = |path: String, msg: String| {
        if issues.len() >= MAX_BOUNDED_DIAG_ISSUES
            || emitted_bytes.saturating_add(msg.len()) > BOUNDED_DIAG_BODY_BUDGET
        {
            omitted = omitted.saturating_add(1);
            return;
        }
        emitted_bytes = emitted_bytes.saturating_add(msg.len());
        issues.push((path, msg));
    };

    for anc in &wiring.ancestor_workspaces {
        let anc_cargo = ws_cargo_manifest_path(&anc.ancestor_root);
        let anc_cargo_tok = truncate_overlap_token(&anc_cargo, MAX_BOUNDED_DIAG_TOKEN_BYTES);
        let anc_root_tok = truncate_overlap_token(&anc.ancestor_root, MAX_BOUNDED_DIAG_TOKEN_BYTES);
        let child_rel_tok =
            truncate_overlap_token(&anc.child_rel_in_ancestor, MAX_BOUNDED_DIAG_TOKEN_BYTES);
        let child_excluded_in_anc = is_excluded_path_with_literals(
            &anc.child_rel_in_ancestor,
            &anc.excludes,
            &anc.literal_members,
        );

        if include_workspace_level {
            if !child_excluded_in_anc {
                for pat in &anc.unparsed_member_patterns {
                    let pat_tok = truncate_overlap_token(pat, MAX_BOUNDED_DIAG_TOKEN_BYTES);
                    if reported.insert((
                        anc.ancestor_root.clone(),
                        pat_tok.clone().into_owned(),
                        "unparsed-members",
                    )) {
                        push_bounded(
                            anc_cargo.clone(),
                            format!(
                                "{anc_cargo_tok}: unexcluded enclosing ancestor workspace '{anc_root_tok}' contains unsupported [workspace].members pattern '{pat_tok}' (exclude '{child_rel_tok}' in '{anc_cargo_tok}' before installing '{block_id}')"
                            ),
                        );
                    }
                }
                upstream_omitted =
                    upstream_omitted.saturating_add(anc.unparsed_member_patterns_omitted);
                for pat in &anc.unparsed_default_member_patterns {
                    let pat_tok = truncate_overlap_token(pat, MAX_BOUNDED_DIAG_TOKEN_BYTES);
                    if reported.insert((
                        anc.ancestor_root.clone(),
                        pat_tok.clone().into_owned(),
                        "unparsed-default-members",
                    )) {
                        push_bounded(
                            anc_cargo.clone(),
                            format!(
                                "{anc_cargo_tok}: unexcluded enclosing ancestor workspace '{anc_root_tok}' contains unsupported [workspace].default-members pattern '{pat_tok}' (exclude '{child_rel_tok}' in '{anc_cargo_tok}' before installing '{block_id}')"
                            ),
                        );
                    }
                }
                upstream_omitted =
                    upstream_omitted.saturating_add(anc.unparsed_default_member_patterns_omitted);
            }

            for sym_conflict in &anc.symlink_alias_conflicts {
                let sym_tok = truncate_overlap_token(sym_conflict, MAX_BOUNDED_DIAG_TOKEN_BYTES);
                if reported.insert((
                    anc.ancestor_root.clone(),
                    sym_tok.clone().into_owned(),
                    "symlink-alias",
                )) {
                    push_bounded(
                        anc_cargo.clone(),
                        format!(
                            "{anc_cargo_tok}: enclosing ancestor workspace '{anc_root_tok}' {sym_tok} (exclude the symlink path in '{anc_cargo_tok}' before installing '{block_id}')"
                        ),
                    );
                }
            }
        }

        if candidate_dirs_in_ws.is_empty() {
            continue;
        }

        let anc_member_globs: Vec<CargoGlob> = anc
            .member_globs
            .iter()
            .filter_map(|p| CargoGlob::parse(p).ok())
            .collect();
        let anc_default_globs: Vec<CargoGlob> = anc
            .default_member_globs
            .iter()
            .filter_map(|p| CargoGlob::parse(p).ok())
            .collect();

        for dir_in_ws in candidate_dirs_in_ws {
            if dir_in_ws.is_empty() || dir_in_ws == "." {
                continue;
            }
            let rel_in_anc = format!("{}/{dir_in_ws}", anc.child_rel_in_ancestor);
            let rel_in_anc_tok = truncate_overlap_token(&rel_in_anc, MAX_BOUNDED_DIAG_TOKEN_BYTES);
            let seg_refs: Vec<&str> = rel_in_anc.split('/').collect();
            let excluded_in_anc =
                is_excluded_path_with_literals(&rel_in_anc, &anc.excludes, &anc.literal_members);
            let matches_member_literal = anc.literal_members.iter().any(|m| m == &rel_in_anc);
            let matches_member_glob = anc_member_globs
                .iter()
                .any(|g| g.matches_entry(&seg_refs, true));

            if (matches_member_literal || (!excluded_in_anc && matches_member_glob))
                && reported.insert((anc.ancestor_root.clone(), rel_in_anc.clone(), "members"))
            {
                push_bounded(
                    anc_cargo.clone(),
                    format!(
                        "{anc_cargo_tok}: enclosing ancestor workspace '{anc_root_tok}' [workspace].members would capture '{rel_in_anc_tok}' inside independent child workspace '{ws_root_tok}' (exclude '{child_rel_tok}' in '{anc_cargo_tok}' before installing '{block_id}')"
                    ),
                );
            }

            let matches_default_literal =
                anc.default_member_literals.iter().any(|m| m == &rel_in_anc);
            let matches_default_glob = anc_default_globs
                .iter()
                .any(|g| g.matches_entry(&seg_refs, true));
            if (matches_default_literal || matches_default_glob)
                && !(excluded_in_anc && matches_member_glob)
                && reported.insert((
                    anc.ancestor_root.clone(),
                    rel_in_anc.clone(),
                    "default-members",
                ))
            {
                push_bounded(
                    anc_cargo.clone(),
                    format!(
                        "{anc_cargo_tok}: enclosing ancestor workspace '{anc_root_tok}' [workspace].default-members would capture '{rel_in_anc_tok}' inside independent child workspace '{ws_root_tok}' (which breaks parent Cargo metadata for '{block_id}')"
                    ),
                );
            }
        }
    }

    let total_omitted = omitted.saturating_add(upstream_omitted);
    if total_omitted > 0 {
        let notice = format!(
            "{ws_root_tok}: additional enclosing ancestor workspace diagnostics omitted: {total_omitted}"
        );
        let remaining = MAX_BOUNDED_DIAG_BYTES.saturating_sub(emitted_bytes);
        let fallback_path = wiring
            .ancestor_workspaces
            .first()
            .map(|a| ws_cargo_manifest_path(&a.ancestor_root))
            .unwrap_or_else(|| ws_cargo_manifest_path(ws_root));
        issues.push((
            fallback_path,
            truncate_overlap_token(&notice, remaining).into_owned(),
        ));
    }

    issues
}

/// Validates that every `workspace = true` dependency declared across all effective workspace
/// members AND referenced external local path crates (normal, build, dev, and `[target.<cfg>.*]`)
/// resolves to an existing entry in the crate's enclosing `[workspace.dependencies]`, and rejects
/// invalid `workspace = false` / non-boolean values (exact Cargo parity). Diagnostics are
/// deduplicated and strictly count-/byte-bounded (`<= 4 KiB`).
pub(crate) fn validate_missing_workspace_dependencies(
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<(String, String)> {
    let ws_cargo = ws_cargo_manifest_path(ws_root);
    let ws_cargo_tok = truncate_overlap_token(&ws_cargo, MAX_BOUNDED_DIAG_TOKEN_BYTES);
    let mut issues: Vec<(String, String)> = Vec::new();
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    let mut emitted_bytes = 0usize;
    let mut omitted = 0usize;

    let mut push_bounded = |path: String, msg: String| {
        if !seen.insert((path.clone(), msg.clone())) {
            return;
        }
        if issues.len() >= MAX_BOUNDED_DIAG_ISSUES
            || emitted_bytes.saturating_add(msg.len()) > BOUNDED_DIAG_BODY_BUDGET
        {
            omitted = omitted.saturating_add(1);
            return;
        }
        emitted_bytes = emitted_bytes.saturating_add(msg.len());
        issues.push((path, msg));
    };

    for (member, edges) in &wiring.crate_dep_edges {
        let member_manifest = member_cargo_manifest_path(ws_root, member);
        let manifest_tok = truncate_overlap_token(&member_manifest, MAX_BOUNDED_DIAG_TOKEN_BYTES);
        for edge in edges {
            let dep_lbl = format_dep_edge(edge);
            let dep_tok = truncate_overlap_token(&dep_lbl, MAX_BOUNDED_DIAG_TOKEN_BYTES);
            if edge.invalid_keys.iter().any(|k| k == "workspace") {
                push_bounded(
                    member_manifest.clone(),
                    format!(
                        "{manifest_tok} dependency '{dep_tok}' has invalid `workspace` flag (Cargo requires `workspace = true`)"
                    ),
                );
            } else if edge.workspace && !wiring.workspace_dep_keys.contains_key(&edge.key) {
                let key_tok = truncate_overlap_token(&edge.key, MAX_BOUNDED_DIAG_TOKEN_BYTES);
                push_bounded(
                    member_manifest.clone(),
                    format!(
                        "{manifest_tok} dependency '{dep_tok}' inherits `workspace = true`, but '{key_tok}' is not defined in {ws_cargo_tok} [workspace.dependencies]"
                    ),
                );
            }
        }
    }

    for (norm_dir, local) in &wiring.path_dep_crates {
        let ext_manifest = if norm_dir.is_empty() || norm_dir == "." {
            "Cargo.toml".to_string()
        } else {
            format!("{norm_dir}/Cargo.toml")
        };
        let manifest_tok = truncate_overlap_token(&ext_manifest, MAX_BOUNDED_DIAG_TOKEN_BYTES);
        let ext_ws_cargo_opt = local
            .enclosing_workspace_root
            .as_deref()
            .map(ws_cargo_manifest_path);
        for edge in &local.edges {
            let dep_lbl = format_dep_edge(edge);
            let dep_tok = truncate_overlap_token(&dep_lbl, MAX_BOUNDED_DIAG_TOKEN_BYTES);
            if edge.invalid_keys.iter().any(|k| k == "workspace") {
                push_bounded(
                    ext_manifest.clone(),
                    format!(
                        "{manifest_tok} dependency '{dep_tok}' has invalid `workspace` flag (Cargo requires `workspace = true`)"
                    ),
                );
            } else if edge.workspace
                && let Some(ext_ws_cargo) = ext_ws_cargo_opt.as_deref()
                && !local.enclosing_workspace_deps.contains_key(&edge.key)
            {
                let key_tok = truncate_overlap_token(&edge.key, MAX_BOUNDED_DIAG_TOKEN_BYTES);
                let ext_ws_tok = truncate_overlap_token(ext_ws_cargo, MAX_BOUNDED_DIAG_TOKEN_BYTES);
                push_bounded(
                    ext_manifest.clone(),
                    format!(
                        "{manifest_tok} dependency '{dep_tok}' inherits `workspace = true`, but '{key_tok}' is not defined in {ext_ws_tok} [workspace.dependencies]"
                    ),
                );
            }
        }
    }

    if omitted > 0 {
        let notice = format!(
            "{ws_cargo_tok}: additional missing inherited workspace dependency diagnostics omitted: {omitted}"
        );
        let remaining = MAX_BOUNDED_DIAG_BYTES.saturating_sub(emitted_bytes);
        issues.push((
            ws_cargo,
            truncate_overlap_token(&notice, remaining).into_owned(),
        ));
    }

    issues
}

/// Validates that when a block reuses canonical `shared-kernel-domain`, the workspace does NOT
/// also declare a duplicate local domain member or `[workspace.dependencies]` entry for
/// `shared-<slot>-domain`. Shared identically by `install` preflight and `verify`.
pub(crate) fn validate_kernel_reuse_no_duplicate_local_domain(
    ws_root: &str,
    domain_member: &str,
    domain_pkg: &str,
    block_id: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<(String, String)> {
    let mut issues = Vec::new();
    let ws_cargo = ws_cargo_manifest_path(ws_root);
    let domain_pkg_norm = domain_pkg.replace('_', "-");
    let has_member = wiring.workspace_members.iter().any(|m| m == domain_member);
    let has_ws_dep = wiring.workspace_dep_keys.iter().any(|(k, obs)| {
        k.replace('_', "-") == domain_pkg_norm
            || obs
                .package_alias
                .as_deref()
                .is_some_and(|a| a.replace('_', "-") == domain_pkg_norm)
    });
    if has_member || has_ws_dep {
        issues.push((
            ws_cargo.clone(),
            format!(
                "{ws_cargo} declares duplicate local domain crate '{domain_pkg}' (member '{domain_member}' or [workspace.dependencies].{domain_pkg}) while '{block_id}' reuses shared-kernel-domain"
            ),
        ));
    }
    issues
}

/// Validates that when a block is installed or verified in `copy` mode, neither
/// `[workspace.dependencies]` nor the owning crate retains a stale external pin/edge to the
/// block's reference package (e.g. `hachi-clock`). Shared identically by `install` preflight
/// and `verify`.
pub(crate) fn validate_copy_mode_no_stale_external_pin(
    ws_root: &str,
    owner_path: &str,
    ref_pkg: &str,
    block_id: &str,
    wiring: &WorkspaceWiringSnapshot,
) -> Vec<(String, String)> {
    let mut issues = Vec::new();
    let ws_cargo = ws_cargo_manifest_path(ws_root);
    let owner_cargo = member_cargo_manifest_path(ws_root, owner_path);
    let ref_pkg_norm = ref_pkg.replace('_', "-");

    for (key, obs) in &wiring.workspace_dep_keys {
        if key.replace('_', "-") == ref_pkg_norm
            || obs
                .package_alias
                .as_deref()
                .is_some_and(|a| a.replace('_', "-") == ref_pkg_norm)
        {
            issues.push((
                ws_cargo.clone(),
                format!(
                    "{ws_cargo} [workspace.dependencies] contains stale external dependency '{key}' for '{ref_pkg}' while block '{block_id}' uses copy mode"
                ),
            ));
        }
    }

    if let Some(owner_edges) = wiring.crate_dep_edges.get(owner_path) {
        for edge in owner_edges {
            if edge.key.replace('_', "-") == ref_pkg_norm
                || (!edge.workspace
                    && edge
                        .package_alias
                        .as_deref()
                        .is_some_and(|a| a.replace('_', "-") == ref_pkg_norm))
                || resolve_edge_crate_name(edge, wiring) == ref_pkg_norm
            {
                issues.push((
                    owner_cargo.clone(),
                    format!(
                        "{owner_cargo} still depends on external package '{ref_pkg}' via '{}' while block '{block_id}' uses copy mode",
                        format_dep_edge(edge)
                    ),
                ));
            }
        }
    }

    issues
}

/// Pre-normalized logical repo-relative path paired with its symlink/case-aware physical
/// filesystem identity (computed ONCE per lock entry so pairwise overlap checks compare
/// borrowed `&str` slices without re-normalizing).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct OwnedPathEntry {
    pub normalized: String,
    pub physical: Option<PhysicalPathKey>,
}

/// Pre-normalized crate directories and file paths owned by one lock entry (resolved once).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct LockOwnership {
    pub crates: Vec<OwnedPathEntry>,
    pub files: Vec<OwnedPathEntry>,
    pub file_norm_set: BTreeSet<String>,
    pub file_phys_path_set: BTreeSet<String>,
    pub file_id_set: BTreeSet<(u64, u64)>,
}

impl LockOwnership {
    pub(crate) fn from_raw_with_workspace(
        crates: &BTreeSet<String>,
        files: &BTreeSet<String>,
        workspace: &impl WorkspaceStore,
    ) -> Result<Self> {
        let mut crate_entries = BTreeSet::new();
        for c in crates {
            let normalized = normalize_repo_rel_path(c);
            let physical = Some(workspace.resolve_physical_path_key(&normalized)?);
            crate_entries.insert(OwnedPathEntry {
                normalized,
                physical,
            });
        }
        let mut file_entries = BTreeSet::new();
        let mut file_norm_set = BTreeSet::new();
        let mut file_phys_path_set = BTreeSet::new();
        let mut file_id_set = BTreeSet::new();
        for f in files {
            let normalized = normalize_repo_rel_path(f);
            let physical = workspace.resolve_physical_path_key(&normalized)?;
            file_norm_set.insert(normalized.clone());
            file_phys_path_set.insert(physical.canonical_path.clone());
            if let Some(id) = physical.file_id {
                file_id_set.insert(id);
            }
            file_entries.insert(OwnedPathEntry {
                normalized,
                physical: Some(physical),
            });
        }
        Ok(Self {
            crates: crate_entries.into_iter().collect(),
            files: file_entries.into_iter().collect(),
            file_norm_set,
            file_phys_path_set,
            file_id_set,
        })
    }

    pub(crate) fn contains_overlapping_file(&self, candidate: &OwnedPathEntry) -> bool {
        if self.file_norm_set.contains(&candidate.normalized) {
            return true;
        }
        if let Some(phys) = &candidate.physical {
            if self.file_phys_path_set.contains(&phys.canonical_path) {
                return true;
            }
            if let Some(id) = phys.file_id
                && self.file_id_set.contains(&id)
            {
                return true;
            }
        }
        false
    }
}

fn crate_entries_overlap(a: &OwnedPathEntry, b: &OwnedPathEntry) -> bool {
    if managed_crate_paths_overlap_normalized(&a.normalized, &b.normalized) {
        return true;
    }
    if let (Some(pa), Some(pb)) = (&a.physical, &b.physical)
        && (managed_crate_paths_overlap_normalized(&pa.canonical_path, &pb.canonical_path)
            || (pa.file_id.is_some() && pa.file_id == pb.file_id))
    {
        return true;
    }
    false
}

/// Detects ANY logical OR physical filesystem intersection (including case-insensitive aliases,
/// symlinks, and hardlinks) of managed crate directories or managed file paths between
/// `current_key` and any OTHER lock entry (`other_key != current_key`) BEFORE writes.
pub(crate) fn validate_managed_path_overlaps_for_install(
    current_key: &str,
    planned: &LockOwnership,
    existing_by_key: &BTreeMap<String, LockOwnership>,
) -> Vec<(String, String)> {
    let mut issues = Vec::new();
    let mut reported: BTreeSet<(String, String)> = BTreeSet::new();

    for (other_key, other) in existing_by_key {
        if other_key == current_key {
            continue;
        }
        for planned_crate in &planned.crates {
            for other_crate in &other.crates {
                if crate_entries_overlap(planned_crate, other_crate)
                    && reported.insert((planned_crate.normalized.clone(), other_key.clone()))
                {
                    issues.push((
                        planned_crate.normalized.clone(),
                        format!(
                            "managed path overlap: '{current_key}' would write managed crate '{}' which overlaps existing lock entry '{other_key}' (crate '{}'); use a distinct workspace_root or remove '{other_key}' first",
                            planned_crate.normalized, other_crate.normalized
                        ),
                    ));
                }
            }
        }
        for planned_file in &planned.files {
            if other.contains_overlapping_file(planned_file)
                && reported.insert((planned_file.normalized.clone(), other_key.clone()))
            {
                issues.push((
                    planned_file.normalized.clone(),
                    format!(
                        "managed path overlap: '{current_key}' would overwrite managed file '{}' already owned by lock entry '{other_key}'",
                        planned_file.normalized
                    ),
                ));
            }
        }
    }

    issues
}

const MAX_OVERLAP_DETAILED_PER_KEY: usize = 4;
const MAX_OVERLAP_TOTAL_BYTES: usize = 24 * 1024;
const MAX_OVERLAP_DETAILED_BYTES: usize = 16 * 1024;
const MAX_OVERLAP_TOKEN_BYTES: usize = 64;
const OVERLAP_GLOBAL_NOTICE_RESERVE: usize = 128;
const SHORT_OVERLAP_SUMMARY: &str = "managed path overlap (omitted)";

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum SharedFileIdentity<'a> {
    Inode((u64, u64)),
    CanonicalPath(&'a str),
    NormalizedPath(&'a str),
}

/// Result of cross-lock managed-path overlap validation during `verify`.
///
/// `failed_keys` tracks EVERY colliding lock entry independently of rendered diagnostic text
/// so `issues_by_key` stays strictly within the hard `24 KiB` aggregate byte cap even when
/// hundreds or thousands of lock keys collide.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct LockOverlapResult {
    pub failed_keys: BTreeSet<String>,
    pub issues_by_key: BTreeMap<String, Vec<String>>,
    pub omitted_failed_keys: usize,
}

fn truncate_overlap_token(token: &str, max_bytes: usize) -> Cow<'_, str> {
    if token.len() <= max_bytes {
        return Cow::Borrowed(token);
    }
    if max_bytes <= 3 {
        let mut end = max_bytes;
        while end > 0 && !token.is_char_boundary(end) {
            end -= 1;
        }
        return Cow::Borrowed(&token[..end]);
    }
    let mut end = max_bytes - 3;
    while end > 0 && !token.is_char_boundary(end) {
        end -= 1;
    }
    Cow::Owned(format!("{}...", &token[..end]))
}

/// Detects ANY logical OR physical filesystem intersection of managed crate directories or
/// managed file paths across DIFFERENT lock keys during `verify`, streaming directly over
/// borrowed pre-normalized slices (never staging O(M*N) pair `Vec`/`BTreeSet` buffers or
/// per-omission key `String` clones), truncating oversize key/path tokens, and enforcing a
/// strict hard aggregate byte cap (`<= MAX_OVERLAP_TOTAL_BYTES`) completely independent of
/// `failed_keys` so EVERY colliding lock entry is still marked failed.
pub(crate) fn validate_lock_managed_path_overlaps(
    entries: &BTreeMap<String, LockOwnership>,
) -> LockOverlapResult {
    let mut failed_keys_ref: BTreeSet<&str> = BTreeSet::new();
    let mut issues_by_key_ref: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut omitted_by_key: BTreeMap<&str, usize> = BTreeMap::new();
    let mut total_emitted_bytes = 0usize;
    let keys: Vec<&str> = entries.keys().map(String::as_str).collect();

    let summary_budget = MAX_OVERLAP_TOTAL_BYTES.saturating_sub(OVERLAP_GLOBAL_NOTICE_RESERVE);
    // Reserve detailed budget up to `MAX_OVERLAP_DETAILED_BYTES` (16 KiB) without penalizing
    // non-colliding lock rows; the remaining 8 KiB accommodates per-key summaries and a global
    // truncation notice while keeping total bytes strictly `<= MAX_OVERLAP_TOTAL_BYTES`.
    let detailed_budget = MAX_OVERLAP_DETAILED_BYTES.min(summary_budget);

    let can_emit = |key: &str, map: &BTreeMap<&str, Vec<String>>, used_bytes: usize| -> bool {
        used_bytes < detailed_budget
            && map.get(key).map_or(0, Vec::len) < MAX_OVERLAP_DETAILED_PER_KEY
    };

    for i in 0..keys.len() {
        let key_a = keys[i];
        let own_a = &entries[key_a];
        let tok_a = truncate_overlap_token(key_a, MAX_OVERLAP_TOKEN_BYTES);
        for &key_b in keys.iter().skip(i + 1) {
            let own_b = &entries[key_b];
            let mut tok_b: Option<Cow<'_, str>> = None;

            // Stream crate directory overlaps directly over borrowed slices (zero pair Vec/Set,
            // zero per-omission key String clones).
            for ca in &own_a.crates {
                for cb in &own_b.crates {
                    if !crate_entries_overlap(ca, cb) {
                        continue;
                    }
                    failed_keys_ref.insert(key_a);
                    failed_keys_ref.insert(key_b);
                    let emit_a = can_emit(key_a, &issues_by_key_ref, total_emitted_bytes);
                    let emit_b = can_emit(key_b, &issues_by_key_ref, total_emitted_bytes);
                    if !emit_a && !emit_b {
                        *omitted_by_key.entry(key_a).or_default() += 1;
                        *omitted_by_key.entry(key_b).or_default() += 1;
                        continue;
                    }
                    let tb: &str = tok_b.get_or_insert_with(|| {
                        truncate_overlap_token(key_b, MAX_OVERLAP_TOKEN_BYTES)
                    });
                    let ca_tok = truncate_overlap_token(&ca.normalized, MAX_OVERLAP_TOKEN_BYTES);
                    let cb_tok = truncate_overlap_token(&cb.normalized, MAX_OVERLAP_TOKEN_BYTES);
                    let est_len = if ca.normalized == cb.normalized {
                        78 + tok_a.len() + tb.len() + ca_tok.len()
                    } else {
                        92 + tok_a.len() + tb.len() + ca_tok.len() + cb_tok.len()
                    };
                    if total_emitted_bytes.saturating_add(est_len) > detailed_budget {
                        *omitted_by_key.entry(key_a).or_default() += 1;
                        *omitted_by_key.entry(key_b).or_default() += 1;
                        continue;
                    }
                    let msg = if ca.normalized == cb.normalized {
                        format!(
                            "managed path overlap: lock entries '{tok_a}' and '{tb}' both claim managed crate path '{ca_tok}'"
                        )
                    } else {
                        format!(
                            "managed path overlap: lock entries '{tok_a}' ('{ca_tok}') and '{tb}' ('{cb_tok}') claim overlapping managed crate paths"
                        )
                    };
                    let can_fit_a =
                        emit_a && total_emitted_bytes.saturating_add(msg.len()) <= detailed_budget;
                    let can_fit_b = emit_b
                        && total_emitted_bytes.saturating_add(if can_fit_a {
                            msg.len() * 2
                        } else {
                            msg.len()
                        }) <= detailed_budget;
                    if can_fit_a && can_fit_b {
                        total_emitted_bytes = total_emitted_bytes.saturating_add(msg.len() * 2);
                        issues_by_key_ref
                            .entry(key_a)
                            .or_default()
                            .push(msg.clone());
                        issues_by_key_ref.entry(key_b).or_default().push(msg);
                    } else if can_fit_a {
                        total_emitted_bytes = total_emitted_bytes.saturating_add(msg.len());
                        issues_by_key_ref.entry(key_a).or_default().push(msg);
                        *omitted_by_key.entry(key_b).or_default() += 1;
                    } else if can_fit_b {
                        total_emitted_bytes = total_emitted_bytes.saturating_add(msg.len());
                        issues_by_key_ref.entry(key_b).or_default().push(msg);
                        *omitted_by_key.entry(key_a).or_default() += 1;
                    } else {
                        *omitted_by_key.entry(key_a).or_default() += 1;
                        *omitted_by_key.entry(key_b).or_default() += 1;
                    }
                }
            }

            // Stream managed file overlaps using a zero-BTreeSet fast-path whenever neither
            // side can fit a detailed preview within the remaining byte budget (including
            // `remaining < 88`), and symmetric distinct shared-file identities otherwise.
            if own_a.files.is_empty() || own_b.files.is_empty() {
                continue;
            }
            let emit_a = can_emit(key_a, &issues_by_key_ref, total_emitted_bytes);
            let emit_b = can_emit(key_b, &issues_by_key_ref, total_emitted_bytes);
            let remaining = detailed_budget.saturating_sub(total_emitted_bytes);
            let cannot_fit_detailed = if (!emit_a && !emit_b) || remaining < 88 + tok_a.len() {
                true
            } else {
                let tb: &str = tok_b
                    .get_or_insert_with(|| truncate_overlap_token(key_b, MAX_OVERLAP_TOKEN_BYTES));
                remaining < 88 + tok_a.len() + tb.len()
            };
            if cannot_fit_detailed {
                if own_a
                    .files
                    .iter()
                    .any(|fa| own_b.contains_overlapping_file(fa))
                {
                    failed_keys_ref.insert(key_a);
                    failed_keys_ref.insert(key_b);
                    *omitted_by_key.entry(key_a).or_default() += 1;
                    *omitted_by_key.entry(key_b).or_default() += 1;
                }
                continue;
            }

            let mut shared_file_ids: BTreeSet<SharedFileIdentity<'_>> = BTreeSet::new();
            let mut file_preview: [&str; 3] = [""; 3];
            let mut preview_len = 0usize;
            for fa in &own_a.files {
                let shared_id = if let Some(phys) = &fa.physical
                    && let Some(id) = phys.file_id
                    && own_b.file_id_set.contains(&id)
                {
                    Some(SharedFileIdentity::Inode(id))
                } else if let Some(phys) = &fa.physical
                    && own_b.file_phys_path_set.contains(&phys.canonical_path)
                {
                    Some(SharedFileIdentity::CanonicalPath(
                        phys.canonical_path.as_str(),
                    ))
                } else if own_b.file_norm_set.contains(&fa.normalized) {
                    Some(SharedFileIdentity::NormalizedPath(fa.normalized.as_str()))
                } else {
                    None
                };
                if let Some(id) = shared_id
                    && shared_file_ids.insert(id)
                    && preview_len < file_preview.len()
                {
                    file_preview[preview_len] = fa.normalized.as_str();
                    preview_len += 1;
                }
            }
            let file_overlap_count = shared_file_ids.len();
            if file_overlap_count > 0 {
                failed_keys_ref.insert(key_a);
                failed_keys_ref.insert(key_b);
                let tb: &str = tok_b
                    .get_or_insert_with(|| truncate_overlap_token(key_b, MAX_OVERLAP_TOKEN_BYTES));
                let shown = file_overlap_count.min(file_preview.len());
                let preview_toks: Vec<Cow<'_, str>> = file_preview[..shown]
                    .iter()
                    .map(|p| truncate_overlap_token(p, MAX_OVERLAP_TOKEN_BYTES))
                    .collect();
                let preview_bytes: usize = preview_toks.iter().map(|t| t.len() + 2).sum();
                let est_len = 88 + tok_a.len() + tb.len() + preview_bytes;
                if total_emitted_bytes.saturating_add(est_len) > detailed_budget {
                    *omitted_by_key.entry(key_a).or_default() += 1;
                    *omitted_by_key.entry(key_b).or_default() += 1;
                    continue;
                }
                let extra = file_overlap_count.saturating_sub(shown);
                let suffix = if extra > 0 {
                    format!(" (+{extra} more)")
                } else {
                    String::new()
                };
                let preview_joined: String = preview_toks
                    .iter()
                    .map(Cow::as_ref)
                    .collect::<Vec<_>>()
                    .join(", ");
                let msg = format!(
                    "managed path overlap: lock entries '{tok_a}' and '{tb}' both own {file_overlap_count} managed file(s): [{preview_joined}]{suffix}"
                );
                if emit_a && total_emitted_bytes.saturating_add(msg.len()) <= detailed_budget {
                    total_emitted_bytes = total_emitted_bytes.saturating_add(msg.len());
                    issues_by_key_ref
                        .entry(key_a)
                        .or_default()
                        .push(msg.clone());
                } else {
                    *omitted_by_key.entry(key_a).or_default() += 1;
                }
                if emit_b && total_emitted_bytes.saturating_add(msg.len()) <= detailed_budget {
                    total_emitted_bytes = total_emitted_bytes.saturating_add(msg.len());
                    issues_by_key_ref.entry(key_b).or_default().push(msg);
                } else {
                    *omitted_by_key.entry(key_b).or_default() += 1;
                }
            }
        }
    }

    // Emit bounded summaries strictly within `summary_budget`, never exceeding
    // `MAX_OVERLAP_TOTAL_BYTES` even with 820+ colliding lock keys (while `failed_keys`
    // independently marks EVERY colliding lock row failed).
    let mut remaining_keys = omitted_by_key.values().filter(|&&c| c > 0).count();
    let mut omitted_failed_keys = 0usize;
    let mut last_rendered_key: Option<&str> = issues_by_key_ref.keys().next_back().copied();
    for (key, omitted) in omitted_by_key {
        if omitted == 0 {
            continue;
        }
        remaining_keys = remaining_keys.saturating_sub(1);
        let slot_empty = issues_by_key_ref.get(key).is_none_or(Vec::is_empty);
        let key_tok = truncate_overlap_token(key, MAX_OVERLAP_TOKEN_BYTES);
        let full_summary = if slot_empty {
            format!(
                "managed path overlap: '{key_tok}' collides with {omitted} overlap(s) (details omitted)"
            )
        } else {
            format!("managed path overlap: {omitted} additional overlap(s) omitted for '{key_tok}'")
        };
        let min_future_reserve = remaining_keys.saturating_mul(SHORT_OVERLAP_SUMMARY.len());
        let summary = if total_emitted_bytes
            .saturating_add(full_summary.len())
            .saturating_add(min_future_reserve)
            <= summary_budget
        {
            full_summary
        } else if slot_empty
            && total_emitted_bytes.saturating_add(SHORT_OVERLAP_SUMMARY.len()) <= summary_budget
        {
            SHORT_OVERLAP_SUMMARY.to_string()
        } else {
            if slot_empty {
                omitted_failed_keys = omitted_failed_keys.saturating_add(1);
            }
            continue;
        };
        total_emitted_bytes = total_emitted_bytes.saturating_add(summary.len());
        issues_by_key_ref.entry(key).or_default().push(summary);
        last_rendered_key = Some(key);
    }

    if omitted_failed_keys > 0 {
        let notice = format!(
            "managed path overlap: diagnostics capped at {MAX_OVERLAP_TOTAL_BYTES} bytes ({omitted_failed_keys} additional colliding lock key(s) omitted)"
        );
        let remaining = MAX_OVERLAP_TOTAL_BYTES.saturating_sub(total_emitted_bytes);
        if remaining > 0
            && let Some(target_key) = last_rendered_key.or_else(|| failed_keys_ref.first().copied())
        {
            let bounded = truncate_overlap_token(&notice, remaining).into_owned();
            issues_by_key_ref
                .entry(target_key)
                .or_default()
                .push(bounded);
        }
    }

    LockOverlapResult {
        failed_keys: failed_keys_ref.into_iter().map(str::to_string).collect(),
        issues_by_key: issues_by_key_ref
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        omitted_failed_keys,
    }
}

/// Returns `true` when `s` is a lowercase 64-character SHA-256 hex digest.
pub(crate) fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Derives the expected workspace member paths managed by one locked block from its catalog manifest.
pub(crate) fn derive_expected_members(
    locked: &LockedBlock,
    manifest: &BlockManifest,
) -> BTreeSet<String> {
    let slot = manifest.slot_for_target(&locked.target);
    let mut members = BTreeSet::new();
    if !locked.used_kernel_port && !manifest.port_copy_files.is_empty() {
        members.insert(format!("crates/shared/{slot}/domain"));
    }
    members.insert(format!("crates/shared/{slot}/{}", manifest.layer));
    members
}

/// Validates structural mode and `reference_*` field invariants on a single locked block row
/// independent of catalog version upgrades.
///
/// Shared identically by `verify.rs`, `validate_lock_row_identity_against_manifest`, and
/// `install.rs` pre-upgrade validation so corrupted `copy` or `reference` lock rows are never
/// silently accepted or overwritten during upgrades.
pub(crate) fn validate_lock_row_mode_and_reference_structure(
    lock_key: &str,
    locked: &LockedBlock,
) -> Vec<(&'static str, String)> {
    let mut errs: Vec<(&'static str, String)> = Vec::new();
    match locked.mode {
        InstallMode::Reference => {
            if locked
                .reference_package
                .as_deref()
                .is_none_or(|p| p.trim().is_empty())
            {
                errs.push((
                    "corrupted_lock_row",
                    format!(
                        "blocks.lock.toml entry '{lock_key}' in reference mode is missing non-empty reference_package for '{}'",
                        locked.id
                    ),
                ));
            }
            match locked.reference_version.as_deref() {
                None => errs.push((
                    "corrupted_lock_row",
                    format!(
                        "blocks.lock.toml entry '{lock_key}' in reference mode is missing reference_version for '{}'",
                        locked.id
                    ),
                )),
                Some(lv) => {
                    if let Err(err) = Version::parse_semver(lv) {
                        errs.push((
                            "invalid_lock_semver",
                            format!(
                                "lock reference_version '{lv}' for '{}' is not valid SemVer 2.0.0: {err}",
                                locked.id
                            ),
                        ));
                    }
                }
            }
            if locked.reference_default_features.is_none() {
                errs.push((
                    "corrupted_lock_row",
                    format!(
                        "blocks.lock.toml entry '{lock_key}' in reference mode is missing reference_default_features for '{}'",
                        locked.id
                    ),
                ));
            }
            match locked.reference_source_kind.as_deref() {
                Some("version") => {
                    if let Some(stale_git) = locked.reference_git_url.as_deref() {
                        errs.push((
                            "corrupted_lock_row",
                            format!(
                                "lock reference_git_url '{stale_git}' is unexpected for version-pinned block '{}'",
                                locked.id
                            ),
                        ));
                    }
                }
                Some("git-rev") => match locked.reference_git_url.as_deref() {
                    None => errs.push((
                        "corrupted_lock_row",
                        format!(
                            "blocks.lock.toml entry '{lock_key}' in git-rev mode is missing reference_git_url for '{}'",
                            locked.id
                        ),
                    )),
                    Some(git_url) => {
                        if let Err(reason) = validate_cargo_git_url(git_url) {
                            errs.push((
                                "corrupted_lock_row",
                                format!(
                                    "lock reference_git_url '{git_url}' for '{}' is not a valid Cargo Git URL: {reason}",
                                    locked.id
                                ),
                            ));
                        }
                    }
                },
                other => {
                    errs.push((
                        "corrupted_lock_row",
                        format!(
                            "lock reference_source_kind '{other:?}' must be 'git-rev' or 'version'"
                        ),
                    ));
                }
            }
            let mut seen_feats: BTreeSet<&str> = BTreeSet::new();
            for feat in &locked.reference_features {
                if !seen_feats.insert(feat.as_str()) {
                    errs.push((
                        "corrupted_lock_row",
                        format!("lock reference_features contains duplicate feature '{feat}'"),
                    ));
                }
            }
            for gated_feat in locked.target_gated_features.keys() {
                if !seen_feats.contains(gated_feat.as_str()) {
                    errs.push((
                        "corrupted_lock_row",
                        format!(
                            "lock target_gated_features references undeclared lock feature '{gated_feat}' for '{}'",
                            locked.id
                        ),
                    ));
                }
            }
        }
        InstallMode::Copy => {
            if locked.reference_package.is_some()
                || locked.reference_version.is_some()
                || locked.reference_source_kind.is_some()
                || locked.reference_git_url.is_some()
                || locked.reference_default_features.is_some()
                || !locked.reference_features.is_empty()
                || !locked.target_gated_features.is_empty()
            {
                errs.push((
                    "corrupted_lock_row",
                    format!(
                        "lock for copy-mode block '{}' carries stale reference-mode pin fields",
                        locked.id
                    ),
                ));
            }
        }
        InstallMode::Create => {
            errs.push((
                "corrupted_lock_row",
                format!("lock for '{}' cannot use 'create' mode", locked.id),
            ));
        }
    }
    errs
}

/// Validates cryptographic SHA-256 hex format of lock-row digest fields (`manifest_sha256`,
/// `distribution_tree_sha256`, `templates_tree_sha256`, and optional `notice_sha256`) independent
/// of catalog version changes.
///
/// When `manifest_opt` is `Some(manifest)` and that manifest declares templates, an empty
/// `locked.templates_tree_sha256` is also rejected.
pub(crate) fn validate_lock_row_tree_digests(
    lock_key: &str,
    locked: &LockedBlock,
    manifest_opt: Option<&BlockManifest>,
) -> Vec<(&'static str, String)> {
    let mut errs = Vec::new();
    if !is_valid_sha256_hex(&locked.manifest_sha256) {
        errs.push((
            "unbound_manifest_digest",
            format!(
                "unbound_manifest_digest: blocks.lock.toml entry '{lock_key}' is missing a valid manifest_sha256 digest ('{}')",
                locked.manifest_sha256
            ),
        ));
    }
    if !is_valid_sha256_hex(&locked.distribution_tree_sha256) {
        errs.push((
            "invalid_lock_sha256",
            format!(
                "blocks.lock.toml entry '{lock_key}' has invalid distribution_tree_sha256 digest ('{}')",
                locked.distribution_tree_sha256
            ),
        ));
    }
    let manifest_has_templates = manifest_opt.is_some_and(|m| {
        !m.template_files.is_empty() || !m.provenance.templates_tree_sha256.is_empty()
    });
    if (!locked.templates_tree_sha256.is_empty() || manifest_has_templates)
        && !is_valid_sha256_hex(&locked.templates_tree_sha256)
    {
        errs.push((
            "invalid_lock_sha256",
            format!(
                "blocks.lock.toml entry '{lock_key}' has invalid templates_tree_sha256 digest ('{}')",
                locked.templates_tree_sha256
            ),
        ));
    }
    if let Some(notice) = locked.notice_sha256.as_deref()
        && !is_valid_sha256_hex(notice)
    {
        errs.push((
            "invalid_lock_sha256",
            format!(
                "blocks.lock.toml entry '{lock_key}' has invalid notice_sha256 digest ('{notice}')"
            ),
        ));
    }
    errs
}

/// Rejects any `reference`-mode upgrade/reapply whose active catalog `[reference].package_version`
/// is an older SemVer 2.0.0 than the locked `reference_version` (e.g. `0.0.9 < 0.1.0` or
/// `0.1.0-rc.1 < 0.1.0`), independent of whether the block version itself increased.
///
/// Fails closed if `locked.reference_version` is missing or invalid SemVer on a reference row.
pub(crate) fn validate_reference_package_not_downgraded(
    lock_key: &str,
    locked: &LockedBlock,
    manifest: &BlockManifest,
) -> Option<(&'static str, String)> {
    if locked.mode != InstallMode::Reference {
        return None;
    }
    let Some(spec) = manifest.reference.as_ref() else {
        return Some((
            "catalog_manifest_mismatch",
            format!(
                "refusing reference upgrade for '{}' ('{lock_key}'): active catalog manifest lacks a [reference] specification",
                manifest.id
            ),
        ));
    };
    let Some(locked_ref_ver) = locked.reference_version.as_deref() else {
        return Some((
            "corrupted_lock_row",
            format!(
                "refusing reference upgrade for '{}' ('{lock_key}'): blocks.lock.toml entry is missing reference_version",
                manifest.id
            ),
        ));
    };
    let locked_pkg_ver = match Version::parse_semver(locked_ref_ver) {
        Ok(v) => v,
        Err(err) => {
            return Some((
                "invalid_lock_semver",
                format!(
                    "refusing reference upgrade for '{}' ('{lock_key}'): locked reference_version '{locked_ref_ver}' is not valid SemVer 2.0.0: {err}",
                    manifest.id
                ),
            ));
        }
    };
    let new_pkg_ver = match Version::parse_semver(&spec.package_version) {
        Ok(v) => v,
        Err(err) => {
            return Some((
                "catalog_manifest_mismatch",
                format!(
                    "refusing reference upgrade for '{}' ('{lock_key}'): catalog [reference].package_version '{}' is not valid SemVer 2.0.0: {err}",
                    manifest.id, spec.package_version
                ),
            ));
        }
    };
    if new_pkg_ver < locked_pkg_ver {
        return Some((
            "reference_package_downgrade",
            format!(
                "refusing reference package downgrade for '{}' ('{lock_key}'): catalog [reference].package_version '{}' is older than locked reference_version '{}'",
                manifest.id, spec.package_version, locked_ref_ver
            ),
        ));
    }
    None
}

/// Independently validates every identity, strict SemVer 2.0.0 version, manifest digest,
/// provenance, reference pin, feature, member, and owner field of `locked` against the
/// authoritative catalog `manifest`.
///
/// Shared identically by `install.rs` (retained/projected rows before writes) and `verify.rs`.
pub(crate) fn validate_lock_row_identity_against_manifest(
    lock_key: &str,
    locked: &LockedBlock,
    manifest: &BlockManifest,
) -> Vec<(&'static str, String)> {
    let mut errs: Vec<(&'static str, String)> = Vec::new();
    if locked.id != manifest.id {
        errs.push((
            "catalog_manifest_mismatch",
            format!("lock id '{}' != catalog id '{}'", locked.id, manifest.id),
        ));
    }
    if let Err(err) = Version::parse_semver(&locked.version) {
        errs.push((
            "invalid_lock_semver",
            format!(
                "lock version '{}' for '{}' is not a valid SemVer 2.0.0 version: {err}",
                locked.version, manifest.id
            ),
        ));
    }
    if let Err(err) = Version::parse_semver(&manifest.version) {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "catalog version '{}' for '{}' is not a valid SemVer 2.0.0 version: {err}",
                manifest.version, manifest.id
            ),
        ));
    }
    if locked.version != manifest.version {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock version '{}' != catalog version '{}' for '{}'",
                locked.version, manifest.version, manifest.id
            ),
        ));
    }
    if locked.manifest_sha256.is_empty() || !is_valid_sha256_hex(&locked.manifest_sha256) {
        errs.push((
            "unbound_manifest_digest",
            format!(
                "unbound_manifest_digest: existing locked block '{lock_key}' in workspace '{}' is missing a valid manifest_sha256 digest ('{}'); reinstall or rebind '{lock_key}' explicitly against the active catalog",
                locked.workspace_root, locked.manifest_sha256
            ),
        ));
    } else if locked.manifest_sha256 != manifest.manifest_sha256 {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock manifest_sha256 '{}' != catalog manifest_sha256 '{}' for '{}' (catalog manifest changed or mismatched overlay)",
                locked.manifest_sha256, manifest.manifest_sha256, manifest.id
            ),
        ));
    }
    if locked.capability != manifest.capability {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock capability '{}' != catalog capability '{}' for '{}'",
                locked.capability, manifest.capability, manifest.id
            ),
        ));
    }
    if locked.license != manifest.license {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock license '{}' != catalog license '{}' for '{}'",
                locked.license, manifest.license, manifest.id
            ),
        ));
    }
    if locked.msrv != manifest.msrv {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock msrv '{}' != catalog msrv '{}' for '{}'",
                locked.msrv, manifest.msrv, manifest.id
            ),
        ));
    }
    if locked.repo != manifest.provenance.repo {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock repo '{}' != catalog repo '{}' for '{}'",
                locked.repo, manifest.provenance.repo, manifest.id
            ),
        ));
    }
    if locked.tag != manifest.provenance.tag {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock tag '{}' != catalog tag '{}' for '{}'",
                locked.tag, manifest.provenance.tag, manifest.id
            ),
        ));
    }
    if locked.rev != manifest.provenance.rev {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock rev '{}' != catalog rev '{}' for '{}'",
                locked.rev, manifest.provenance.rev, manifest.id
            ),
        ));
    }
    if !is_valid_sha256_hex(&locked.distribution_tree_sha256) {
        errs.push((
            "invalid_lock_sha256",
            format!(
                "lock distribution_tree_sha256 '{}' for '{}' is not a valid 64-hex SHA-256 digest",
                locked.distribution_tree_sha256, manifest.id
            ),
        ));
    } else if locked.distribution_tree_sha256 != manifest.provenance.distribution_tree_sha256 {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock distribution_tree_sha256 '{}' != catalog '{}'",
                locked.distribution_tree_sha256, manifest.provenance.distribution_tree_sha256
            ),
        ));
    }
    let manifest_has_templates = !manifest.template_files.is_empty()
        || !manifest.provenance.templates_tree_sha256.is_empty();
    if (!locked.templates_tree_sha256.is_empty() || manifest_has_templates)
        && !is_valid_sha256_hex(&locked.templates_tree_sha256)
    {
        errs.push((
            "invalid_lock_sha256",
            format!(
                "lock templates_tree_sha256 '{}' for '{}' is not a valid 64-hex SHA-256 digest",
                locked.templates_tree_sha256, manifest.id
            ),
        ));
    } else if locked.templates_tree_sha256 != manifest.provenance.templates_tree_sha256 {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock templates_tree_sha256 '{}' != catalog '{}'",
                locked.templates_tree_sha256, manifest.provenance.templates_tree_sha256
            ),
        ));
    }
    if locked.update_policy != manifest.provenance.update_policy {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock update_policy '{}' != catalog '{}'",
                locked.update_policy.as_str(),
                manifest.provenance.update_policy.as_str()
            ),
        ));
    }

    match resolve_expected_notice_sha256(manifest) {
        Ok(expected_notice_sha) => {
            if locked.notice_sha256 != expected_notice_sha {
                errs.push((
                    "catalog_manifest_mismatch",
                    format!(
                        "lock notice_sha256 '{:?}' != catalog NOTICE digest '{:?}' for '{}'",
                        locked.notice_sha256, expected_notice_sha, manifest.id
                    ),
                ));
            }
        }
        Err(reason) => errs.push(("catalog_manifest_mismatch", reason)),
    }

    if !manifest.targets.iter().any(|t| t == &locked.target) {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock target '{}' is not supported by catalog block '{}'",
                locked.target, manifest.id
            ),
        ));
    }
    let expected_slot = manifest.slot_for_target(&locked.target);
    if locked.slot != expected_slot {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock slot '{}' != expected slot '{}' for target '{}'",
                locked.slot, expected_slot, locked.target
            ),
        ));
    }
    if !manifest.supported_modes.contains(&locked.mode) {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock mode '{}' is not supported by catalog block '{}'",
                locked.mode.as_str(),
                manifest.id
            ),
        ));
    }
    if locked.used_kernel_port && !manifest.reuse_kernel_port {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock claims used_kernel_port=true but catalog block '{}' has reuse_kernel_port=false",
                manifest.id
            ),
        ));
    }

    let expected_owner_key = format!("{expected_slot}-{}", manifest.layer);
    let expected_owner_path = format!("crates/shared/{expected_slot}/{}", manifest.layer);
    let expected_owner_pkg = BlockManifest::rust_package_name(&expected_slot, &manifest.layer);
    if locked.owner_key != expected_owner_key {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock owner_key '{}' != expected '{expected_owner_key}'",
                locked.owner_key
            ),
        ));
    }
    if locked.owner_crate_path != expected_owner_path {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock owner_crate_path '{}' != expected '{expected_owner_path}'",
                locked.owner_crate_path
            ),
        ));
    }
    if locked.owner_package != expected_owner_pkg {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock owner_package '{}' != expected '{expected_owner_pkg}'",
                locked.owner_package
            ),
        ));
    }

    let expected_members = derive_expected_members(locked, manifest);
    let locked_members_set: BTreeSet<String> = locked.installed_members.iter().cloned().collect();
    if locked.installed_members.len() != locked_members_set.len()
        || locked_members_set != expected_members
    {
        errs.push((
            "catalog_manifest_mismatch",
            format!(
                "lock installed_members ({:?}) != expected ({:?})",
                locked.installed_members, expected_members
            ),
        ));
    }

    // Structural mode & reference-field invariants shared identically with pre-upgrade checks.
    for (code, msg) in validate_lock_row_mode_and_reference_structure(lock_key, locked) {
        let mapped = if code == "invalid_lock_semver" {
            "invalid_lock_semver"
        } else {
            "catalog_manifest_mismatch"
        };
        errs.push((mapped, msg));
    }

    if locked.mode == InstallMode::Reference {
        match &manifest.reference {
            None => errs.push((
                "catalog_manifest_mismatch",
                format!(
                    "lock uses reference mode but catalog block '{}' has no [reference] spec",
                    manifest.id
                ),
            )),
            Some(spec) => {
                if let Some(pkg) = locked.reference_package.as_deref()
                    && pkg != spec.package_name
                {
                    errs.push((
                        "catalog_manifest_mismatch",
                        format!(
                            "lock reference_package '{:?}' != catalog '{}'",
                            locked.reference_package, spec.package_name
                        ),
                    ));
                }
                if let Err(err) = Version::parse_semver(&spec.package_version) {
                    errs.push((
                        "catalog_manifest_mismatch",
                        format!(
                            "catalog [reference].package_version '{}' for '{}' is not valid SemVer 2.0.0: {err}",
                            spec.package_version, manifest.id
                        ),
                    ));
                }
                if let Some(rv) = locked.reference_version.as_deref()
                    && rv != spec.package_version
                {
                    errs.push((
                        "catalog_manifest_mismatch",
                        format!(
                            "lock reference_version '{:?}' != catalog '{}'",
                            locked.reference_version, spec.package_version
                        ),
                    ));
                }
                if let Some(df) = locked.reference_default_features
                    && df != spec.default_features
                {
                    errs.push((
                        "catalog_manifest_mismatch",
                        format!(
                            "lock reference_default_features '{:?}' != catalog '{}'",
                            locked.reference_default_features, spec.default_features
                        ),
                    ));
                }
                let mut expected_gated = BTreeMap::new();
                for feat in &locked.reference_features {
                    if !spec.declares_feature(feat) {
                        errs.push((
                            "catalog_manifest_mismatch",
                            format!(
                                "lock reference_features lists undeclared feature '{feat}' for '{}'",
                                manifest.id
                            ),
                        ));
                    }
                    if let Some(cfg) = spec.target_gated_features.get(feat) {
                        expected_gated.insert(feat.clone(), cfg.clone());
                    }
                }
                if locked.target_gated_features != expected_gated {
                    errs.push((
                        "catalog_manifest_mismatch",
                        format!(
                            "lock target_gated_features ({:?}) != expected ({:?})",
                            locked.target_gated_features, expected_gated
                        ),
                    ));
                }
            }
        }
    }

    errs
}

fn is_valid_workspace_root_path(raw: &str) -> bool {
    !raw.is_empty()
        && check_path_component_hygiene(raw).is_ok()
        && !raw.contains('\\')
        && !raw.starts_with('/')
        && !raw.split('/').any(|seg| seg == "..")
}

/// Verifies that every transitively required `requires_blocks` dependency of `manifest` is
/// present in `projected_lock` for the SAME `target` AND the SAME physical `workspace_root`.
///
/// Shared identically by `install.rs` (on the projected final lock map) and `verify.rs`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_row_transitive_requires(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    projected_lock: &BlocksLock,
    locked: &LockedBlock,
    manifest: &BlockManifest,
    row_ws_phys: Option<&PhysicalPathKey>,
    manifest_cache: &mut BTreeMap<String, std::result::Result<BlockManifest, String>>,
    ws_phys_cache: &mut BTreeMap<String, PhysicalPathKey>,
) -> Result<Vec<String>> {
    let mut issues = Vec::new();
    if manifest.requires_blocks.is_empty() {
        return Ok(issues);
    }

    let mut visited_reqs: BTreeSet<String> = BTreeSet::new();
    visited_reqs.insert(manifest.id.clone());
    let mut req_queue: VecDeque<String> = manifest.requires_blocks.iter().cloned().collect();

    while let Some(req_id) = req_queue.pop_front() {
        if !visited_reqs.insert(req_id.clone()) {
            continue;
        }
        let req_key = BlocksLock::key(&locked.target, &req_id);
        match projected_lock.blocks.get(&req_key) {
            None => {
                issues.push(format!(
                    "blocks.lock.toml is missing required dependency block '{req_id}' (key '{req_key}') transitively required by '{}' for target '{}'",
                    locked.id, locked.target
                ));
            }
            Some(req_locked) => {
                if req_locked.target != locked.target {
                    issues.push(format!(
                        "required dependency block '{req_id}' ('{req_key}') has target '{}' != expected '{}'",
                        req_locked.target, locked.target
                    ));
                }
                if let Some(ws_phys) = row_ws_phys {
                    if !is_valid_workspace_root_path(&req_locked.workspace_root) {
                        issues.push(format!(
                            "required dependency block '{req_id}' ('{req_key}') has invalid workspace_root '{}'",
                            req_locked.workspace_root
                        ));
                    } else {
                        let req_ws_norm = normalize_workspace_root(&req_locked.workspace_root);
                        let req_ws_phys = if let Some(cached) = ws_phys_cache.get(&req_ws_norm) {
                            cached.clone()
                        } else {
                            let resolved = workspace.resolve_physical_path_key(&req_ws_norm)?;
                            ws_phys_cache.insert(req_ws_norm, resolved.clone());
                            resolved
                        };
                        if !req_ws_phys.same_target(ws_phys) {
                            issues.push(format!(
                                "required dependency block '{req_id}' ('{req_key}') is bound to workspace_root '{}' which does not match '{}' physical workspace_root '{}'",
                                req_locked.workspace_root, locked.id, locked.workspace_root
                            ));
                        }
                    }
                }
            }
        }
        if !manifest_cache.contains_key(&req_id) {
            let res = catalog.load_manifest(&req_id).map_err(|e| e.to_string());
            manifest_cache.insert(req_id.clone(), res);
        }
        match manifest_cache.get(&req_id) {
            Some(Ok(req_manifest)) => {
                for transitive in &req_manifest.requires_blocks {
                    if !visited_reqs.contains(transitive) {
                        req_queue.push_back(transitive.clone());
                    }
                }
            }
            Some(Err(err)) => {
                issues.push(format!(
                    "unable to load catalog manifest for required dependency block '{req_id}' of '{}': {err}",
                    locked.id
                ));
            }
            None => {}
        }
    }

    Ok(issues)
}

/// One projected-lock coherence failure across any root in `.hachi/blocks.lock.toml`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct LockCoherenceIssue {
    pub lock_key: String,
    pub code: &'static str,
    pub message: String,
}

/// Validates the **projected final lock map** across EVERY workspace root:
/// 1. Loads every row's active catalog manifest and checks strict SemVer 2.0.0 (`version` and
///    `reference_version`), `manifest_sha256`, `reference_version == Some(package_version)`,
///    provenance, mode, features, members, and owner fields via
///    [`validate_lock_row_identity_against_manifest`].
/// 2. Verifies every transitively required `requires_blocks` dependency for EVERY row exists in
///    `projected_lock` for the same `target` AND the same physical `workspace_root` via
///    [`validate_row_transitive_requires`].
pub(crate) fn validate_projected_lock_coherence(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    projected_lock: &BlocksLock,
    manifest_cache: &mut BTreeMap<String, std::result::Result<BlockManifest, String>>,
) -> Result<Vec<LockCoherenceIssue>> {
    let mut issues = Vec::new();
    let mut ws_phys_cache: BTreeMap<String, PhysicalPathKey> = BTreeMap::new();

    for (lock_key, row) in &projected_lock.blocks {
        if !manifest_cache.contains_key(&row.id) {
            let res = catalog.load_manifest(&row.id).map_err(|e| e.to_string());
            manifest_cache.insert(row.id.clone(), res);
        }
        let manifest = match manifest_cache.get(&row.id) {
            Some(Ok(m)) => m.clone(),
            Some(Err(err)) => {
                issues.push(LockCoherenceIssue {
                    lock_key: lock_key.clone(),
                    code: "missing_lock_block_manifest",
                    message: format!(
                        "locked block '{}' in workspace '{}' cannot be loaded from active catalogs ({err}); supply the required --extra-catalog before modifying this workspace",
                        row.id, row.workspace_root
                    ),
                });
                continue;
            }
            None => continue,
        };

        for (code, message) in validate_lock_row_identity_against_manifest(lock_key, row, &manifest)
        {
            issues.push(LockCoherenceIssue {
                lock_key: lock_key.clone(),
                code,
                message,
            });
        }

        let row_ws_phys = if is_valid_workspace_root_path(&row.workspace_root) {
            let norm = normalize_workspace_root(&row.workspace_root);
            if let Some(cached) = ws_phys_cache.get(&norm) {
                Some(cached.clone())
            } else {
                let resolved = workspace.resolve_physical_path_key(&norm)?;
                ws_phys_cache.insert(norm, resolved.clone());
                Some(resolved)
            }
        } else {
            None
        };

        for message in validate_row_transitive_requires(
            catalog,
            workspace,
            projected_lock,
            row,
            &manifest,
            row_ws_phys.as_ref(),
            manifest_cache,
            &mut ws_phys_cache,
        )? {
            issues.push(LockCoherenceIssue {
                lock_key: lock_key.clone(),
                code: "missing_required_block_lock",
                message,
            });
        }
    }

    Ok(issues)
}

/// Derives the exact set of normalized repo-relative managed file paths for `locked` purely
/// from the catalog `manifest` and lock coordinates (`mode`, `target`, `workspace_root`,
/// `used_kernel_port`) with ZERO distribution bundle or network reads.
pub(crate) fn derive_expected_managed_file_paths(
    locked: &LockedBlock,
    manifest: &BlockManifest,
) -> BTreeSet<String> {
    let slot = manifest.slot_for_target(&locked.target);
    let ws_root = normalize_workspace_root(&locked.workspace_root);
    let mut expected = BTreeSet::new();

    if !locked.used_kernel_port && !manifest.port_copy_files.is_empty() {
        let domain_dir = manifest.rust_crate_rel_dir(&ws_root, &slot, "domain");
        expected.insert(normalize_repo_rel_path(&format!("{domain_dir}/Cargo.toml")));
        for mapping in &manifest.port_copy_files {
            let norm_dest = normalize_repo_rel_path(&mapping.dest);
            if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
                continue;
            }
            expected.insert(normalize_repo_rel_path(&format!(
                "{domain_dir}/{norm_dest}"
            )));
        }
    }

    let infra_dir = manifest.rust_crate_rel_dir(&ws_root, &slot, &manifest.layer);
    expected.insert(normalize_repo_rel_path(&format!("{infra_dir}/Cargo.toml")));

    let mappings: &[CopyMapping] = match locked.mode {
        InstallMode::Reference => manifest
            .reference
            .as_ref()
            .map(|spec| {
                if locked.used_kernel_port && !spec.kernel_facade_files.is_empty() {
                    spec.kernel_facade_files.as_slice()
                } else {
                    spec.facade_files.as_slice()
                }
            })
            .unwrap_or(&[]),
        InstallMode::Copy => {
            if locked.used_kernel_port && !manifest.kernel_copy_files.is_empty() {
                manifest.kernel_copy_files.as_slice()
            } else {
                manifest.copy_files.as_slice()
            }
        }
        InstallMode::Create => &[],
    };

    for mapping in mappings {
        let norm_dest = normalize_repo_rel_path(&mapping.dest);
        if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
            continue;
        }
        expected.insert(normalize_repo_rel_path(&format!("{infra_dir}/{norm_dest}")));
    }

    expected
}

/// Validates lock `files` structural integrity for a retained (non-closure) lock row using
/// strictly local workspace & catalog metadata (ZERO distribution bundle or network reads!):
/// - Every `base_sha256` (and non-empty `actual_sha256`) MUST be valid 64-char lowercase hex.
/// - Zero duplicate normalized file paths in `locked.files`.
/// - Exact normalized path set matches [`derive_expected_managed_file_paths`].
/// - Locally computable authoritative `base_sha256` digests (`Cargo.toml`, `port_copy_files`
///   from manifest metadata, and `template` mappings from the active catalog) match `locked`.
/// - Every expected managed file MUST exist on disk, while locally edited files
///   (`on_disk_sha256 != locked.base_sha256`) are preserved as permitted drift!
pub(crate) fn validate_retained_lock_files(
    catalog: &impl CatalogStore,
    workspace: &impl WorkspaceStore,
    digest: &impl DigestPort,
    lock_key: &str,
    locked: &LockedBlock,
    manifest: &BlockManifest,
    ws_package: &WorkspacePackageFields,
) -> Result<Vec<(String, &'static str, String)>> {
    let mut issues: Vec<(String, &'static str, String)> = Vec::new();
    let lock_path = ".hachi/blocks.lock.toml".to_string();

    let mut locked_by_norm_path: BTreeMap<String, String> = BTreeMap::new();
    for f in &locked.files {
        if !is_valid_sha256_hex(&f.base_sha256) {
            issues.push((
                lock_path.clone(),
                "invalid_lock_sha256",
                format!(
                    "retained blocks.lock.toml entry '{lock_key}' file '{}' has invalid base_sha256 '{}'",
                    f.path, f.base_sha256
                ),
            ));
        }
        if let Some(actual) = f.actual_sha256.as_deref()
            && !actual.is_empty()
            && !is_valid_sha256_hex(actual)
        {
            issues.push((
                lock_path.clone(),
                "invalid_lock_sha256",
                format!(
                    "retained blocks.lock.toml entry '{lock_key}' file '{}' has invalid actual_sha256 '{actual}'",
                    f.path
                ),
            ));
        }
        let norm = normalize_repo_rel_path(&f.path);
        if locked_by_norm_path
            .insert(norm.clone(), f.base_sha256.clone())
            .is_some()
        {
            issues.push((
                lock_path.clone(),
                "duplicate_lock_file",
                format!(
                    "retained blocks.lock.toml entry '{lock_key}' contains duplicate managed file entry '{norm}' for '{}'",
                    locked.id
                ),
            ));
        }
    }

    let slot = manifest.slot_for_target(&locked.target);
    let ws_root = normalize_workspace_root(&locked.workspace_root);
    let domain_pkg_name = if locked.used_kernel_port {
        CANONICAL_KERNEL_PKG.to_string()
    } else {
        BlockManifest::rust_package_name(&slot, "domain")
    };
    let domain_crate_ident = domain_pkg_name.replace('-', "_");

    let mut expected_local_shas: BTreeMap<String, Option<String>> = BTreeMap::new();
    if !locked.used_kernel_port && !manifest.port_copy_files.is_empty() {
        let domain_dir = manifest.rust_crate_rel_dir(&ws_root, &slot, "domain");
        let domain_lib = BlockManifest::rust_lib_name(&slot, "domain");
        let dom_cargo_sha = workspace
            .render_canonical_crate_cargo_toml(
                &domain_pkg_name,
                &domain_lib,
                ws_package,
                &manifest.msrv,
                &[],
            )
            .ok()
            .map(|rendered| digest.sha256_hex(rendered.as_bytes()));
        expected_local_shas.insert(
            normalize_repo_rel_path(&format!("{domain_dir}/Cargo.toml")),
            dom_cargo_sha,
        );
        for mapping in &manifest.port_copy_files {
            let norm_dest = normalize_repo_rel_path(&mapping.dest);
            if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
                continue;
            }
            let sha = manifest
                .distribution_files
                .iter()
                .find(|f| f.path == mapping.source)
                .map(|f| f.sha256.clone());
            expected_local_shas.insert(
                normalize_repo_rel_path(&format!("{domain_dir}/{norm_dest}")),
                sha,
            );
        }
    }

    let infra_dir = manifest.rust_crate_rel_dir(&ws_root, &slot, &manifest.layer);
    let infra_pkg = BlockManifest::rust_package_name(&slot, &manifest.layer);
    let infra_lib = BlockManifest::rust_lib_name(&slot, &manifest.layer);
    let feature_set: BTreeSet<String> = locked.reference_features.iter().cloned().collect();
    let expected_infra_edges = canonical_infra_dep_edges(
        &domain_pkg_name,
        locked.mode,
        manifest.reference.as_ref(),
        &feature_set,
    );
    let infra_cargo_sha = workspace
        .render_canonical_crate_cargo_toml(
            &infra_pkg,
            &infra_lib,
            ws_package,
            &manifest.msrv,
            &expected_infra_edges,
        )
        .ok()
        .map(|rendered| digest.sha256_hex(rendered.as_bytes()));
    expected_local_shas.insert(
        normalize_repo_rel_path(&format!("{infra_dir}/Cargo.toml")),
        infra_cargo_sha,
    );

    let mappings: &[CopyMapping] = match locked.mode {
        InstallMode::Reference => manifest
            .reference
            .as_ref()
            .map(|spec| {
                if locked.used_kernel_port && !spec.kernel_facade_files.is_empty() {
                    spec.kernel_facade_files.as_slice()
                } else {
                    spec.facade_files.as_slice()
                }
            })
            .unwrap_or(&[]),
        InstallMode::Copy => {
            if locked.used_kernel_port && !manifest.kernel_copy_files.is_empty() {
                manifest.kernel_copy_files.as_slice()
            } else {
                manifest.copy_files.as_slice()
            }
        }
        InstallMode::Create => &[],
    };

    for mapping in mappings {
        let norm_dest = normalize_repo_rel_path(&mapping.dest);
        if norm_dest == "." || norm_dest.eq_ignore_ascii_case("Cargo.toml") {
            continue;
        }
        let local_sha = match mapping.from {
            CopySource::Template => {
                if let Ok(bytes) = catalog.read_template_file(manifest, &mapping.source)
                    && let Ok(raw) = String::from_utf8(bytes)
                {
                    let rendered = raw.replace("{{domain_crate}}", &domain_crate_ident);
                    Some(digest.sha256_hex(rendered.as_bytes()))
                } else {
                    manifest
                        .template_files
                        .iter()
                        .find(|f| f.path == mapping.source)
                        .map(|f| f.sha256.clone())
                }
            }
            // NEVER read clean-export distribution bundles for retained non-closure rows!
            CopySource::Distribution => None,
        };
        expected_local_shas.insert(
            normalize_repo_rel_path(&format!("{infra_dir}/{norm_dest}")),
            local_sha,
        );
    }

    for path in locked_by_norm_path.keys() {
        if !expected_local_shas.contains_key(path) {
            issues.push((
                lock_path.clone(),
                "unexpected_lock_file",
                format!(
                    "retained blocks.lock.toml entry '{lock_key}' lists unexpected managed file '{path}' not derived from manifest '{}'",
                    manifest.id
                ),
            ));
        }
    }

    for (expected_path, expected_local_sha) in &expected_local_shas {
        match locked_by_norm_path.get(expected_path) {
            None => {
                issues.push((
                    lock_path.clone(),
                    "missing_lock_file",
                    format!(
                        "retained blocks.lock.toml entry '{lock_key}' is missing required managed file entry '{expected_path}' for '{}'",
                        manifest.id
                    ),
                ));
            }
            Some(locked_sha) => {
                if is_valid_sha256_hex(locked_sha)
                    && let Some(authoritative_sha) = expected_local_sha
                    && locked_sha != authoritative_sha
                {
                    issues.push((
                        lock_path.clone(),
                        "forged_lock_sha256",
                        format!(
                            "retained blocks.lock.toml entry '{lock_key}' base_sha256 for '{expected_path}' ({locked_sha}) does not match authoritative catalog source ({authoritative_sha})"
                        ),
                    ));
                }
            }
        }

        // Every expected managed file MUST exist on disk; local edits (`on_disk != base_sha256`)
        // remain permitted drift on retained rows!
        let disk_present = if check_path_component_hygiene(expected_path).is_ok()
            && !expected_path.contains('\\')
            && !expected_path.starts_with('/')
            && !expected_path.split('/').any(|s| s == "..")
        {
            workspace.read_file(expected_path)?.is_some()
        } else {
            false
        };
        if !disk_present {
            issues.push((
                expected_path.clone(),
                "missing_managed_file",
                format!(
                    "retained locked block '{lock_key}' is missing managed file '{expected_path}' on disk"
                ),
            ));
        }
    }

    Ok(issues)
}

/// Returns `true` when `member` is an effective workspace member AND is explicitly covered by
/// `[workspace].members` (either as a literal entry or matched by a non-excluded member glob,
/// not merely implicitly promoted via a path dependency).
pub(crate) fn is_declared_workspace_member(member: &str, wiring: &WorkspaceWiringSnapshot) -> bool {
    if !wiring.workspace_members.iter().any(|m| m == member) {
        return false;
    }
    if wiring.workspace_literal_members.iter().any(|m| m == member) {
        return true;
    }
    if !wiring.workspace_member_globs.is_empty()
        && !is_excluded_path_with_literals(
            member,
            &wiring.workspace_excludes,
            &wiring.workspace_literal_members,
        )
    {
        let segs: Vec<&str> = member
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .collect();
        if !segs.is_empty()
            && wiring
                .workspace_member_globs
                .iter()
                .filter_map(|p| CargoGlob::parse(p).ok())
                .any(|g| g.matches_entry(&segs, true))
        {
            return true;
        }
    }
    false
}

/// Controls whether [`validate_lock_row_structural_wiring`] verifies live Cargo/owner pins
/// against the active catalog manifest (`CurrentManifest`) or against the row's already-locked
/// coordinates prior to an upgrade (`StalePreUpgrade` / `LockOnly`).
#[derive(Clone, Copy, Debug)]
pub(crate) enum RowWiringScope<'a> {
    CurrentManifest(&'a BlockManifest),
    StalePreUpgrade(&'a BlockManifest),
    LockOnly,
}

/// Shared row-level live Cargo & owner structural wiring validator called identically by
/// `verify.rs` and `install.rs` (for retained non-closure rows, stale pre-upgrade rows, and
/// post-projection validation), performing strictly local workspace inspection (ZERO
/// catalog/export/network I/O).
///
/// Emits `(repo_rel_path, code, message)` tuples so `install.rs` preserves exact structured
/// conflict codes while `verify.rs` surfaces the exact same diagnostic messages.
#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_lock_row_structural_wiring(
    locked: &LockedBlock,
    scope: RowWiringScope<'_>,
    workspace: &impl WorkspaceStore,
    ws_root: &str,
    ws_phys: &PhysicalPathKey,
    wiring: &WorkspaceWiringSnapshot,
    local_owners_override: Option<&[LocalOwner]>,
    local_owners_cache: &mut BTreeMap<(PhysicalPathKey, String), WorkspaceLocalView>,
) -> Result<Vec<(String, String, String)>> {
    let manifest_opt = match scope {
        RowWiringScope::CurrentManifest(m) | RowWiringScope::StalePreUpgrade(m) => Some(m),
        RowWiringScope::LockOnly => None,
    };
    let use_locked_pins = matches!(
        scope,
        RowWiringScope::StalePreUpgrade(_) | RowWiringScope::LockOnly
    );
    let is_stale_pre_upgrade = matches!(scope, RowWiringScope::StalePreUpgrade(_));
    let mut issues: Vec<(String, String, String)> = Vec::new();
    let ws_cargo = ws_cargo_manifest_path(ws_root);
    let slot = if is_stale_pre_upgrade {
        locked.slot.clone()
    } else {
        manifest_opt
            .map(|m| m.slot_for_target(&locked.target))
            .unwrap_or_else(|| locked.slot.clone())
    };
    let layer = if is_stale_pre_upgrade {
        locked
            .owner_crate_path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                manifest_opt
                    .map(|m| m.layer.as_str())
                    .unwrap_or("infrastructure")
            })
    } else {
        manifest_opt
            .map(|m| m.layer.as_str())
            .unwrap_or("infrastructure")
    };

    if let RowWiringScope::CurrentManifest(manifest) = scope {
        for (path, code, message) in validate_generated_crate_file_mappings(
            ws_root,
            manifest,
            &slot,
            locked.mode,
            locked.used_kernel_port,
        ) {
            issues.push((path, code, message));
        }
    }

    let domain_member = format!("crates/shared/{slot}/domain");
    let has_generated_domain = if is_stale_pre_upgrade {
        !locked.used_kernel_port && locked.installed_members.iter().any(|m| m == &domain_member)
    } else {
        manifest_opt
            .map(|m| !locked.used_kernel_port && !m.port_copy_files.is_empty())
            .unwrap_or(!locked.used_kernel_port)
    };
    let domain_pkg = BlockManifest::rust_package_name(&slot, "domain");
    let owner_path = format!("crates/shared/{slot}/{layer}");
    let owner_pkg = BlockManifest::rust_package_name(&slot, layer);
    let owner_key = format!("{slot}-{layer}");
    let domain_cargo = join_workspace_rel_path(ws_root, &format!("{domain_member}/Cargo.toml"));
    let owner_cargo = join_workspace_rel_path(ws_root, &format!("{owner_path}/Cargo.toml"));

    let expected_members: Vec<(String, String)> = if has_generated_domain {
        vec![
            (domain_member.clone(), domain_pkg.clone()),
            (owner_path.clone(), owner_pkg.clone()),
        ]
    } else {
        vec![(owner_path.clone(), owner_pkg.clone())]
    };

    // 1. Verify `[workspace].members`, local `[workspace.dependencies]` keys & exact paths,
    //    and `[package]` name + explicit edition validity for every generated crate!
    let mut owner_unobserved = false;
    for (member, pkg_name) in &expected_members {
        let member_cargo = join_workspace_rel_path(ws_root, &format!("{member}/Cargo.toml"));
        let declared = is_declared_workspace_member(member, wiring);
        // Cargo may promote an undeclared path dependency. Check any observed
        // member as usual, even when its explicit declaration is missing.
        let unobserved = !declared
            && !wiring.workspace_members.contains(member)
            && !wiring.crate_packages.contains_key(member)
            && !wiring.crate_dep_edges.contains_key(member);
        if !declared {
            let detail = if unobserved {
                ". Package metadata and dependency edges were not inspected as a workspace member"
            } else {
                ""
            };
            issues.push((
                ws_cargo.clone(),
                "missing_workspace_member".into(),
                format!("{ws_cargo} [workspace].members is missing '{member}'{detail}"),
            ));
        }

        match wiring.workspace_dep_keys.get(pkg_name) {
            None => {
                issues.push((
                    ws_cargo.clone(),
                    "workspace_dep_conflict".into(),
                    format!(
                        "{ws_cargo} [workspace.dependencies] is missing generated local crate '{pkg_name}'"
                    ),
                ));
            }
            Some(obs) => {
                for message in
                    validate_local_workspace_dep(ws_root, pkg_name, member, &locked.id, obs)
                {
                    issues.push((ws_cargo.clone(), "workspace_dep_conflict".into(), message));
                }
            }
        }

        if unobserved {
            owner_unobserved |= member == &owner_path;
            continue;
        }
        match wiring.crate_packages.get(member) {
            None => {
                issues.push((
                    member_cargo.clone(),
                    "missing_crate_manifest".into(),
                    format!("{member_cargo} is missing or unreadable [package] metadata"),
                ));
            }
            Some(pkg) => {
                if pkg.name.is_none() {
                    issues.push((
                        member_cargo.clone(),
                        "duplicate_package_name".into(),
                        format!("{member_cargo} [package].name 'None' != expected '{pkg_name}'"),
                    ));
                }
                if !pkg.edition_workspace
                    && (pkg.invalid_edition
                        || !pkg
                            .edition
                            .as_deref()
                            .is_some_and(is_supported_generated_edition))
                {
                    issues.push((
                        member_cargo.clone(),
                        "unsupported_workspace_edition".into(),
                        format!(
                            "{member_cargo} [package].edition '{:?}' is missing or unsupported for generated crate (expected '2018', '2021', or '2024')",
                            pkg.edition
                        ),
                    ));
                }
            }
        }
    }

    // Reject duplicate managed package names across ALL effective workspace members (and
    // wrong `[package].name` on the managed crates themselves).
    let managed_refs: Vec<(&str, &str)> = expected_members
        .iter()
        .map(|(m, p)| (m.as_str(), p.as_str()))
        .collect();
    for (path, message) in validate_managed_package_name_collisions(
        ws_root,
        &managed_refs,
        locked.used_kernel_port,
        &locked.id,
        wiring,
    ) {
        issues.push((path, "duplicate_package_name".into(), message));
    }

    // 2. Verify reused `shared-kernel-domain` wiring when `used_kernel_port == true`, OR pure
    //    zero-dep domain crate when a local domain port was generated.
    if locked.used_kernel_port {
        for (path, message) in validate_kernel_reuse_no_duplicate_local_domain(
            ws_root,
            &domain_member,
            &domain_pkg,
            &locked.id,
            wiring,
        ) {
            issues.push((path, "duplicate_local_domain".into(), message));
        }
        if !wiring.workspace_dep_keys.contains_key(CANONICAL_KERNEL_PKG) {
            issues.push((
                ws_cargo.clone(),
                "workspace_dep_conflict".into(),
                format!(
                    "{ws_cargo} [workspace.dependencies] is missing reused '{CANONICAL_KERNEL_PKG}'"
                ),
            ));
        }
        if let Some(manifest) = manifest_opt {
            match evaluate_kernel_port_for_block(workspace, ws_root, wiring, manifest)? {
                KernelPortDecision::Compatible => {}
                KernelPortDecision::Absent => {
                    issues.push((
                        format!("{CANONICAL_KERNEL_DIR}/Cargo.toml"),
                        "invalid_kernel_domain".into(),
                        format!(
                            "reused canonical '{CANONICAL_KERNEL_DIR}/Cargo.toml' is missing for '{}'",
                            locked.id
                        ),
                    ));
                }
                KernelPortDecision::NotApplicable => {
                    issues.push((
                        ".hachi/blocks.lock.toml".into(),
                        "kernel_port_mismatch".into(),
                        format!(
                            "lock claims used_kernel_port=true but catalog block '{}' does not support kernel reuse",
                            locked.id
                        ),
                    ));
                }
                KernelPortDecision::InvalidConfig { path, message } => {
                    issues.push((path, "invalid_kernel_domain".into(), message));
                }
                KernelPortDecision::IncompatiblePort { path, message } => {
                    issues.push((path, "incompatible_kernel_port".into(), message));
                }
            }
        } else {
            if let Some(obs) = wiring.workspace_dep_keys.get(CANONICAL_KERNEL_PKG) {
                let resolved = obs
                    .path
                    .as_deref()
                    .and_then(|p| normalize_joined_rel_path(ws_root, p));
                if resolved.as_deref() != Some(CANONICAL_KERNEL_DIR) {
                    issues.push((
                        ws_cargo.clone(),
                        "invalid_kernel_domain".into(),
                        format!(
                            "{ws_cargo} [workspace.dependencies].{CANONICAL_KERNEL_PKG} path '{:?}' does not resolve to '{CANONICAL_KERNEL_DIR}'",
                            obs.path
                        ),
                    ));
                }
                let raw_path = obs.path.as_deref().unwrap_or_default();
                if !is_canonical_local_workspace_dep(obs, raw_path) {
                    issues.push((
                        ws_cargo.clone(),
                        "workspace_dep_conflict".into(),
                        format!(
                            "{ws_cargo} [workspace.dependencies].{CANONICAL_KERNEL_PKG} has unexpected source/alias/feature override ({obs:?})"
                        ),
                    ));
                }
            }
            match workspace.inspect_canonical_kernel_manifest()? {
                None => issues.push((
                    format!("{CANONICAL_KERNEL_DIR}/Cargo.toml"),
                    "invalid_kernel_domain".into(),
                    format!("reused '{CANONICAL_KERNEL_DIR}/Cargo.toml' is missing"),
                )),
                Some(km) => {
                    if let Some(err) = km.parse_error {
                        issues.push((
                            format!("{CANONICAL_KERNEL_DIR}/Cargo.toml"),
                            "invalid_kernel_domain".into(),
                            format!(
                                "malformed canonical kernel manifest '{CANONICAL_KERNEL_DIR}/Cargo.toml': {err}"
                            ),
                        ));
                    } else if km.package_name.as_deref() != Some(CANONICAL_KERNEL_PKG) {
                        issues.push((
                            format!("{CANONICAL_KERNEL_DIR}/Cargo.toml"),
                            "invalid_kernel_domain".into(),
                            format!(
                                "'{CANONICAL_KERNEL_DIR}/Cargo.toml' [package].name '{:?}' != expected '{CANONICAL_KERNEL_PKG}'",
                                km.package_name
                            ),
                        ));
                    }
                    if km.has_build_deps {
                        issues.push((
                            format!("{CANONICAL_KERNEL_DIR}/Cargo.toml"),
                            "invalid_kernel_domain".into(),
                            format!(
                                "'{CANONICAL_KERNEL_DIR}/Cargo.toml' pure kernel domain crate has forbidden build-dependencies: {:?}",
                                km.build_dep_labels
                            ),
                        ));
                    }
                }
            }
        }
    } else if has_generated_domain {
        let dom_edges = wiring
            .crate_dep_edges
            .get(&domain_member)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if !dom_edges.is_empty() {
            issues.push((
                domain_cargo.clone(),
                "crate_wiring_conflict".into(),
                format!(
                    "{domain_cargo} pure domain crate has unexpected dependencies: {:?}",
                    dom_edges.iter().map(format_dep_edge).collect::<Vec<_>>()
                ),
            ));
        }
    }

    // 3. Verify owning crate has zero build-dependencies and depends strictly via required
    //    `workspace = true` on its port crate (`shared-kernel-domain` or `shared-<slot>-domain`).
    let expected_port_pkg: Option<&str> = if locked.used_kernel_port {
        Some(CANONICAL_KERNEL_PKG)
    } else if has_generated_domain {
        Some(domain_pkg.as_str())
    } else {
        None
    };
    let owner_edges = wiring
        .crate_dep_edges
        .get(&owner_path)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let owner_build_edges: Vec<String> = owner_edges
        .iter()
        .filter(|e| e.kind == CrateDepKind::Build)
        .map(format_dep_edge)
        .collect();
    if !owner_build_edges.is_empty() {
        issues.push((
            owner_cargo.clone(),
            "crate_wiring_conflict".into(),
            format!("{owner_cargo} has unexpected build-dependencies: {owner_build_edges:?}"),
        ));
    }
    if let Some(port_pkg) = expected_port_pkg
        && !owner_unobserved
    {
        let port_edges: Vec<_> = owner_edges
            .iter()
            .filter(|e| e.kind == CrateDepKind::Normal && e.key == port_pkg)
            .collect();
        if port_edges.len() != 1 {
            issues.push((
                owner_cargo.clone(),
                "crate_wiring_conflict".into(),
                format!(
                    "{owner_cargo} must declare exactly one dependency edge on '{port_pkg}' (found {})",
                    port_edges.len()
                ),
            ));
        } else {
            let e = port_edges[0];
            if !e.workspace
                || e.target_cfg.is_some()
                || e.optional == Some(true)
                || e.version.is_some()
                || e.git.is_some()
                || e.rev.is_some()
                || e.branch.is_some()
                || e.tag.is_some()
                || e.path.is_some()
                || e.registry.is_some()
                || e.registry_index.is_some()
                || e.package_alias.is_some()
                || e.default_features.is_some()
                || !e.features.is_empty()
                || !e.extra_keys.is_empty()
                || !e.invalid_keys.is_empty()
            {
                issues.push((
                    owner_cargo.clone(),
                    "crate_wiring_conflict".into(),
                    format!(
                        "{owner_cargo} port dependency '{port_pkg}' must inherit cleanly via required `workspace = true` without optional/source/alias/default-features/extra overrides"
                    ),
                ));
            }
        }
    }

    // 4. Verify external reference pin & crate feature edges (Reference mode) OR absence of stale
    //    external edges (Copy mode).
    let effective_ref_pkg = if use_locked_pins {
        locked
            .reference_package
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .map(str::to_string)
    } else {
        manifest_opt
            .and_then(|m| m.reference.as_ref().map(|r| r.package_name.clone()))
            .or_else(|| {
                locked
                    .reference_package
                    .as_deref()
                    .filter(|p| !p.trim().is_empty())
                    .map(str::to_string)
            })
    };
    let copy_stale_ref_pkg = manifest_opt
        .and_then(|m| m.reference.as_ref().map(|r| r.package_name.clone()))
        .or_else(|| locked.reference_package.clone());

    if locked.mode == InstallMode::Reference {
        if let Some(lock_git) = locked.reference_git_url.as_deref()
            && let Err(reason) = validate_cargo_git_url(lock_git)
        {
            issues.push((
                ".hachi/blocks.lock.toml".into(),
                "workspace_dep_conflict".into(),
                format!(
                    "blocks.lock.toml reference_git_url '{lock_git}' for '{}' is not a valid Cargo Git URL: {reason}",
                    locked.id
                ),
            ));
        }
        if let Some(ref_pkg) = &effective_ref_pkg {
            match wiring.workspace_dep_keys.get(ref_pkg) {
                None => {
                    issues.push((
                        ws_cargo.clone(),
                        "workspace_dep_conflict".into(),
                        format!(
                            "{ws_cargo} [workspace.dependencies] is missing pinned package '{ref_pkg}'"
                        ),
                    ));
                }
                Some(obs) => {
                    let expected_default_features = if use_locked_pins {
                        locked.reference_default_features
                    } else {
                        manifest_opt
                            .and_then(|m| m.reference.as_ref().map(|r| r.default_features))
                            .or(locked.reference_default_features)
                    };
                    if let Some(expected_df) = expected_default_features {
                        let expected_ver_owned: Option<String>;
                        let expected_pin_opt = match locked.reference_source_kind.as_deref() {
                            Some("version") => {
                                expected_ver_owned = if use_locked_pins {
                                    locked.reference_version.as_deref().map(|v| format!("={v}"))
                                } else {
                                    manifest_opt
                                        .and_then(|m| {
                                            m.reference
                                                .as_ref()
                                                .map(|r| format!("={}", r.package_version))
                                        })
                                        .or_else(|| {
                                            locked
                                                .reference_version
                                                .as_deref()
                                                .map(|v| format!("={v}"))
                                        })
                                };
                                expected_ver_owned
                                    .as_deref()
                                    .map(|version| ExpectedReferencePin::Version { version })
                            }
                            Some("git-rev") => {
                                let expected_git = if use_locked_pins {
                                    locked.reference_git_url.as_deref()
                                } else {
                                    Some(
                                        locked.reference_git_url.as_deref().unwrap_or(
                                            manifest_opt
                                                .map(|m| m.provenance.repo.as_str())
                                                .unwrap_or(locked.repo.as_str()),
                                        ),
                                    )
                                };
                                let expected_rev = if use_locked_pins {
                                    locked.rev.as_str()
                                } else {
                                    manifest_opt
                                        .map(|m| m.provenance.rev.as_str())
                                        .unwrap_or(locked.rev.as_str())
                                };
                                expected_git.map(|git| ExpectedReferencePin::GitRev {
                                    git,
                                    rev: expected_rev,
                                })
                            }
                            _ => None,
                        };
                        if let Some(expected_pin) = expected_pin_opt {
                            for message in validate_reference_workspace_dep(
                                ws_root,
                                ref_pkg,
                                &locked.id,
                                expected_pin,
                                None,
                                expected_df,
                                None,
                                obs,
                            ) {
                                issues.push((
                                    ws_cargo.clone(),
                                    "workspace_dep_conflict".into(),
                                    message,
                                ));
                            }
                        }
                    }
                }
            }

            let expected_normal: BTreeSet<String> = locked
                .reference_features
                .iter()
                .filter(|f| !locked.target_gated_features.contains_key(*f))
                .cloned()
                .collect();
            let mut expected_by_cfg: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for (feat, cfg) in &locked.target_gated_features {
                expected_by_cfg
                    .entry(cfg.clone())
                    .or_default()
                    .insert(feat.clone());
            }

            for (path, message) in validate_reference_crate_edges(
                ws_root,
                &owner_path,
                ref_pkg,
                &expected_normal,
                &expected_by_cfg,
                !owner_unobserved,
                wiring,
            ) {
                issues.push((path, "reference_edge_conflict".into(), message));
            }
        }
    } else if locked.mode == InstallMode::Copy
        && let Some(ref_pkg) = &copy_stale_ref_pkg
    {
        for (path, message) in validate_copy_mode_no_stale_external_pin(
            ws_root,
            &owner_path,
            ref_pkg,
            &locked.id,
            wiring,
        ) {
            issues.push((path, "stale_external_pin".into(), message));
        }
    }

    // 5. Verify `[owners.<owner_key>]` entry in `<ws_root>/dependency-owners.toml`:
    //    - `StalePreUpgrade`: compare PRIOR on-disk ownership against PRIOR lock identity/notice
    //      and required prior reference ownership (without rejecting new `wraps_external` additions
    //      introduced in the target upgrade version).
    //    - `CurrentManifest` / `LockOnly`: verify exact final ownership against desired projection.
    let mut expected_owns: BTreeSet<String> = manifest_opt
        .map(|m| m.wraps_external.iter().cloned().collect())
        .unwrap_or_default();
    if locked.mode == InstallMode::Reference
        && let Some(ref_pkg) = &effective_ref_pkg
    {
        expected_owns.insert(ref_pkg.clone());
    }
    let mut required_prior_owns: BTreeSet<String> = BTreeSet::new();
    if locked.mode == InstallMode::Reference
        && let Some(ref_pkg) = &effective_ref_pkg
    {
        required_prior_owns.insert(ref_pkg.clone());
    }
    let incompatible_slice: &[String] = if is_stale_pre_upgrade {
        &[]
    } else {
        manifest_opt
            .map(|m| m.incompatible_external_owners.as_slice())
            .unwrap_or(&[])
    };
    let owner_ref_pkg = if locked.mode == InstallMode::Reference {
        effective_ref_pkg.as_deref()
    } else {
        None
    };
    let expected_notice_sha: Option<String> = if use_locked_pins {
        locked.notice_sha256.clone()
    } else {
        manifest_opt
            .map(|m| resolve_expected_notice_sha256(m).ok().flatten())
            .unwrap_or_else(|| locked.notice_sha256.clone())
    };
    let owner_check_mode = if is_stale_pre_upgrade {
        OwnerRegistryMode::PriorUpgrade {
            required_prior_owns: &required_prior_owns,
        }
    } else {
        OwnerRegistryMode::ExactMatch
    };
    for (path, code, message) in validate_owner_registry_conflicts(
        ws_root,
        &locked.id,
        &owner_key,
        &owner_path,
        &owner_pkg,
        locked.mode.as_str(),
        &expected_owns,
        incompatible_slice,
        owner_ref_pkg,
        expected_notice_sha.as_deref(),
        wiring,
        owner_check_mode,
    ) {
        issues.push((path, code, message));
    }

    // 6. Effective workspace MSRV compatibility & incompatible external owners scoped to `ws_root`.
    let required_msrv = if use_locked_pins {
        locked.msrv.as_str()
    } else {
        manifest_opt
            .map(|m| m.msrv.as_str())
            .unwrap_or(locked.msrv.as_str())
    };
    for message in validate_effective_workspace_msrv(ws_root, &locked.id, required_msrv, wiring) {
        issues.push((ws_cargo.clone(), "msrv_incompatible".into(), message));
    }

    if !is_stale_pre_upgrade
        && let Some(manifest) = manifest_opt
        && !manifest.incompatible_external_owners.is_empty()
    {
        let owners_slice: &[LocalOwner] = if let Some(override_owners) = local_owners_override {
            override_owners
        } else {
            let cache_key = (ws_phys.clone(), locked.target.clone());
            if !local_owners_cache.contains_key(&cache_key) {
                let scanned = workspace.scan_local_owners_in_workspace(&locked.target, ws_root)?;
                local_owners_cache.insert(cache_key.clone(), scanned);
            }
            &local_owners_cache
                .get(&cache_key)
                .expect("local owners inserted above")
                .owners
        };
        for (path, message) in validate_incompatible_external_owners(
            ws_root,
            &locked.target,
            &locked.slot,
            &owner_path,
            &locked.id,
            &manifest.incompatible_external_owners,
            owners_slice,
            wiring,
        ) {
            issues.push((path, "incompatible_owner".into(), message));
        }
    }

    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestOwnedPath<'a> = (&'a str, Option<(&'a str, Option<(u64, u64)>)>);

    fn ownership_from_normalized(
        crates: &[TestOwnedPath<'_>],
        files: &[TestOwnedPath<'_>],
    ) -> LockOwnership {
        let mut crate_entries = Vec::new();
        for &(raw, phys) in crates {
            crate_entries.push(OwnedPathEntry {
                normalized: normalize_repo_rel_path(raw),
                physical: phys.map(|(p, id)| PhysicalPathKey {
                    canonical_path: p.to_string(),
                    file_id: id,
                }),
            });
        }
        let mut file_entries = Vec::new();
        let mut file_norm_set = BTreeSet::new();
        let mut file_phys_path_set = BTreeSet::new();
        let mut file_id_set = BTreeSet::new();
        for &(raw, phys) in files {
            let normalized = normalize_repo_rel_path(raw);
            file_norm_set.insert(normalized.clone());
            let physical = phys.map(|(p, id)| {
                file_phys_path_set.insert(p.to_string());
                if let Some(fid) = id {
                    file_id_set.insert(fid);
                }
                PhysicalPathKey {
                    canonical_path: p.to_string(),
                    file_id: id,
                }
            });
            file_entries.push(OwnedPathEntry {
                normalized,
                physical,
            });
        }
        LockOwnership {
            crates: crate_entries,
            files: file_entries,
            file_norm_set,
            file_phys_path_set,
            file_id_set,
        }
    }

    #[test]
    fn overlap_validator_bounds_diagnostics_while_marking_every_colliding_row_failed() {
        let mut entries = BTreeMap::new();
        let total_keys = 80usize;
        for i in 0..total_keys {
            let key = format!("target-{i:03}::rust-observability");
            entries.insert(
                key,
                ownership_from_normalized(
                    &[("sdk/crates/shared/observability/domain", None)],
                    &[("sdk/crates/shared/observability/domain/src/lib.rs", None)],
                ),
            );
        }

        let res = validate_lock_managed_path_overlaps(&entries);
        assert_eq!(
            res.failed_keys.len(),
            total_keys,
            "every single colliding lock key must be marked failed"
        );
        assert_eq!(res.issues_by_key.len(), total_keys);
        let total_bytes: usize = res
            .issues_by_key
            .values()
            .flat_map(|msgs| msgs.iter())
            .map(String::len)
            .sum();
        assert!(
            res.issues_by_key.values().all(|msgs| !msgs.is_empty()),
            "every colliding lock row must have at least one diagnostic"
        );
        assert!(
            res.issues_by_key
                .values()
                .all(|msgs| msgs.len() <= MAX_OVERLAP_DETAILED_PER_KEY + 1),
            "per-key diagnostic count must stay bounded"
        );
        assert!(
            total_bytes <= MAX_OVERLAP_TOTAL_BYTES,
            "aggregate overlap diagnostic bytes must stay strictly <= {MAX_OVERLAP_TOTAL_BYTES} (got {total_bytes})"
        );
    }

    #[test]
    fn overlap_validator_enforces_hard_24kib_cap_across_820_isolated_colliding_keys() {
        let mut entries = BTreeMap::new();
        let pair_count = 410usize;
        let total_keys = pair_count * 2;
        for pair in 0..pair_count {
            let crate_path = format!("ws-{pair:03}/crates/shared/observability/domain");
            let file_path = format!("{crate_path}/src/lib.rs");
            entries.insert(
                format!("target-a-{pair:03}::rust-observability"),
                ownership_from_normalized(
                    &[(crate_path.as_str(), None)],
                    &[(file_path.as_str(), None)],
                ),
            );
            entries.insert(
                format!("target-b-{pair:03}::rust-observability"),
                ownership_from_normalized(
                    &[(crate_path.as_str(), None)],
                    &[(file_path.as_str(), None)],
                ),
            );
        }

        let res = validate_lock_managed_path_overlaps(&entries);
        assert_eq!(
            res.failed_keys.len(),
            total_keys,
            "ALL 820 colliding lock keys must be marked failed"
        );
        let total_bytes: usize = res
            .issues_by_key
            .values()
            .flat_map(|msgs| msgs.iter())
            .map(String::len)
            .sum();
        assert!(
            total_bytes <= MAX_OVERLAP_TOTAL_BYTES,
            "820 colliding keys must stay strictly <= {MAX_OVERLAP_TOTAL_BYTES} bytes (got {total_bytes})"
        );
        assert!(
            res.omitted_failed_keys > 0,
            "820 colliding keys must omit excess per-key strings to honor hard byte cap"
        );
    }

    #[test]
    fn streaming_overlap_check_bounds_two_keys_with_256_nested_directories() {
        let mut entries = BTreeMap::new();
        let mut nested_paths: Vec<String> = Vec::with_capacity(256);
        let mut cur = String::from("sdk");
        for i in 0..256 {
            cur.push_str(&format!("/d{i:03}"));
            nested_paths.push(cur.clone());
        }
        let crate_refs: Vec<TestOwnedPath<'_>> =
            nested_paths.iter().map(|p| (p.as_str(), None)).collect();
        entries.insert(
            "rust-sdk::block-a".into(),
            ownership_from_normalized(&crate_refs, &[]),
        );
        entries.insert(
            "rust-runtime::block-b".into(),
            ownership_from_normalized(&crate_refs, &[]),
        );

        let res = validate_lock_managed_path_overlaps(&entries);
        assert_eq!(res.failed_keys.len(), 2);
        assert_eq!(res.issues_by_key.len(), 2);
        for (key, msgs) in &res.issues_by_key {
            assert_eq!(
                msgs.len(),
                MAX_OVERLAP_DETAILED_PER_KEY + 1,
                "{key}: expected {} detailed + 1 summary, got {:?}",
                MAX_OVERLAP_DETAILED_PER_KEY,
                msgs
            );
            // Total overlapping pairs = 256 * 256 = 65536; 4 emitted -> 65532 omitted!
            assert!(
                msgs.last().unwrap().contains("65532 additional overlap(s)"),
                "{key}: expected exact omitted count 65532, got {:?}",
                msgs.last()
            );
        }
        let total_bytes: usize = res
            .issues_by_key
            .values()
            .flat_map(|msgs| msgs.iter())
            .map(String::len)
            .sum();
        assert!(
            total_bytes < 4 * 1024,
            "2 keys x 256 nested dirs must stay within a few KB (got {total_bytes} bytes)"
        );
    }

    #[test]
    fn overlap_validator_enforces_hard_byte_cap_on_32_oversize_200_byte_keys() {
        let mut entries = BTreeMap::new();
        let total_keys = 32usize;
        let long_path = format!("sdk/{}/crates/shared/observability/domain", "p".repeat(180));
        let long_file = format!("{long_path}/src/lib.rs");
        for i in 0..total_keys {
            let key = format!("target-{i:02}-{}::rust-observability", "k".repeat(180));
            assert!(key.len() >= 200);
            entries.insert(
                key,
                ownership_from_normalized(
                    &[(long_path.as_str(), None)],
                    &[(long_file.as_str(), None)],
                ),
            );
        }

        let res = validate_lock_managed_path_overlaps(&entries);
        assert_eq!(
            res.failed_keys.len(),
            total_keys,
            "all 32 colliding oversize keys must be marked failed"
        );
        assert!(res.issues_by_key.values().all(|msgs| !msgs.is_empty()));
        let total_bytes: usize = res
            .issues_by_key
            .values()
            .flat_map(|msgs| msgs.iter())
            .map(String::len)
            .sum();
        assert!(
            total_bytes <= MAX_OVERLAP_TOTAL_BYTES,
            "32 colliding 200-byte keys must stay strictly <= {MAX_OVERLAP_TOTAL_BYTES} bytes (got {total_bytes})"
        );
    }

    #[test]
    fn pre_normalized_overlap_preserves_distinct_whitespace_paths_and_detects_physical_aliases() {
        // Distinct trailing whitespace directories (`"sdk "` vs `"sdk"`) MUST NOT overlap logically
        // when their physical targets differ!
        let mut distinct = BTreeMap::new();
        distinct.insert(
            "rust-sdk::rust-observability".into(),
            ownership_from_normalized(
                &[(
                    "sdk/crates/shared/observability/domain",
                    Some(("/repo/sdk/crates/shared/observability/domain", Some((1, 1)))),
                )],
                &[],
            ),
        );
        distinct.insert(
            "rust-runtime::rust-observability".into(),
            ownership_from_normalized(
                &[(
                    "sdk /crates/shared/observability/domain",
                    Some((
                        "/repo/sdk /crates/shared/observability/domain",
                        Some((1, 2)),
                    )),
                )],
                &[],
            ),
        );
        assert!(
            validate_lock_managed_path_overlaps(&distinct)
                .failed_keys
                .is_empty()
        );

        // Distinct logical casing (`sdk` vs `SDK`) sharing the same physical path key MUST overlap!
        let mut alias_entries = BTreeMap::new();
        alias_entries.insert(
            "rust-sdk::rust-observability".into(),
            ownership_from_normalized(
                &[(
                    "sdk/crates/shared/observability/domain",
                    Some(("/private/repo/sdk/crates/shared/observability/domain", None)),
                )],
                &[(
                    "sdk/crates/shared/observability/domain/src/lib.rs",
                    Some((
                        "/private/repo/sdk/crates/shared/observability/domain/src/lib.rs",
                        Some((1, 42)),
                    )),
                )],
            ),
        );
        alias_entries.insert(
            "rust-runtime::rust-observability".into(),
            ownership_from_normalized(
                &[(
                    "SDK/crates/shared/observability/domain",
                    Some(("/private/repo/sdk/crates/shared/observability/domain", None)),
                )],
                &[(
                    "SDK/crates/shared/observability/domain/src/lib.rs",
                    Some((
                        "/private/repo/sdk/crates/shared/observability/domain/src/lib.rs",
                        Some((1, 42)),
                    )),
                )],
            ),
        );
        let alias_overlaps = validate_lock_managed_path_overlaps(&alias_entries);
        assert_eq!(alias_overlaps.failed_keys.len(), 2);
    }

    #[test]
    fn cargo_git_url_validator_matches_cargo_url_requirements() {
        for valid in [
            "https://github.com/OpenGigantic/hachi-clock.git",
            "http://example.com/org/repo.git",
            "ssh://git@github.com/org/repo.git",
            "ssh://user@host:22/repo.git",
            "git://github.com/org/repo.git",
            "file:///abs/path/to/repo",
            "file:///C:/repo",
            "file://localhost/abs/path",
            "file:///abs/path%20with%20space",
            "https://192.0.2.1/org/repo.git",
            "https://192.0.2.1./org/repo.git",
            "https://127.1/org/repo.git",
            "https://0x7f.0.0.1/org/repo.git",
            "https://0177.0.0.1/org/repo.git",
            "https://[2001:db8::1]/org/repo.git",
            "https://[2001:db8::1]:8443/org/repo.git",
            "https://[::ffff:192.0.2.1]/org/repo.git",
            "https://[::1]:8080/repo.git",
            "https://git.example/org/repo.git",
            "https://git.example./org/repo.git",
            "https://git.0xzz/org/repo.git",
            "https://user:pass@example.com:443/repo.git?ref=main#frag",
        ] {
            assert!(
                validate_cargo_git_url(valid).is_ok(),
                "expected valid git URL {valid:?}, got {:?}",
                validate_cargo_git_url(valid)
            );
        }

        for invalid in [
            "",
            "   ",
            "/abs/path/to/repo",
            "relative/path/to/repo",
            "https://example.com/with space.git",
            "https://example .com/repo.git",
            "https://example.com/repo\t.git",
            "https://example.com/repo\n.git",
            "git@github.com:org/repo.git",
            "foo:bar",
            "ftp://example.com/repo.git",
            "https://",
            "https:///path",
            "https://example.com:notaport/repo.git",
            "https://example.com:65536/repo.git",
            "file://",
            "file:///",
            "file://relative/path",
            "https://[::1/repo.git",
            "https://192.0.2.999/org/repo.git",
            "https://192.0.2.999./org/repo.git",
            "https://[2001:db8]/org/repo.git",
            "https://[2001:db8::1%25eth0]/org/repo.git",
            "https://git.123/org/repo.git",
            "https://git.123./org/repo.git",
            "https://git.0x1/org/repo.git",
            "https://git.08/org/repo.git",
            "https://08.0.0.1/org/repo.git",
            "https://0x100.0.0.1/org/repo.git",
            "https://1.2.3.4.5/org/repo.git",
            "https://99999999999999/org/repo.git",
            "https://example..com/org/repo.git",
            "https://.example.com/org/repo.git",
            "https://-bad.example/org/repo.git",
            "https://bad-.example/org/repo.git",
        ] {
            assert!(
                validate_cargo_git_url(invalid).is_err(),
                "expected invalid git URL {invalid:?} to be rejected"
            );
        }
    }

    #[test]
    fn default_members_diagnostics_stay_strictly_bounded_for_32_dirs_and_32_globs() {
        let mut wiring = WorkspaceWiringSnapshot::default();
        wiring.workspace_members.push("app".into());
        for g in 0..32 {
            let pat = format!("dirs/d*{g:02}*");
            wiring.workspace_default_member_globs.push(pat.clone());
            wiring
                .workspace_default_member_glob_raw_hits
                .insert(pat, 32);
        }
        for d in 0..32 {
            wiring.workspace_default_member_matched_dirs.insert(
                format!("dirs/dir_{d:02}"),
                wiring.workspace_default_member_globs[0].clone(),
            );
        }

        let issues = validate_workspace_default_members("sdk", &wiring, &[], &[]);
        assert!(
            issues.len() <= MAX_DEFAULT_MEMBER_ISSUES + 1,
            "too many default-members diagnostics: {}",
            issues.len()
        );
        let total_bytes: usize = issues.iter().map(|(_, m)| m.len()).sum();
        assert!(
            total_bytes <= MAX_DEFAULT_MEMBER_DIAG_BYTES,
            "default-members diagnostics exceeded {MAX_DEFAULT_MEMBER_DIAG_BYTES} bytes: {total_bytes}"
        );
        assert!(
            issues
                .last()
                .unwrap()
                .1
                .contains("additional [workspace].default-members diagnostics omitted"),
            "expected omitted count summary: {:?}",
            issues.last()
        );
    }

    #[test]
    fn overlap_hardlink_count_is_symmetric_and_non_colliding_rows_do_not_starve_detailed_messages()
    {
        // 1. Hardlink symmetry: key A owns two hardlinks `x/a`, `x/b` to inode (7, 99) and key B
        //    owns one hardlink `y/c` to inode (7, 99). Both key orderings MUST report the exact
        //    same shared file count (1 distinct shared physical file).
        let own_two = ownership_from_normalized(
            &[],
            &[
                ("x/a.rs", Some(("/repo/x/a.rs", Some((7, 99))))),
                ("x/b.rs", Some(("/repo/x/b.rs", Some((7, 99))))),
            ],
        );
        let own_one =
            ownership_from_normalized(&[], &[("y/c.rs", Some(("/repo/y/c.rs", Some((7, 99)))))]);

        let mut forward = BTreeMap::new();
        forward.insert("a-key::block".into(), own_two.clone());
        forward.insert("b-key::block".into(), own_one.clone());
        let res_fwd = validate_lock_managed_path_overlaps(&forward);

        let mut reverse = BTreeMap::new();
        reverse.insert("a-key::block".into(), own_one);
        reverse.insert("b-key::block".into(), own_two);
        let res_rev = validate_lock_managed_path_overlaps(&reverse);

        for (label, res) in [("forward", &res_fwd), ("reverse", &res_rev)] {
            assert_eq!(res.failed_keys.len(), 2, "{label}");
            let msg = &res.issues_by_key["a-key::block"][0];
            assert!(
                msg.contains("both own 1 managed file(s)"),
                "{label}: expected symmetric count 1, got: {msg}"
            );
        }

        // 2. Two colliding rows inside 200 total lock rows (198 clean non-colliding rows) MUST
        //    still receive their full detailed overlap messages (never starved by reserving
        //    summary budget for non-colliding rows!).
        let mut sparse = BTreeMap::new();
        for i in 0..198usize {
            let dir = format!("ws-{i:03}/crates/shared/clock/domain");
            let file = format!("{dir}/src/lib.rs");
            sparse.insert(
                format!("clean-{i:03}::rust-clock"),
                ownership_from_normalized(&[(dir.as_str(), None)], &[(file.as_str(), None)]),
            );
        }
        sparse.insert(
            "z-conflict-1::rust-observability".into(),
            ownership_from_normalized(
                &[("shared-ws/crates/shared/observability/domain", None)],
                &[],
            ),
        );
        sparse.insert(
            "z-conflict-2::rust-observability".into(),
            ownership_from_normalized(
                &[("shared-ws/crates/shared/observability/domain", None)],
                &[],
            ),
        );

        let sparse_res = validate_lock_managed_path_overlaps(&sparse);
        assert_eq!(sparse_res.failed_keys.len(), 2);
        for key in [
            "z-conflict-1::rust-observability",
            "z-conflict-2::rust-observability",
        ] {
            let msgs = &sparse_res.issues_by_key[key];
            assert_eq!(msgs.len(), 1, "{key}: {msgs:?}");
            assert!(
                msgs[0].contains("both claim managed crate path"),
                "{key}: expected full detailed message, not omitted summary: {:?}",
                msgs
            );
        }
    }

    #[test]
    fn cargo_git_url_validates_idna_punycode_labels() {
        for valid in [
            "https://xn--bcher-kva.example/org/repo.git",
            "https://XN--BCHER-KVA.example/org/repo.git",
            "https://xn--caf-dma.example/org/repo.git",
            "https://xn--d1acufc.example/org/repo.git",
            "https://xn--4ca.example/org/repo.git",
            "https://xn--ls8h.example/org/repo.git",
            "https://xn--fsq.example/org/repo.git",
        ] {
            assert!(
                validate_cargo_git_url(valid).is_ok(),
                "expected valid Punycode git URL {valid:?}, got {:?}",
                validate_cargo_git_url(valid)
            );
        }
        for invalid in [
            "https://xn--a.example/org/repo.git",
            "https://xn--abc.example/org/repo.git",
            "https://xn--.example/org/repo.git",
            "https://xn--123.example/org/repo.git",
            "https://xn--abc-.example/org/repo.git",
            "https://xn---a.example/org/repo.git",
            "https://xn--0.example/org/repo.git",
            "https://xn--a-0.example/org/repo.git",
            "https://xn--bcher-kvb.example/org/repo.git",
            "https://xn--3ba.example/org/repo.git",
            "https://xn--1ba.example/org/repo.git",
            "https://xn--u-ccb.example/org/repo.git",
        ] {
            assert!(
                validate_cargo_git_url(invalid).is_err(),
                "expected invalid Punycode git URL {invalid:?} to be rejected"
            );
        }
    }

    #[test]
    fn resolve_edge_crate_name_ignores_local_package_override_when_workspace_true() {
        let mut wiring = WorkspaceWiringSnapshot::default();
        wiring.workspace_dep_keys.insert(
            "helper".into(),
            WorkspaceDepObserved {
                version: Some("0.1".into()),
                package_alias: Some("tracing".into()),
                ..Default::default()
            },
        );
        wiring.workspace_dep_keys.insert(
            "plain_ws".into(),
            WorkspaceDepObserved {
                version: Some("0.1".into()),
                ..Default::default()
            },
        );

        let inherited_with_stale_pkg = CrateDepObserved {
            key: "helper".into(),
            workspace: true,
            package_alias: Some("other".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_edge_crate_name(&inherited_with_stale_pkg, &wiring),
            "tracing"
        );

        let inherited_plain_with_stale_pkg = CrateDepObserved {
            key: "plain_ws".into(),
            workspace: true,
            package_alias: Some("other".into()),
            ..Default::default()
        };
        assert_eq!(
            resolve_edge_crate_name(&inherited_plain_with_stale_pkg, &wiring),
            "plain-ws"
        );

        let direct_with_pkg = CrateDepObserved {
            key: "helper".into(),
            workspace: false,
            package_alias: Some("other".into()),
            ..Default::default()
        };
        assert_eq!(resolve_edge_crate_name(&direct_with_pkg, &wiring), "other");
    }

    #[test]
    fn missing_inherited_dep_and_ancestor_selector_diagnostics_stay_strictly_bounded() {
        use crate::ports::AncestorWorkspaceObserved;

        let mut wiring = WorkspaceWiringSnapshot::default();
        let mut edges = Vec::new();
        for i in 0..128 {
            edges.push(CrateDepObserved {
                key: format!("missing_dep_{i:03}_{}", "x".repeat(64)),
                workspace: true,
                ..Default::default()
            });
        }
        wiring.crate_dep_edges.insert("app".into(), edges);

        let missing_issues = validate_missing_workspace_dependencies("sdk", &wiring);
        assert!(missing_issues.len() <= MAX_BOUNDED_DIAG_ISSUES + 1);
        let missing_bytes: usize = missing_issues.iter().map(|(_, m)| m.len()).sum();
        assert!(
            missing_bytes <= MAX_BOUNDED_DIAG_BYTES,
            "128 missing inherited deps exceeded {MAX_BOUNDED_DIAG_BYTES} bytes: {missing_bytes}"
        );
        assert!(
            missing_issues
                .last()
                .unwrap()
                .1
                .contains("additional missing inherited workspace dependency diagnostics omitted"),
            "expected omitted summary: {:?}",
            missing_issues.last()
        );

        let mut anc_wiring = WorkspaceWiringSnapshot::default();
        let mut unparsed = Vec::new();
        for i in 0..16 {
            unparsed.push(format!("../bad_{i:02}_{}", "z".repeat(120)));
        }
        anc_wiring
            .ancestor_workspaces
            .push(AncestorWorkspaceObserved {
                ancestor_root: ".".into(),
                child_rel_in_ancestor: "sdk".into(),
                unparsed_member_patterns: unparsed,
                unparsed_member_patterns_omitted: 56,
                ..Default::default()
            });
        let anc_issues = validate_enclosing_ancestor_workspace_captures(
            "sdk",
            &anc_wiring,
            &BTreeSet::new(),
            "rust-clock",
        );
        assert!(anc_issues.len() <= MAX_BOUNDED_DIAG_ISSUES + 1);
        let anc_bytes: usize = anc_issues.iter().map(|(_, m)| m.len()).sum();
        assert!(
            anc_bytes <= MAX_BOUNDED_DIAG_BYTES,
            "72 unsupported ancestor selectors exceeded {MAX_BOUNDED_DIAG_BYTES} bytes: {anc_bytes}"
        );
        assert!(
            anc_issues
                .last()
                .unwrap()
                .1
                .contains("additional enclosing ancestor workspace diagnostics omitted"),
            "expected omitted summary: {:?}",
            anc_issues.last()
        );
    }

    #[test]
    fn saturated_file_overlap_fast_path_preserves_exact_failure_set_and_byte_cap() {
        let mut entries = BTreeMap::new();
        let shared_files: Vec<String> = (0..64)
            .map(|i| format!("sdk/crates/shared/observability/domain/src/f{i:03}.rs"))
            .collect();
        let file_refs: Vec<TestOwnedPath<'_>> =
            shared_files.iter().map(|p| (p.as_str(), None)).collect();
        for i in 0..48usize {
            entries.insert(
                format!("target-{i:02}::rust-observability"),
                ownership_from_normalized(&[], &file_refs),
            );
        }

        let res = validate_lock_managed_path_overlaps(&entries);
        assert_eq!(res.failed_keys.len(), 48);
        let total_bytes: usize = res
            .issues_by_key
            .values()
            .flat_map(|msgs| msgs.iter())
            .map(String::len)
            .sum();
        assert!(
            total_bytes <= MAX_OVERLAP_TOTAL_BYTES,
            "saturated file overlaps exceeded {MAX_OVERLAP_TOTAL_BYTES} bytes: {total_bytes}"
        );
        // Every pair of 48 keys collides on files: each key has 47 colliding peers.
        for key in entries.keys() {
            let msgs = res.issues_by_key.get(key).unwrap();
            assert!(!msgs.is_empty(), "{key} missing diagnostic");
        }
    }

    #[test]
    fn workspace_inheritance_validates_edition_msrv_targets_and_edition_2024_deprecations() {
        // 1. Workspace-level numeric edition and numeric/malformed rust-version fail closed.
        let mut ws_bad = WorkspaceWiringSnapshot::default();
        ws_bad.workspace_package.has_edition = true;
        ws_bad.workspace_package.invalid_edition = true;
        ws_bad.workspace_package.has_rust_version = true;
        ws_bad.workspace_package.invalid_rust_version = true;
        let ws_issues = validate_all_workspace_inheritance("sdk", &ws_bad);
        assert!(
            ws_issues
                .iter()
                .any(|(_, m)| m.contains("[workspace.package].edition")),
            "{ws_issues:?}"
        );
        assert!(
            ws_issues
                .iter()
                .any(|(_, m)| m.contains("[workspace.package].rust-version")),
            "{ws_issues:?}"
        );

        let mut ws_bad_msrv_str = WorkspaceWiringSnapshot::default();
        ws_bad_msrv_str.workspace_package.has_rust_version = true;
        ws_bad_msrv_str.workspace_package.rust_version = Some("^1.89".to_string());
        let ws_str_issues = validate_all_workspace_inheritance("sdk", &ws_bad_msrv_str);
        assert!(
            ws_str_issues
                .iter()
                .any(|(_, m)| m.contains("[workspace.package].rust-version '^1.89'")),
            "{ws_str_issues:?}"
        );

        // 2. Member-level invalid edition, numeric rust-version, missing target name, and
        //    Edition 2024 deprecated fields fail closed.
        let mut member_bad = WorkspaceWiringSnapshot::default();
        member_bad.crate_packages.insert(
            "examples/sample".to_string(),
            CratePackageObserved {
                name: Some("sample".to_string()),
                edition: Some("2023".to_string()),
                invalid_rust_version: true,
                invalid_target_declarations: vec![
                    "[[bin]] target entry #0 is missing required `name` field".to_string(),
                ],
                ..Default::default()
            },
        );
        let m_issues = validate_all_workspace_inheritance("sdk", &member_bad);
        assert!(
            m_issues
                .iter()
                .any(|(_, m)| m.contains("unsupported Rust edition '2023'")),
            "{m_issues:?}"
        );
        assert!(
            m_issues
                .iter()
                .any(|(_, m)| m.contains("[package].rust-version")),
            "{m_issues:?}"
        );
        assert!(
            m_issues
                .iter()
                .any(|(_, m)| m.contains("missing required `name` field")),
            "{m_issues:?}"
        );

        // 3. Edition 2024 deprecated target keys & [project] fail in 2024, pass in 2021 & omitted.
        let base_dep_pkg = CratePackageObserved {
            name: Some("sample".to_string()),
            uses_deprecated_project_section: true,
            deprecated_2024_target_fields: vec![
                "[lib].crate_type (use `crate-type`)".to_string(),
                "[lib].proc_macro (use `proc-macro`)".to_string(),
            ],
            ..Default::default()
        };
        let mut ed2024 = WorkspaceWiringSnapshot::default();
        ed2024.crate_packages.insert(
            "examples/sample".to_string(),
            CratePackageObserved {
                edition: Some("2024".to_string()),
                ..base_dep_pkg.clone()
            },
        );
        let e24_issues = validate_all_workspace_inheritance("sdk", &ed2024);
        assert!(
            e24_issues.iter().any(|(_, m)| m.contains("[project]")),
            "{e24_issues:?}"
        );
        assert!(
            e24_issues
                .iter()
                .any(|(_, m)| m.contains("[lib].crate_type")),
            "{e24_issues:?}"
        );
        assert!(
            e24_issues
                .iter()
                .any(|(_, m)| m.contains("[lib].proc_macro")),
            "{e24_issues:?}"
        );

        for control_edition in [Some("2021"), Some("2018"), Some("2015"), None] {
            let mut ctrl = WorkspaceWiringSnapshot::default();
            ctrl.crate_packages.insert(
                "examples/sample".to_string(),
                CratePackageObserved {
                    edition: control_edition.map(str::to_string),
                    ..base_dep_pkg.clone()
                },
            );
            let ctrl_issues = validate_all_workspace_inheritance("sdk", &ctrl);
            assert!(
                ctrl_issues.is_empty(),
                "edition {control_edition:?} control must allow pre-2024 keys: {ctrl_issues:?}"
            );
        }
    }

    #[test]
    fn lock_row_mode_and_reference_structure_rejects_corruptions_and_accepts_valid_rows() {
        use blocks_domain::model::{CatalogSourceKind, UpdatePolicy};

        let base_copy = LockedBlock {
            id: "test-clock".into(),
            version: "0.1.0".into(),
            manifest_sha256: "a".repeat(64),
            target: "rust-sdk".into(),
            workspace_root: "sdk".into(),
            slot: "clock".into(),
            capability: "clock".into(),
            mode: InstallMode::Copy,
            used_kernel_port: false,
            license: "Apache-2.0".into(),
            msrv: "1.89".into(),
            source_kind: CatalogSourceKind::External,
            repo: "https://example.com/clock.git".into(),
            tag: "v0.1.0".into(),
            rev: "1".repeat(40),
            distribution_tree_sha256: "b".repeat(64),
            templates_tree_sha256: "c".repeat(64),
            notice_sha256: None,
            update_policy: UpdatePolicy::Pinned,
            reference_package: None,
            reference_version: None,
            reference_source_kind: None,
            reference_git_url: None,
            reference_default_features: None,
            reference_features: vec![],
            target_gated_features: BTreeMap::new(),
            installed_members: vec![
                "crates/shared/clock/domain".into(),
                "crates/shared/clock/infrastructure".into(),
            ],
            owner_key: "clock-infrastructure".into(),
            owner_crate_path: "crates/shared/clock/infrastructure".into(),
            owner_package: "shared-clock-infrastructure".into(),
            files: vec![],
        };
        assert!(
            validate_lock_row_mode_and_reference_structure("rust-sdk::test-clock", &base_copy)
                .is_empty()
        );

        let mut copy_with_ref_kind = base_copy.clone();
        copy_with_ref_kind.reference_source_kind = Some("version".into());
        assert!(
            !validate_lock_row_mode_and_reference_structure(
                "rust-sdk::test-clock",
                &copy_with_ref_kind
            )
            .is_empty()
        );

        let base_ref_ver = LockedBlock {
            mode: InstallMode::Reference,
            reference_package: Some("hachi-clock".into()),
            reference_version: Some("0.1.0".into()),
            reference_source_kind: Some("version".into()),
            reference_git_url: None,
            reference_default_features: Some(false),
            ..base_copy.clone()
        };
        assert!(
            validate_lock_row_mode_and_reference_structure(
                "rust-runtime::test-clock",
                &base_ref_ver
            )
            .is_empty()
        );

        let mut ver_with_git_url = base_ref_ver.clone();
        ver_with_git_url.reference_git_url = Some("https://example.com/clock.git".into());
        assert!(
            !validate_lock_row_mode_and_reference_structure(
                "rust-runtime::test-clock",
                &ver_with_git_url
            )
            .is_empty()
        );

        let mut missing_pkg = base_ref_ver.clone();
        missing_pkg.reference_package = None;
        assert!(
            !validate_lock_row_mode_and_reference_structure(
                "rust-runtime::test-clock",
                &missing_pkg
            )
            .is_empty()
        );

        let mut missing_df = base_ref_ver.clone();
        missing_df.reference_default_features = None;
        assert!(
            !validate_lock_row_mode_and_reference_structure(
                "rust-runtime::test-clock",
                &missing_df
            )
            .is_empty()
        );

        let base_ref_git = LockedBlock {
            reference_source_kind: Some("git-rev".into()),
            reference_git_url: Some("https://example.com/clock.git".into()),
            ..base_ref_ver.clone()
        };
        assert!(
            validate_lock_row_mode_and_reference_structure(
                "rust-runtime::test-clock",
                &base_ref_git
            )
            .is_empty()
        );

        let mut git_missing_url = base_ref_git;
        git_missing_url.reference_git_url = None;
        assert!(
            !validate_lock_row_mode_and_reference_structure(
                "rust-runtime::test-clock",
                &git_missing_url
            )
            .is_empty()
        );
    }

    #[test]
    fn reference_package_semver_downgrade_guard_rejects_older_and_allows_equal_or_newer() {
        use blocks_domain::model::{
            BlockAvailability, BlockProvenance, BlockRole, CatalogSourceKind, ReferenceSpec,
            UpdatePolicy,
        };

        let locked = LockedBlock {
            id: "test-clock".into(),
            version: "0.1.0".into(),
            manifest_sha256: "a".repeat(64),
            target: "rust-runtime".into(),
            workspace_root: "runtime".into(),
            slot: "clock".into(),
            capability: "clock".into(),
            mode: InstallMode::Reference,
            used_kernel_port: false,
            license: "Apache-2.0".into(),
            msrv: "1.89".into(),
            source_kind: CatalogSourceKind::External,
            repo: "https://example.com/clock.git".into(),
            tag: "v0.1.0".into(),
            rev: "1".repeat(40),
            distribution_tree_sha256: "b".repeat(64),
            templates_tree_sha256: "c".repeat(64),
            notice_sha256: None,
            update_policy: UpdatePolicy::Pinned,
            reference_package: Some("hachi-clock".into()),
            reference_version: Some("0.1.0".into()),
            reference_source_kind: Some("version".into()),
            reference_git_url: None,
            reference_default_features: Some(false),
            reference_features: vec![],
            target_gated_features: BTreeMap::new(),
            installed_members: vec![],
            owner_key: "clock-infrastructure".into(),
            owner_crate_path: "crates/shared/clock/infrastructure".into(),
            owner_package: "shared-clock-infrastructure".into(),
            files: vec![],
        };

        let make_manifest = |pkg_ver: &str| BlockManifest {
            schema_version: 1,
            id: "test-clock".into(),
            version: "0.1.1".into(),
            manifest_sha256: "d".repeat(64),
            title: "Test Clock".into(),
            summary: "Clock".into(),
            category: "time".into(),
            capability: "clock".into(),
            language: "rust".into(),
            layer: "infrastructure".into(),
            role: BlockRole::Adapter,
            provider: "hachi-clock".into(),
            targets: vec!["rust-runtime".into()],
            target_slots: BTreeMap::new(),
            msrv: "1.89".into(),
            license: "Apache-2.0".into(),
            availability: BlockAvailability::Installable,
            features: vec![],
            tags: vec![],
            requires_blocks: vec![],
            wraps_external: vec![],
            incompatible_external_owners: vec![],
            supported_modes: vec![InstallMode::Reference],
            default_mode: InstallMode::Reference,
            reuse_kernel_port: false,
            provenance: BlockProvenance {
                source_kind: CatalogSourceKind::External,
                source_root: None,
                repo: "https://example.com/clock.git".into(),
                subdir: ".".into(),
                tag: "v0.1.1".into(),
                rev: "2".repeat(40),
                distribution_tree_sha256: "e".repeat(64),
                templates_dir: "templates/test-clock".into(),
                templates_tree_sha256: "f".repeat(64),
                notice_path: String::new(),
                update_policy: UpdatePolicy::Pinned,
            },
            reference: Some(ReferenceSpec {
                package_name: "hachi-clock".into(),
                package_version: pkg_ver.into(),
                default_features: false,
                optional_features: vec![],
                target_gated_features: BTreeMap::new(),
                facade_files: vec![],
                kernel_facade_files: vec![],
            }),
            port_copy_files: vec![],
            copy_files: vec![],
            kernel_copy_files: vec![],
            template_files: vec![],
            distribution_files: vec![],
        };

        for older in ["0.0.9", "0.1.0-rc.1"] {
            let res = validate_reference_package_not_downgraded(
                "rust-runtime::test-clock",
                &locked,
                &make_manifest(older),
            );
            assert!(
                matches!(res, Some(("reference_package_downgrade", _))),
                "expected reference_package_downgrade for {older}, got {res:?}"
            );
        }
        for allowed in ["0.1.0", "0.1.1", "0.2.0"] {
            assert!(
                validate_reference_package_not_downgraded(
                    "rust-runtime::test-clock",
                    &locked,
                    &make_manifest(allowed),
                )
                .is_none(),
                "expected {allowed} to be allowed"
            );
        }

        // Missing or invalid locked `reference_version` MUST fail closed instead of returning None.
        let mut missing_ver = locked.clone();
        missing_ver.reference_version = None;
        assert!(matches!(
            validate_reference_package_not_downgraded(
                "rust-runtime::test-clock",
                &missing_ver,
                &make_manifest("0.1.1"),
            ),
            Some(("corrupted_lock_row", _))
        ));
        let mut bad_ver = locked.clone();
        bad_ver.reference_version = Some("not-a-semver".into());
        assert!(matches!(
            validate_reference_package_not_downgraded(
                "rust-runtime::test-clock",
                &bad_ver,
                &make_manifest("0.1.1"),
            ),
            Some(("invalid_lock_semver", _))
        ));
    }

    #[test]
    fn tree_digest_validation_and_prior_owner_upgrade_check_enforce_strict_invariants() {
        use crate::ports::OwnerEntryObserved;
        use blocks_domain::model::{CatalogSourceKind, UpdatePolicy};
        let mut locked = LockedBlock {
            id: "test-obs".into(),
            version: "0.1.0".into(),
            manifest_sha256: "a".repeat(64),
            target: "rust-sdk".into(),
            workspace_root: "sdk".into(),
            slot: "observability".into(),
            capability: "observability".into(),
            mode: InstallMode::Reference,
            used_kernel_port: false,
            license: "Apache-2.0".into(),
            msrv: "1.89".into(),
            source_kind: CatalogSourceKind::External,
            repo: "https://example.com/obs.git".into(),
            tag: "v0.1.0".into(),
            rev: "1".repeat(40),
            distribution_tree_sha256: "b".repeat(64),
            templates_tree_sha256: "c".repeat(64),
            notice_sha256: Some("d".repeat(64)),
            update_policy: UpdatePolicy::Pinned,
            reference_package: Some("hachi-observability".into()),
            reference_version: Some("0.1.0".into()),
            reference_source_kind: Some("version".into()),
            reference_git_url: None,
            reference_default_features: Some(false),
            reference_features: vec![],
            target_gated_features: BTreeMap::new(),
            installed_members: vec!["crates/shared/observability/infrastructure".into()],
            owner_key: "observability-infrastructure".into(),
            owner_crate_path: "crates/shared/observability/infrastructure".into(),
            owner_package: "shared-observability-infrastructure".into(),
            files: vec![],
        };
        assert!(validate_lock_row_tree_digests("rust-sdk::test-obs", &locked, None).is_empty());

        locked.distribution_tree_sha256 = "bad".into();
        assert!(
            validate_lock_row_tree_digests("rust-sdk::test-obs", &locked, None)
                .iter()
                .any(|(c, _)| *c == "invalid_lock_sha256")
        );
        locked.distribution_tree_sha256 = String::new();
        assert!(
            validate_lock_row_tree_digests("rust-sdk::test-obs", &locked, None)
                .iter()
                .any(|(c, _)| *c == "invalid_lock_sha256")
        );
        locked.distribution_tree_sha256 = "b".repeat(64);
        locked.templates_tree_sha256 = "bad".into();
        assert!(
            validate_lock_row_tree_digests("rust-sdk::test-obs", &locked, None)
                .iter()
                .any(|(c, _)| *c == "invalid_lock_sha256")
        );

        // PriorUpgrade permits adding a new `wraps_external` crate (`tracing-subscriber`) in 0.1.1
        // while rejecting missing prior reference ownership or foreign injected entries.
        let mut wiring = WorkspaceWiringSnapshot::default();
        wiring.owner_entries.insert(
            "observability-infrastructure".into(),
            OwnerEntryObserved {
                is_legacy_array: false,
                crate_path: Some("crates/shared/observability/infrastructure".into()),
                package: Some("shared-observability-infrastructure".into()),
                block_id: Some("test-obs".into()),
                mode: Some("reference".into()),
                notice_sha256: Some("d".repeat(64)),
                owns_external: vec!["hachi-observability".into(), "tracing".into()],
                legacy_external: vec![],
                has_legacy_external_key: false,
            },
        );
        let new_expected: BTreeSet<String> = [
            "hachi-observability".into(),
            "tracing".into(),
            "tracing-subscriber".into(),
        ]
        .into_iter()
        .collect();
        let req_prior: BTreeSet<String> = ["hachi-observability".into()].into_iter().collect();

        assert!(
            validate_owner_registry_conflicts(
                "sdk",
                "test-obs",
                "observability-infrastructure",
                "crates/shared/observability/infrastructure",
                "shared-observability-infrastructure",
                "reference",
                &new_expected,
                &[],
                Some("hachi-observability"),
                Some(&"d".repeat(64)),
                &wiring,
                OwnerRegistryMode::PriorUpgrade {
                    required_prior_owns: &req_prior,
                },
            )
            .is_empty()
        );

        // Removing required prior reference package MUST fail PriorUpgrade.
        wiring
            .owner_entries
            .get_mut("observability-infrastructure")
            .unwrap()
            .owns_external = vec!["tracing".into()];
        assert!(
            !validate_owner_registry_conflicts(
                "sdk",
                "test-obs",
                "observability-infrastructure",
                "crates/shared/observability/infrastructure",
                "shared-observability-infrastructure",
                "reference",
                &new_expected,
                &[],
                Some("hachi-observability"),
                Some(&"d".repeat(64)),
                &wiring,
                OwnerRegistryMode::PriorUpgrade {
                    required_prior_owns: &req_prior,
                },
            )
            .is_empty()
        );
    }
}
