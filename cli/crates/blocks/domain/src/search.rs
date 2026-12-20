//! Local-owner-first discovery + bounded semantic/deterministic search with folded exclusions.

use crate::model::{
    BlockAvailability, BlockRole, CatalogIndexEntry, CatalogSnapshot, InstallMode, LocalOwner,
    WorkspaceLocalView,
};
use crate::semver::msrv_compatible;
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct SearchQuery {
    pub query: String,
    pub target: Option<String>,
    pub language: Option<String>,
    pub layer: Option<String>,
    pub role: Option<BlockRole>,
    pub provider: Option<String>,
    pub msrv: Option<String>,
    pub license_allowlist: Vec<String>,
    pub mode: Option<InstallMode>,
    pub installable_only: bool,
    pub required_features: Vec<String>,
    pub cursor: Option<String>,
    pub limit: usize,
    pub max_bytes: usize,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            query: String::new(),
            target: None,
            language: None,
            layer: None,
            role: None,
            provider: None,
            msrv: None,
            license_allowlist: Vec::new(),
            mode: None,
            installable_only: false,
            required_features: Vec::new(),
            cursor: None,
            limit: Self::DEFAULT_LIMIT,
            max_bytes: Self::DEFAULT_MAX_BYTES,
        }
    }
}

impl SearchQuery {
    pub const DEFAULT_LIMIT: usize = 10;
    pub const MIN_LIMIT: usize = 1;
    pub const MAX_LIMIT: usize = 100;
    pub const DEFAULT_MAX_BYTES: usize = 16_384;
    pub const MIN_MAX_BYTES: usize = 1_024;
    pub const MAX_MAX_BYTES: usize = 65_536;

    pub fn validate(&self) -> Result<()> {
        if !(Self::MIN_LIMIT..=Self::MAX_LIMIT).contains(&self.limit) {
            return Err(HachiError::InvalidArgument(format!(
                "limit must be in {}..={} (got {})",
                Self::MIN_LIMIT,
                Self::MAX_LIMIT,
                self.limit
            )));
        }
        if !(Self::MIN_MAX_BYTES..=Self::MAX_MAX_BYTES).contains(&self.max_bytes) {
            return Err(HachiError::InvalidArgument(format!(
                "max_bytes must be in {}..={} (got {})",
                Self::MIN_MAX_BYTES,
                Self::MAX_MAX_BYTES,
                self.max_bytes
            )));
        }
        Ok(())
    }

    /// Canonical serialized filter/query key used to bind continuation cursors to the exact search.
    pub fn canonical_scope_key(
        &self,
        catalog_snapshot: &str,
        local_view: &WorkspaceLocalView,
        installed_ids: &BTreeSet<String>,
    ) -> String {
        let mut licenses = self.license_allowlist.clone();
        licenses.sort();
        let mut features = self.required_features.clone();
        features.sort();
        let mut owners: Vec<String> = local_view
            .owners
            .iter()
            .map(|o| {
                format!(
                    "{}:{}:{}:{}:{}",
                    o.target,
                    o.slot,
                    o.layer,
                    o.crate_path,
                    o.owns_external.join(",")
                )
            })
            .collect();
        owners.sort();
        let installed: Vec<&str> = installed_ids.iter().map(String::as_str).collect();
        format!(
            "snap={catalog_snapshot}|q={}|t={}|lang={}|layer={}|role={}|prov={}|msrv={}|lic={}|mode={}|inst={}|feat={}|k={}|owners={}|lock={}",
            self.query.trim().to_ascii_lowercase(),
            self.target.as_deref().unwrap_or(""),
            self.language.as_deref().unwrap_or("").to_ascii_lowercase(),
            self.layer.as_deref().unwrap_or("").to_ascii_lowercase(),
            self.role.map(|r| r.as_str()).unwrap_or(""),
            self.provider.as_deref().unwrap_or("").to_ascii_lowercase(),
            self.msrv.as_deref().unwrap_or(""),
            licenses.join(","),
            self.mode.map(|m| m.as_str()).unwrap_or(""),
            self.installable_only,
            features.join(","),
            local_view.has_shared_kernel_domain,
            owners.join(";"),
            installed.join(","),
        )
    }
}

/// One ranked catalog hit with availability status and concise scoring reasons.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchHit {
    pub id: String,
    pub version: String,
    pub title: String,
    pub summary: String,
    pub category: String,
    pub capability: String,
    pub language: String,
    pub layer: String,
    pub role: BlockRole,
    pub provider: String,
    pub targets: Vec<String>,
    pub msrv: String,
    pub license: String,
    pub availability: BlockAvailability,
    pub features: Vec<String>,
    pub supported_modes: Vec<InstallMode>,
    pub recommended_mode: InstallMode,
    pub reuse_kernel_port: bool,
    pub requires_blocks: Vec<String>,
    pub wraps_external: Vec<String>,
    pub source_kind: String,
    pub score: u32,
    pub why: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FallbackAdvice {
    pub recommended_mode: InstallMode,
    pub reason: String,
    pub suggested_command: String,
}

/// Structured search output prior to final JSON byte-cap packing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchResponse {
    pub catalog_snapshot: String,
    /// Exact snapshot + normalized query/filter/local-owner cursor binding token.
    pub cursor_scope: String,
    pub query: String,
    pub total_catalog_blocks: usize,
    pub matched: usize,
    pub offset: usize,
    pub recommended_action: String,
    pub recommended_mode: InstallMode,
    pub local_owners: Vec<LocalOwner>,
    pub hits: Vec<SearchHit>,
    pub excluded_count: usize,
    pub excluded_by_reason: BTreeMap<String, usize>,
    pub next_cursor: Option<String>,
    pub warnings: Vec<String>,
    pub guidance: String,
    pub fallback: Option<FallbackAdvice>,
    pub truncated: bool,
}

pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        let lower = raw.to_ascii_lowercase();
        if lower.len() < 2 {
            continue;
        }
        if matches!(
            lower.as_str(),
            "the"
                | "for"
                | "and"
                | "add"
                | "new"
                | "from"
                | "with"
                | "use"
                | "using"
                | "need"
                | "block"
        ) {
            continue;
        }
        let mut stem = lower;
        if stem.len() > 4 && stem.ends_with('s') {
            stem.pop();
        }
        out.push(stem);
    }
    out
}

const SYNONYM_GROUPS: &[&[&str]] = &[
    &[
        "clock",
        "time",
        "timestamp",
        "now",
        "utc",
        "wall",
        "monotonic",
        "timer",
    ],
    &[
        "network",
        "networking",
        "http",
        "reqwest",
        "rest",
        "client",
        "tls",
        "rustls",
        "uds",
        "socket",
        "ws",
        "websocket",
        "rtmp",
        "transport",
    ],
    &[
        "persistence",
        "database",
        "db",
        "storage",
        "postgres",
        "postgresql",
        "sql",
        "sqlx",
        "sqlite",
        "rusqlite",
    ],
    &[
        "oidc",
        "auth",
        "authentication",
        "oauth",
        "oauth2",
        "jwt",
        "jwks",
        "openid",
        "token",
    ],
    &[
        "id",
        "identity",
        "uuid",
        "uuidv7",
        "ulid",
        "identifier",
        "correlation",
    ],
    &[
        "observability",
        "logging",
        "tracing",
        "telemetry",
        "metrics",
        "span",
    ],
    &["cache", "redis", "valkey", "kv"],
    &[
        "crypto",
        "hash",
        "sha256",
        "sha2",
        "blake3",
        "hmac",
        "signature",
        "ed25519",
        "secret",
        "zeroize",
    ],
];

fn expand_synonyms(tokens: &[String]) -> BTreeSet<String> {
    let mut expanded = BTreeSet::new();
    for token in tokens {
        for group in SYNONYM_GROUPS {
            if group.contains(&token.as_str()) {
                for &member in *group {
                    if member != token.as_str() {
                        expanded.insert(member.to_string());
                    }
                }
            }
        }
    }
    expanded
}

/// Format a snapshot-bound continuation cursor (`<snapshot_prefix>:<offset>`).
pub fn format_cursor(snapshot: &str, offset: usize) -> String {
    let prefix = &snapshot[..snapshot.len().min(16)];
    format!("{prefix}:{offset}")
}

/// Validate a continuation cursor against the active immutable catalog snapshot.
pub fn parse_cursor(raw: &str, snapshot: &str) -> Result<usize> {
    let prefix = &snapshot[..snapshot.len().min(16)];
    let (snap, off) = raw.split_once(':').ok_or_else(|| {
        HachiError::InvalidArgument(format!(
            "invalid continuation cursor '{raw}': expected <snapshot>:<offset>"
        ))
    })?;
    if snap != prefix {
        return Err(HachiError::InvalidArgument(format!(
            "stale continuation cursor '{raw}': catalog snapshot changed (expected prefix '{prefix}')"
        )));
    }
    off.parse::<usize>().map_err(|_| {
        HachiError::InvalidArgument(format!("invalid offset in continuation cursor '{raw}'"))
    })
}

/// Search local owners FIRST, then evaluate hard filters & ranking on the immutable index snapshot.
pub fn search_snapshot(
    snapshot: &CatalogSnapshot,
    local_view: &WorkspaceLocalView,
    installed_ids: &BTreeSet<String>,
    query: &SearchQuery,
    cursor_scope_hash: &str,
) -> Result<SearchResponse> {
    query.validate()?;
    let limit = if query.limit == 0 {
        SearchQuery::DEFAULT_LIMIT
    } else {
        query.limit
    };
    let cursor_scope = if cursor_scope_hash.is_empty() {
        snapshot.index_sha256.clone()
    } else {
        cursor_scope_hash.to_string()
    };
    let offset = match &query.cursor {
        Some(raw) => parse_cursor(raw, &cursor_scope)?,
        None => 0,
    };

    let raw_tokens = tokenize(&query.query);
    let direct_tokens: BTreeSet<String> = raw_tokens.iter().cloned().collect();
    let synonym_tokens = expand_synonyms(&raw_tokens);
    let all_intent_tokens: BTreeSet<String> = direct_tokens
        .iter()
        .chain(synonym_tokens.iter())
        .cloned()
        .collect();

    // Step 1: Discover matching workspace-local owners FIRST, honoring ALL active constraints!
    let local_owners: Vec<LocalOwner> = local_view
        .owners
        .iter()
        .filter(|owner| local_owner_matches(owner, query, &direct_tokens, &all_intent_tokens))
        .cloned()
        .collect();

    // Step 2: Filter & score catalog entries with compact grouped exclusion reasons.
    let mut excluded_count = 0usize;
    let mut excluded_by_reason: BTreeMap<String, usize> = BTreeMap::new();
    let mut scored: Vec<SearchHit> = Vec::new();

    for entry in &snapshot.entries {
        if let Some(reason_bucket) = exclusion_bucket(entry, query)? {
            excluded_count += 1;
            *excluded_by_reason.entry(reason_bucket).or_insert(0) += 1;
            continue;
        }

        let (score, why) = score_entry(entry, &direct_tokens, &synonym_tokens, installed_ids);
        if !direct_tokens.is_empty() && score == 0 {
            continue;
        }

        let recommended_mode = query
            .mode
            .filter(|m| entry.supported_modes.contains(m))
            .unwrap_or(entry.default_mode);

        scored.push(SearchHit {
            id: entry.id.clone(),
            version: entry.version.clone(),
            title: entry.title.clone(),
            summary: entry.summary.clone(),
            category: entry.category.clone(),
            capability: entry.capability.clone(),
            language: entry.language.clone(),
            layer: entry.layer.clone(),
            role: entry.role,
            provider: entry.provider.clone(),
            targets: entry.targets.clone(),
            msrv: entry.msrv.clone(),
            license: entry.license.clone(),
            availability: entry.availability,
            features: entry.features.clone(),
            supported_modes: entry.supported_modes.clone(),
            recommended_mode,
            reuse_kernel_port: entry.reuse_kernel_port,
            requires_blocks: entry.requires_blocks.clone(),
            wraps_external: entry.wraps_external.clone(),
            source_kind: entry.source_kind.as_str().to_string(),
            score,
            why,
        });
    }

    // Prefer installable entries ahead of metadata_only on equal score, tie-break deterministically.
    scored.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.availability.cmp(&b.availability))
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.version.cmp(&b.version))
    });

    let matched = scored.len();
    let page: Vec<SearchHit> = scored.into_iter().skip(offset).take(limit).collect();
    let returned = page.len();
    let truncated = offset + returned < matched;
    let next_cursor =
        (returned > 0 && truncated).then(|| format_cursor(&cursor_scope, offset + returned));

    let has_non_kernel_local = local_owners.iter().any(|o| !o.is_kernel_port);
    let (recommended_action, recommended_mode, guidance, fallback) = if has_non_kernel_local {
        let first_local = local_owners.iter().find(|o| !o.is_kernel_port).unwrap();
        (
            "reuse_local_owner".to_string(),
            InstallMode::Reference,
            format!(
                "Existing local owner '{}' ({}) already covers this capability; reuse it without installing a parallel block.",
                first_local.crate_path, first_local.package_name
            ),
            None,
        )
    } else if let Some(first) = page.first() {
        let next_step = if first.availability == BlockAvailability::Installable {
            format!(
                "Inspect '{}' via hachi_blocks_show, preview via hachi_blocks_install, apply once via hachi_apply_plan, then verify via hachi_blocks_verify.",
                first.id
            )
        } else {
            format!(
                "'{}' is metadata_only (not yet installable in this snapshot); inspect details via hachi_blocks_show or scaffold locally with hachi_scaffold.",
                first.id
            )
        };
        (
            if first.availability == BlockAvailability::Installable {
                "inspect_and_preview".to_string()
            } else {
                "metadata_only_or_create".to_string()
            },
            first.recommended_mode,
            next_step,
            None,
        )
    } else {
        let target = query.target.as_deref().unwrap_or("<target>");
        let name = raw_tokens
            .first()
            .map(String::as_str)
            .unwrap_or("capability");
        (
            "create".to_string(),
            InstallMode::Create,
            "No local owner or compatible catalog block matched; fall back to hachi_scaffold."
                .to_string(),
            Some(FallbackAdvice {
                recommended_mode: InstallMode::Create,
                reason: "no compatible catalog block matched query and hard constraints".into(),
                suggested_command: format!(
                    "hachi_scaffold(kind=\"module\", target=\"{target}\", name=\"{name}\")"
                ),
            }),
        )
    };

    Ok(SearchResponse {
        catalog_snapshot: snapshot.index_sha256.clone(),
        cursor_scope,
        query: query.query.clone(),
        total_catalog_blocks: snapshot.entries.len(),
        matched,
        offset,
        recommended_action,
        recommended_mode,
        local_owners,
        hits: page,
        excluded_count,
        excluded_by_reason,
        next_cursor,
        warnings: snapshot.warnings.clone(),
        guidance,
        fallback,
        truncated,
    })
}

fn local_owner_matches(
    owner: &LocalOwner,
    query: &SearchQuery,
    direct_tokens: &BTreeSet<String>,
    all_intent_tokens: &BTreeSet<String>,
) -> bool {
    if let Some(target) = &query.target
        && !owner.is_kernel_port
        && &owner.target != target
    {
        return false;
    }
    if let Some(lang) = &query.language
        && !lang.eq_ignore_ascii_case("rust")
    {
        return false;
    }
    if let Some(layer) = &query.layer
        && !owner.layer.eq_ignore_ascii_case(layer)
    {
        return false;
    }
    if let Some(role) = query.role {
        let owner_matches_role = match role {
            BlockRole::Port => owner.layer == "domain",
            BlockRole::Adapter | BlockRole::Facade => {
                owner.layer == "infrastructure" || owner.layer == "presentation"
            }
        };
        if !owner_matches_role {
            return false;
        }
    }
    if let Some(provider) = &query.provider {
        let prov_lc = provider.to_ascii_lowercase();
        let has_provider = owner.owns_external.iter().any(|e| {
            e.to_ascii_lowercase() == prov_lc || e.to_ascii_lowercase().contains(&prov_lc)
        }) || owner.package_name.to_ascii_lowercase().contains(&prov_lc)
            || (prov_lc == "std"
                && owner.owns_external.is_empty()
                && (owner.slot == "clock" || owner.slot == "time"));
        if !has_provider {
            return false;
        }
    }
    if !query.required_features.is_empty() {
        let owner_terms: BTreeSet<String> = tokenize(&owner.slot)
            .into_iter()
            .chain(tokenize(&owner.package_name))
            .chain(owner.owns_external.iter().flat_map(|e| tokenize(e)))
            .collect();
        let all_feats_match = query.required_features.iter().all(|f| {
            let f_lc = f.to_ascii_lowercase();
            owner
                .owns_external
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&f_lc))
                || owner_terms.contains(&f_lc)
        });
        if !all_feats_match {
            return false;
        }
    }
    if direct_tokens.is_empty() {
        // When browsing with NO text query and NO provider/feature filter, list local owners
        // only for the selected target/layer, never recommending an unrelated owner for a specific filter.
        return true;
    }
    let owner_terms: BTreeSet<String> = tokenize(&owner.slot)
        .into_iter()
        .chain(tokenize(&owner.package_name))
        .chain(owner.owns_external.iter().flat_map(|e| tokenize(e)))
        .collect();
    owner_terms.iter().any(|t| all_intent_tokens.contains(t))
}

fn exclusion_bucket(entry: &CatalogIndexEntry, query: &SearchQuery) -> Result<Option<String>> {
    if let Some(target) = &query.target
        && !entry.targets.iter().any(|t| t == target)
    {
        return Ok(Some(format!("target_mismatch:{target}")));
    }
    if let Some(language) = &query.language
        && !entry.language.eq_ignore_ascii_case(language)
    {
        return Ok(Some(format!("language_mismatch:{language}")));
    }
    if let Some(layer) = &query.layer
        && !entry.layer.eq_ignore_ascii_case(layer)
    {
        return Ok(Some(format!("layer_mismatch:{layer}")));
    }
    if let Some(role) = query.role
        && entry.role != role
    {
        return Ok(Some(format!("role_mismatch:{}", role.as_str())));
    }
    if let Some(provider) = &query.provider
        && !entry.provider.eq_ignore_ascii_case(provider)
    {
        return Ok(Some(format!("provider_mismatch:{provider}")));
    }
    if let Some(consumer_msrv) = &query.msrv
        && !msrv_compatible(&entry.msrv, consumer_msrv)?
    {
        return Ok(Some(format!("msrv_exceeds:{consumer_msrv}")));
    }
    if !query.license_allowlist.is_empty()
        && !query
            .license_allowlist
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(&entry.license))
    {
        return Ok(Some(format!("license_disallowed:{}", entry.license)));
    }
    if let Some(mode) = query.mode
        && mode != InstallMode::Create
        && !entry.supported_modes.contains(&mode)
    {
        return Ok(Some(format!("mode_unsupported:{}", mode.as_str())));
    }
    if query.installable_only && entry.availability != BlockAvailability::Installable {
        return Ok(Some("metadata_only".into()));
    }
    for feat in &query.required_features {
        if !entry.features.iter().any(|f| f == feat) {
            return Ok(Some(format!("missing_feature:{feat}")));
        }
    }
    Ok(None)
}

fn score_entry(
    entry: &CatalogIndexEntry,
    direct: &BTreeSet<String>,
    synonyms: &BTreeSet<String>,
    installed_ids: &BTreeSet<String>,
) -> (u32, Vec<String>) {
    let mut score = 0u32;
    let mut why = Vec::new();

    if direct.is_empty() {
        score = 10;
        why.push("browse".into());
    } else {
        let cap_tokens: BTreeSet<String> = tokenize(&entry.capability)
            .into_iter()
            .chain(tokenize(&entry.category))
            .collect();
        let id_tokens: BTreeSet<String> = tokenize(&entry.id).into_iter().collect();
        let provider_tokens: BTreeSet<String> = tokenize(&entry.provider).into_iter().collect();
        let tag_tokens: BTreeSet<String> = entry
            .tags
            .iter()
            .chain(entry.features.iter())
            .flat_map(|t| tokenize(t))
            .collect();
        let text_tokens: BTreeSet<String> = tokenize(&entry.title)
            .into_iter()
            .chain(tokenize(&entry.summary))
            .collect();

        for term in direct {
            if cap_tokens.contains(term) {
                score += 40;
                why.push(format!("cap:{term}"));
            } else if id_tokens.contains(term) || provider_tokens.contains(term) {
                score += 32;
                why.push(format!("id:{term}"));
            } else if tag_tokens.contains(term) {
                score += 22;
                why.push(format!("tag:{term}"));
            } else if text_tokens.contains(term) {
                score += 12;
                why.push(format!("text:{term}"));
            }
        }
        for syn in synonyms {
            if cap_tokens.contains(syn) {
                score += 18;
                why.push(format!("syn_cap:{syn}"));
            } else if tag_tokens.contains(syn) || provider_tokens.contains(syn) {
                score += 10;
                why.push(format!("syn_tag:{syn}"));
            }
        }
    }

    if score > 0 {
        for req in &entry.requires_blocks {
            if installed_ids.contains(req) {
                score += 15;
                why.push(format!("compat:{req}"));
            }
        }
    }
    (score, why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CatalogSourceKind;

    fn sample_entry(id: &str, msrv: &str, avail: BlockAvailability) -> CatalogIndexEntry {
        CatalogIndexEntry {
            source_kind: CatalogSourceKind::Stack,
            source_root: None,
            id: id.into(),
            version: "0.1.0".into(),
            manifest_path: format!("blocks/{id}.toml"),
            manifest_sha256: "abc".into(),
            title: id.into(),
            summary: format!("summary for {id}"),
            category: "clock".into(),
            capability: "clock".into(),
            language: "rust".into(),
            layer: "infrastructure".into(),
            role: BlockRole::Adapter,
            provider: "std".into(),
            targets: vec!["rust-runtime".into()],
            msrv: msrv.into(),
            license: "Apache-2.0".into(),
            availability: avail,
            features: vec!["wall-clock".into()],
            tags: vec!["clock".into(), "timestamp".into()],
            requires_blocks: vec![],
            wraps_external: vec![],
            supported_modes: vec![InstallMode::Reference, InstallMode::Copy],
            default_mode: InstallMode::Reference,
            reuse_kernel_port: true,
        }
    }

    #[test]
    fn folded_exclusions_aggregate_by_reason_and_cursor_validates_snapshot() {
        let mut entries = vec![sample_entry(
            "rust-clock",
            "1.89",
            BlockAvailability::Installable,
        )];
        for i in 0..50 {
            entries.push(sample_entry(
                &format!("block-{i:03}"),
                "1.95",
                BlockAvailability::MetadataOnly,
            ));
        }
        let snap = CatalogSnapshot {
            catalog_id: "test".into(),
            catalog_version: "0.1.0".into(),
            index_sha256: "0123456789abcdef0123456789abcdef".into(),
            entries,
            warnings: vec![],
        };
        let res = search_snapshot(
            &snap,
            &WorkspaceLocalView::default(),
            &BTreeSet::new(),
            &SearchQuery {
                query: "wall clock".into(),
                target: Some("rust-runtime".into()),
                msrv: Some("1.89".into()),
                ..Default::default()
            },
            &snap.index_sha256,
        )
        .unwrap();
        assert_eq!(res.matched, 1);
        assert_eq!(res.excluded_count, 50);
        assert_eq!(res.excluded_by_reason.get("msrv_exceeds:1.89"), Some(&50));
        assert!(parse_cursor("deadbeef00000000:1", &snap.index_sha256).is_err());
    }

    #[test]
    fn local_owner_wins_before_catalog_install() {
        let snap = CatalogSnapshot {
            catalog_id: "test".into(),
            catalog_version: "0.1.0".into(),
            index_sha256: "0123456789abcdef".into(),
            entries: vec![sample_entry(
                "rust-clock",
                "1.89",
                BlockAvailability::Installable,
            )],
            warnings: vec![],
        };
        let local = WorkspaceLocalView {
            has_shared_kernel_domain: false,
            owners: vec![LocalOwner {
                target: "rust-runtime".into(),
                workspace_root: "runtime".into(),
                slot: "clock".into(),
                layer: "infrastructure".into(),
                crate_path: "runtime/crates/shared/clock/infrastructure".into(),
                package_name: "shared-clock-infrastructure".into(),
                owns_external: vec![],
                source: "crate".into(),
                is_kernel_port: false,
            }],
        };
        let res = search_snapshot(
            &snap,
            &local,
            &BTreeSet::new(),
            &SearchQuery {
                query: "clock".into(),
                target: Some("rust-runtime".into()),
                ..Default::default()
            },
            &snap.index_sha256,
        )
        .unwrap();
        assert_eq!(res.recommended_action, "reuse_local_owner");
        assert_eq!(res.local_owners.len(), 1);
    }
}
