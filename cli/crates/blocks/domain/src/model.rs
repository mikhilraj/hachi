//! Core domain types for immutable catalog indexes, block manifests, local owners, and lockfiles.

use std::collections::{BTreeMap, BTreeSet};

/// Architectural role played by a building block inside Hexagonal DDD.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum BlockRole {
    Port,
    Adapter,
    Facade,
}

impl BlockRole {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "port" => Some(Self::Port),
            "adapter" => Some(Self::Adapter),
            "facade" => Some(Self::Facade),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Port => "port",
            Self::Adapter => "adapter",
            Self::Facade => "facade",
        }
    }
}

/// Adoption mode for a building block.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum InstallMode {
    Reference,
    Copy,
    Create,
}

impl InstallMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "reference" => Some(Self::Reference),
            "copy" => Some(Self::Copy),
            "create" => Some(Self::Create),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Copy => "copy",
            Self::Create => "create",
        }
    }
}

/// Controlled upgrade policy pinned in manifests and consumer lockfiles.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum UpdatePolicy {
    Pinned,
    SemverMinor,
    ManualAudit,
}

impl UpdatePolicy {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pinned" => Some(Self::Pinned),
            "semver-minor" => Some(Self::SemverMinor),
            "manual-audit" => Some(Self::ManualAudit),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::SemverMinor => "semver-minor",
            Self::ManualAudit => "manual-audit",
        }
    }
}

/// Layered catalog origin ordered from lowest to highest precedence.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CatalogSourceKind {
    Stack,
    External,
    ProjectLocal,
}

impl CatalogSourceKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "stack" => Some(Self::Stack),
            "external" => Some(Self::External),
            "project-local" => Some(Self::ProjectLocal),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stack => "stack",
            Self::External => "external",
            Self::ProjectLocal => "project-local",
        }
    }
}

/// Whether a catalog entry carries a verified installable bundle or is metadata-only.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum BlockAvailability {
    Installable,
    MetadataOnly,
}

impl BlockAvailability {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "installable" => Some(Self::Installable),
            "metadata_only" => Some(Self::MetadataOnly),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Installable => "installable",
            Self::MetadataOnly => "metadata_only",
        }
    }
}

/// Lightweight pre-indexed metadata entry loaded from `catalog/index.toml` during search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogIndexEntry {
    pub source_kind: CatalogSourceKind,
    /// Exact directory root for External / ProjectLocal layers (None for held Stack lease).
    pub source_root: Option<String>,
    pub id: String,
    pub version: String,
    pub manifest_path: String,
    pub manifest_sha256: String,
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
    pub tags: Vec<String>,
    pub requires_blocks: Vec<String>,
    pub wraps_external: Vec<String>,
    pub supported_modes: Vec<InstallMode>,
    pub default_mode: InstallMode,
    pub reuse_kernel_port: bool,
}

/// Immutable catalog metadata snapshot keyed deterministically by `(source_kind, id, version)`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CatalogSnapshot {
    pub catalog_id: String,
    pub catalog_version: String,
    pub index_sha256: String,
    pub entries: Vec<CatalogIndexEntry>,
    pub warnings: Vec<String>,
}

/// Provenance and cryptographic digests pinned in a full block manifest.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockProvenance {
    pub source_kind: CatalogSourceKind,
    /// Exact directory root for External / ProjectLocal layers (None for held Stack lease).
    pub source_root: Option<String>,
    pub repo: String,
    pub subdir: String,
    pub tag: String,
    pub rev: String,
    pub distribution_tree_sha256: String,
    pub templates_dir: String,
    pub templates_tree_sha256: String,
    pub notice_path: String,
    pub update_policy: UpdatePolicy,
}

/// File copy mapping from a verified template or distribution root into a consumer crate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CopyMapping {
    pub from: CopySource,
    pub source: String,
    pub dest: String,
}

/// Source tree for a `CopyMapping`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CopySource {
    Template,
    Distribution,
}

impl CopySource {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "template" => Some(Self::Template),
            "distribution" => Some(Self::Distribution),
            _ => None,
        }
    }
}

/// Pinned external package coordinates and thin facade mappings for `reference` mode.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReferenceSpec {
    pub package_name: String,
    pub package_version: String,
    pub default_features: bool,
    pub optional_features: Vec<String>,
    pub target_gated_features: BTreeMap<String, String>,
    pub facade_files: Vec<CopyMapping>,
    pub kernel_facade_files: Vec<CopyMapping>,
}

impl ReferenceSpec {
    /// Returns `true` when `feature` is declared in either `[reference].optional_features` or
    /// `[reference.target_gated_features]`.
    pub fn declares_feature(&self, feature: &str) -> bool {
        self.optional_features.iter().any(|f| f == feature)
            || self.target_gated_features.contains_key(feature)
    }

    /// Returns the sorted, deduplicated union of all Cargo features declared in
    /// `[reference].optional_features` and `[reference.target_gated_features]`.
    pub fn declared_features(&self) -> Vec<&str> {
        let mut features: BTreeSet<&str> =
            self.optional_features.iter().map(String::as_str).collect();
        features.extend(self.target_gated_features.keys().map(String::as_str));
        features.into_iter().collect()
    }
}

/// Expected SHA-256 digest of one file in a verified tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileDigest {
    pub path: String,
    pub sha256: String,
}

/// Complete block manifest loaded on demand for `show`, `install`, and `verify`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockManifest {
    pub schema_version: u32,
    pub id: String,
    pub version: String,
    /// Exact SHA-256 hex digest of the loaded manifest TOML bytes.
    pub manifest_sha256: String,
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
    pub tags: Vec<String>,
    pub requires_blocks: Vec<String>,
    pub wraps_external: Vec<String>,
    pub incompatible_external_owners: Vec<String>,
    pub supported_modes: Vec<InstallMode>,
    pub default_mode: InstallMode,
    pub reuse_kernel_port: bool,
    pub target_slots: BTreeMap<String, String>,
    pub provenance: BlockProvenance,
    pub reference: Option<ReferenceSpec>,
    pub port_copy_files: Vec<CopyMapping>,
    pub copy_files: Vec<CopyMapping>,
    pub kernel_copy_files: Vec<CopyMapping>,
    pub template_files: Vec<FileDigest>,
    pub distribution_files: Vec<FileDigest>,
}

impl BlockManifest {
    /// Resolve the capability slot name for `target` (e.g. `time` on `rust-backend`, `clock` on `rust-runtime`).
    pub fn slot_for_target(&self, target: &str) -> String {
        self.target_slots
            .get(target)
            .cloned()
            .unwrap_or_else(|| self.capability.clone())
    }

    pub fn rust_crate_rel_dir(&self, workspace_root: &str, slot: &str, layer: &str) -> String {
        join_workspace_rel_path(workspace_root, &format!("crates/shared/{slot}/{layer}"))
    }

    pub fn rust_package_name(slot: &str, layer: &str) -> String {
        format!("shared-{slot}-{layer}")
    }

    pub fn rust_lib_name(slot: &str, layer: &str) -> String {
        format!(
            "shared_{}_{}",
            slot.replace('-', "_"),
            layer.replace('-', "_")
        )
    }

    pub fn resolve_mode(&self, requested: Option<InstallMode>) -> Result<InstallMode, String> {
        let mode = match requested {
            Some(InstallMode::Create) => {
                return Err("cannot install a catalog block in create mode".into());
            }
            Some(explicit) => explicit,
            None => {
                if self.default_mode == InstallMode::Create {
                    return Err(format!(
                        "block '{}' declares invalid default_mode 'create'",
                        self.id
                    ));
                }
                self.default_mode
            }
        };
        if !self.supported_modes.contains(&mode) {
            let supported = self
                .supported_modes
                .iter()
                .map(|m| m.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "block '{}' does not support mode '{}' (supported: {})",
                self.id,
                mode.as_str(),
                supported
            ));
        }
        Ok(mode)
    }
}

/// Workspace-local owner discovered before consulting the shared catalog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalOwner {
    pub target: String,
    pub workspace_root: String,
    pub slot: String,
    pub layer: String,
    pub crate_path: String,
    pub package_name: String,
    pub owns_external: Vec<String>,
    pub source: String,
    pub is_kernel_port: bool,
}

/// Snapshot of workspace-local owners & existing Cargo metadata (invalidated on workspace changes).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceLocalView {
    pub has_shared_kernel_domain: bool,
    pub owners: Vec<LocalOwner>,
}

/// One locked file tracked in `.hachi/blocks.lock.toml`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedFile {
    pub path: String,
    pub base_sha256: String,
    /// Optional digest field if present in a consumer lockfile; never written by Hachi,
    /// but validated as 64-char lowercase hex whenever non-empty.
    pub actual_sha256: Option<String>,
}

/// One installed building block recorded in `.hachi/blocks.lock.toml`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedBlock {
    pub id: String,
    pub version: String,
    /// Exact SHA-256 hex digest of the catalog block manifest TOML bytes locked on install.
    pub manifest_sha256: String,
    pub target: String,
    pub workspace_root: String,
    pub slot: String,
    pub capability: String,
    pub mode: InstallMode,
    pub used_kernel_port: bool,
    pub license: String,
    pub msrv: String,
    pub source_kind: CatalogSourceKind,
    pub repo: String,
    pub tag: String,
    pub rev: String,
    pub distribution_tree_sha256: String,
    pub templates_tree_sha256: String,
    pub notice_sha256: Option<String>,
    pub update_policy: UpdatePolicy,
    pub reference_package: Option<String>,
    pub reference_version: Option<String>,
    pub reference_source_kind: Option<String>,
    pub reference_git_url: Option<String>,
    pub reference_default_features: Option<bool>,
    pub reference_features: Vec<String>,
    pub target_gated_features: BTreeMap<String, String>,
    pub installed_members: Vec<String>,
    pub owner_key: String,
    pub owner_crate_path: String,
    pub owner_package: String,
    pub files: Vec<LockedFile>,
}

impl LockedBlock {
    /// Returns normalized repo-relative directories of all managed crates owned by this lock entry.
    pub fn normalized_crate_paths(&self) -> BTreeSet<String> {
        let mut paths = BTreeSet::new();
        for member in &self.installed_members {
            if !member.is_empty() {
                paths.insert(join_workspace_rel_path(&self.workspace_root, member));
            }
        }
        if !self.owner_crate_path.is_empty() {
            paths.insert(join_workspace_rel_path(
                &self.workspace_root,
                &self.owner_crate_path,
            ));
        }
        paths
    }

    /// Returns normalized repo-relative paths of all managed files owned by this lock entry.
    pub fn normalized_file_paths(&self) -> BTreeSet<String> {
        self.files
            .iter()
            .filter(|f| !f.path.is_empty())
            .map(|f| normalize_repo_rel_path(&f.path))
            .collect()
    }
}

/// Consumer lockfile persisted at `.hachi/blocks.lock.toml`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BlocksLock {
    pub schema_version: u32,
    pub blocks: BTreeMap<String, LockedBlock>,
}

impl BlocksLock {
    pub fn new() -> Self {
        Self {
            schema_version: 1,
            blocks: BTreeMap::new(),
        }
    }

    pub fn key(target: &str, block_id: &str) -> String {
        format!("{target}::{block_id}")
    }

    pub fn installed_ids_for_target(&self, target: &str) -> Vec<String> {
        self.blocks
            .values()
            .filter(|b| b.target == target)
            .map(|b| b.id.clone())
            .collect()
    }

    pub fn find_file_base_sha256(&self, repo_rel_path: &str) -> Option<(&LockedBlock, &str)> {
        let target_norm = normalize_repo_rel_path(repo_rel_path);
        for block in self.blocks.values() {
            if let Some(entry) = block
                .files
                .iter()
                .find(|f| normalize_repo_rel_path(&f.path) == target_norm)
            {
                return Some((block, entry.base_sha256.as_str()));
            }
        }
        None
    }

    /// Look up the locked `base_sha256` for `repo_rel_path` strictly within `lock_key`.
    pub fn find_file_base_sha256_for_key(
        &self,
        lock_key: &str,
        repo_rel_path: &str,
    ) -> Option<(&LockedBlock, &str)> {
        let target_norm = normalize_repo_rel_path(repo_rel_path);
        let block = self.blocks.get(lock_key)?;
        block
            .files
            .iter()
            .find(|f| normalize_repo_rel_path(&f.path) == target_norm)
            .map(|entry| (block, entry.base_sha256.as_str()))
    }

    /// Returns all lock entries with `other_key != current_key` that claim `repo_rel_path`
    /// (after canonical repo-relative path normalization).
    pub fn find_other_file_owners(
        &self,
        current_key: &str,
        repo_rel_path: &str,
    ) -> Vec<(&str, &LockedBlock)> {
        let target_norm = normalize_repo_rel_path(repo_rel_path);
        self.blocks
            .iter()
            .filter(|(k, block)| {
                k.as_str() != current_key
                    && block
                        .files
                        .iter()
                        .any(|f| normalize_repo_rel_path(&f.path) == target_norm)
            })
            .map(|(k, block)| (k.as_str(), block))
            .collect()
    }
}

/// Rejects raw paths containing ASCII/Unicode control characters or leading/trailing
/// ASCII/Unicode whitespace on the raw input or any `/`-separated path segment.
/// Never trims the input.
pub fn check_path_component_hygiene(raw: &str) -> std::result::Result<(), &'static str> {
    if raw.chars().any(char::is_control) {
        return Err("control characters are not allowed in path");
    }
    if raw != raw.trim() {
        return Err("leading or trailing whitespace is not allowed in path");
    }
    for seg in raw.split('/') {
        if seg != seg.trim() {
            return Err("leading or trailing whitespace is not allowed in path segment");
        }
    }
    Ok(())
}

/// Normalize a repo-relative path (`"./sdk/crates//a/"`, `"sdk/./a"`) in a single linear O(n) pass
/// into an idempotent canonical slash-separated form (`"."` for repository root, or `"sdk/crates/a"`).
///
/// Only drops redundant slashes and `.` segments; NEVER trims ASCII or Unicode whitespace off any
/// component so distinct filesystem entries such as `"sdk"` and `"sdk "` never collapse onto each
/// other.
pub fn normalize_repo_rel_path(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for seg in raw.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(seg);
    }
    if out.is_empty() { ".".to_string() } else { out }
}

/// Returns `true` when two already-normalized slash-separated directory paths are identical
/// or one is an ancestor of the other (zero allocations; handles `"."` and `"/"` roots).
pub fn managed_crate_paths_overlap_normalized(na: &str, nb: &str) -> bool {
    na == nb
        || na == "."
        || nb == "."
        || na == "/"
        || nb == "/"
        || (na.starts_with(nb) && na.as_bytes().get(nb.len()) == Some(&b'/'))
        || (nb.starts_with(na) && nb.as_bytes().get(na.len()) == Some(&b'/'))
}

/// Returns `true` when two normalized repo-relative directory paths are identical or one is an
/// ancestor of the other.
pub fn managed_crate_paths_overlap(a: &str, b: &str) -> bool {
    let na = normalize_repo_rel_path(a);
    let nb = normalize_repo_rel_path(b);
    managed_crate_paths_overlap_normalized(&na, &nb)
}

/// Normalize and validate a manifest `provenance.notice_path` value.
///
/// Empty string means no NOTICE file is pinned and returns `Ok("")`. Non-empty paths are
/// checked for control/whitespace hygiene, backslashes, absolute roots, `..` traversal, and
/// degenerate directory-only paths (`"."`, `"./"`), then normalized into canonical slash form
/// (e.g. `"./NOTICE"` -> `"NOTICE"`).
pub fn normalize_notice_path(raw: &str) -> std::result::Result<String, &'static str> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    check_path_component_hygiene(raw)?;
    if raw.contains('\\') || raw.starts_with('/') || raw.split('/').any(|s| s == "..") {
        return Err("disallowed backslash, absolute root, or '..' traversal");
    }
    let norm = normalize_repo_rel_path(raw);
    if norm == "." {
        return Err("notice_path must point to a file, not '.'");
    }
    Ok(norm)
}

/// Normalize a repo-relative workspace root path (`""`, `"."`, `"./"`, `"./sdk/"`, `"sdk/."`)
/// into a canonical form (`"."` for repository root, or `"sdk"` / `"a/b"` without leading `./`
/// or trailing `/`).
pub fn normalize_workspace_root(raw: &str) -> String {
    normalize_repo_rel_path(raw)
}

/// Join a workspace root (`"."` or `"sdk"`) with a workspace-relative path (`"Cargo.toml"`,
/// `"crates/shared/observability/domain"`, `"."`) into a strictly normalized canonical
/// repo-relative path with no leading `"./"`, no trailing `"/"`, and no duplicate slashes.
pub fn join_workspace_rel_path(workspace_root: &str, rel: &str) -> String {
    let norm_ws = normalize_workspace_root(workspace_root);
    if norm_ws == "." {
        normalize_repo_rel_path(rel)
    } else {
        normalize_repo_rel_path(&format!("{norm_ws}/{rel}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_root_and_rel_path_normalization_produces_canonical_repo_paths() {
        assert_eq!(normalize_workspace_root(""), ".");
        assert_eq!(normalize_workspace_root("."), ".");
        assert_eq!(normalize_workspace_root("./"), ".");
        assert_eq!(normalize_workspace_root("./."), ".");
        assert_eq!(normalize_workspace_root("./sdk/"), "sdk");
        assert_eq!(normalize_workspace_root("sdk/./"), "sdk");
        assert_eq!(normalize_workspace_root("a/./b/"), "a/b");

        assert_eq!(join_workspace_rel_path(".", "Cargo.toml"), "Cargo.toml");
        assert_eq!(
            join_workspace_rel_path("./", "dependency-owners.toml"),
            "dependency-owners.toml"
        );
        assert_eq!(
            join_workspace_rel_path(".", "crates/shared/observability/domain"),
            "crates/shared/observability/domain"
        );
        assert_eq!(join_workspace_rel_path(".", "."), ".");
        assert_eq!(
            join_workspace_rel_path("sdk", "Cargo.toml"),
            "sdk/Cargo.toml"
        );
        assert_eq!(
            join_workspace_rel_path("./sdk/", "./crates/app/Cargo.toml"),
            "sdk/crates/app/Cargo.toml"
        );
        assert_eq!(join_workspace_rel_path("sdk", "."), "sdk");
    }

    #[test]
    fn repo_rel_path_normalizer_preserves_whitespace_components_and_stays_idempotent() {
        let cases = [
            ("sdk /.", "sdk "),
            ("sdk\u{2009}/.", "sdk\u{2009}"),
            ("sdk/./", "sdk"),
            ("./sdk", "sdk"),
            (
                "crates/shared/observability/domain /.",
                "crates/shared/observability/domain ",
            ),
            (
                "crates/shared/observability/domain\u{2009}/.",
                "crates/shared/observability/domain\u{2009}",
            ),
            (
                "  ./crates/shared/observability/domain /./ ",
                "  ./crates/shared/observability/domain / ",
            ),
            (
                "sdk/crates/shared/observability/domain\u{2009}/./",
                "sdk/crates/shared/observability/domain\u{2009}",
            ),
            ("./ / . /.", " / . "),
            ("   ", "   "),
            ("/", "."),
            (
                "sdk/crates/shared/observability/domain",
                "sdk/crates/shared/observability/domain",
            ),
        ];
        for (raw, expected) in cases {
            let once = normalize_repo_rel_path(raw);
            let twice = normalize_repo_rel_path(&once);
            assert_eq!(once, expected, "unexpected normalized path for {raw:?}");
            assert_eq!(once, twice, "not idempotent for {raw:?}");
        }

        // Trailing ASCII or Unicode whitespace components MUST NEVER collapse onto `"sdk"`.
        assert_ne!(normalize_workspace_root("sdk /."), "sdk");
        assert_ne!(normalize_workspace_root("sdk\u{2009}/."), "sdk");
        assert!(!managed_crate_paths_overlap("sdk", "sdk /."));
        assert!(!managed_crate_paths_overlap("sdk", "sdk\u{2009}/."));
    }

    #[test]
    fn path_component_hygiene_rejects_whitespace_and_control_chars_while_allowing_dot_aliases() {
        for clean in ["", ".", "./", "sdk", "sdk/./", "./sdk/", "a/./b/c"] {
            assert!(
                check_path_component_hygiene(clean).is_ok(),
                "expected clean path {clean:?} to pass"
            );
        }
        for bad in [
            " ",
            "sdk ",
            " sdk",
            "sdk /.",
            "sdk\u{2009}/.",
            "sdk\u{2009}",
            "a/ b/c",
            "a/b /c",
            "a/ /b",
            "sdk\n/a",
            "sdk\r",
            "sdk\t",
            "sdk\0",
        ] {
            assert!(
                check_path_component_hygiene(bad).is_err(),
                "expected ambiguous/control path {bad:?} to fail"
            );
        }
    }

    #[test]
    fn linear_path_normalizer_handles_repeated_whitespace_segments_in_linear_time() {
        let mut pathological = String::from("runtime/");
        for _ in 0..2048 {
            pathological.push_str(" /");
        }
        pathological.push_str("/.");

        let once = normalize_repo_rel_path(&pathological);
        let twice = normalize_repo_rel_path(&once);
        assert_eq!(once, twice);
        assert!(once.starts_with("runtime/ "));
        assert!(once.len() <= pathological.len());
        assert!(check_path_component_hygiene(&pathological).is_err());
        assert!(check_path_component_hygiene(&once).is_err());
    }

    #[test]
    fn notice_path_normalization_handles_dot_prefix_empty_and_rejects_malformed() {
        assert_eq!(normalize_notice_path("").unwrap(), "");
        assert_eq!(normalize_notice_path("NOTICE").unwrap(), "NOTICE");
        assert_eq!(normalize_notice_path("./NOTICE").unwrap(), "NOTICE");
        assert_eq!(
            normalize_notice_path("./legal/./NOTICE.txt").unwrap(),
            "legal/NOTICE.txt"
        );
        for bad in [
            ".",
            "./",
            " ",
            " NOTICE",
            "NOTICE ",
            "./ NOTICE",
            "../NOTICE",
            "a/../NOTICE",
            "/NOTICE",
            "dir\\NOTICE",
            "NOTICE\n",
        ] {
            assert!(
                normalize_notice_path(bad).is_err(),
                "expected malformed notice_path {bad:?} to fail"
            );
        }
    }

    #[test]
    fn reference_spec_feature_union_includes_target_gated_only_features() {
        let mut gated = BTreeMap::new();
        gated.insert("uds".to_string(), "cfg(unix)".to_string());
        let spec = ReferenceSpec {
            package_name: "hachi-network".to_string(),
            package_version: "0.1.0".to_string(),
            default_features: false,
            optional_features: vec!["http".to_string()],
            target_gated_features: gated,
            facade_files: Vec::new(),
            kernel_facade_files: Vec::new(),
        };
        assert!(spec.declares_feature("http"));
        assert!(spec.declares_feature("uds"));
        assert!(!spec.declares_feature("unknown"));
        assert_eq!(spec.declared_features(), vec!["http", "uds"]);
    }
}
