//! Hexagonal output ports implemented by `blocks-infrastructure`.

use blocks_domain::model::{BlockManifest, BlocksLock, CatalogSnapshot, WorkspaceLocalView};
use shared_kernel_domain::error::Result;
use std::collections::{BTreeMap, BTreeSet};

/// All Cargo `[package]` fields that support `<field>.workspace = true` inheritance from
/// `[workspace.package]`.
pub const CARGO_INHERITABLE_PACKAGE_FIELDS: &[&str] = &[
    "authors",
    "categories",
    "description",
    "documentation",
    "edition",
    "exclude",
    "homepage",
    "include",
    "keywords",
    "license",
    "license-file",
    "publish",
    "readme",
    "repository",
    "rust-version",
    "version",
];

/// Workspace-level `[workspace.dependencies]` upsert specification (non-destructive).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WorkspaceDepSpec {
    /// Intra-workspace member crate (`path = "crates/shared/..."`).
    LocalPath { name: String, rel_path: String },
    /// Pinned external package with `default-features = false` (common version/git pin only;
    /// feature flags are NEVER enabled workspace-wide).
    ExternalPinned {
        name: String,
        version: Option<String>,
        git: Option<String>,
        rev: Option<String>,
        default_features: bool,
    },
}

/// Owning crate dependency edge specification (enables features ONLY on this edge).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CrateDepEdgeSpec {
    pub workspace_key: String,
    pub features: Vec<String>,
    /// Optional Cargo target cfg (e.g. `"cfg(unix)"`) for target-gated features.
    pub target_cfg: Option<String>,
}

/// Non-destructive merge specification for `<ws>/dependency-owners.toml`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnerEntrySpec {
    pub owner_key: String,
    pub crate_path: String,
    pub package_name: String,
    pub block_id: String,
    pub mode: String,
    pub owns_external: Vec<String>,
    pub notice_sha256: Option<String>,
}

/// Which `[workspace.package]` fields the consumer workspace actually defines for inheritance.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspacePackageFields {
    pub has_version: bool,
    pub has_edition: bool,
    pub edition: Option<String>,
    pub invalid_edition: bool,
    pub has_rust_version: bool,
    pub rust_version: Option<String>,
    pub invalid_rust_version: bool,
    pub has_license: bool,
    /// All field keys defined in `[workspace.package]` (used to validate every inheritable
    /// `[package].<field>.workspace = true` across all workspace members).
    pub defined_fields: BTreeSet<String>,
}

impl WorkspacePackageFields {
    /// Returns `true` when `[workspace.package]` defines `field` for member inheritance.
    pub fn has_field(&self, field: &str) -> bool {
        if self.defined_fields.contains(field) {
            return true;
        }
        match field {
            "version" => self.has_version,
            "edition" => self.has_edition,
            "rust-version" => self.has_rust_version,
            "license" => self.has_license,
            _ => false,
        }
    }
}

/// Observed `[package]` metadata and workspace inheritance flags on one workspace member crate.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CratePackageObserved {
    pub name: Option<String>,
    pub edition: Option<String>,
    pub invalid_edition: bool,
    pub rust_version: Option<String>,
    pub invalid_rust_version: bool,
    pub workspace: Option<String>,
    pub version_workspace: bool,
    pub edition_workspace: bool,
    pub rust_version_workspace: bool,
    pub license_workspace: bool,
    /// All Cargo inheritable `[package]` fields declaring `<field>.workspace = true`.
    pub inherited_package_fields: BTreeSet<String>,
    /// Inheritable `[package]` fields (or `"lints"`) with invalid `workspace = false` /
    /// non-boolean / extra-key inheritance tables.
    pub invalid_workspace_fields: Vec<String>,
    /// True when `[lints] workspace = true` is declared cleanly with no extra keys/tables.
    pub lints_workspace: bool,
    /// True when the manifest used the legacy `[project]` section (rejected in Edition 2024).
    pub uses_deprecated_project_section: bool,
    /// Deprecated underscored dependency table names (`dev_dependencies`, `build_dependencies`,
    /// `target.<cfg>.dev_dependencies`, `target.<cfg>.build_dependencies`) rejected under Edition 2024.
    pub deprecated_2024_dep_tables: Vec<String>,
    /// Deprecated underscored target keys (`crate_type`, `proc_macro`) rejected under Edition 2024.
    pub deprecated_2024_target_fields: Vec<String>,
    /// Malformed target declarations (non-table `[lib]`, non-array `[[bin]]`/`[[example]]`/
    /// `[[test]]`/`[[bench]]`, missing/non-string/empty `name`, or invalid target field types).
    pub invalid_target_declarations: Vec<String>,
    /// True when the crate declares neither an explicit nor an auto-discovered Cargo target.
    pub missing_cargo_target: bool,
    /// Explicit `[lib]` or `[[bin]]` targets declared without `path` whose inferred source file is missing.
    pub missing_explicit_targets: Vec<String>,
}

impl CratePackageObserved {
    /// Returns every `[package]` field name inherited via `.workspace = true`.
    pub fn all_inherited_package_fields(&self) -> BTreeSet<&str> {
        let mut fields: BTreeSet<&str> = self
            .inherited_package_fields
            .iter()
            .map(String::as_str)
            .collect();
        if self.version_workspace {
            fields.insert("version");
        }
        if self.edition_workspace {
            fields.insert("edition");
        }
        if self.rust_version_workspace {
            fields.insert("rust-version");
        }
        if self.license_workspace {
            fields.insert("license");
        }
        fields
    }
}

/// Cargo dependency section kind observed in a crate `Cargo.toml`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub enum CrateDepKind {
    #[default]
    Normal,
    Build,
    Dev,
}

impl CrateDepKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "dependencies",
            Self::Build => "build-dependencies",
            Self::Dev => "dev-dependencies",
        }
    }
}

/// Observed `[package]` and dependency edges for a local path crate referenced outside
/// `[workspace].members` (e.g. `contracts/crates/shared/kernel/domain`).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LocalCrateObserved {
    pub package: CratePackageObserved,
    pub edges: Vec<CrateDepObserved>,
    /// Resolved repo-relative target directories for non-dev `workspace = true` path
    /// dependencies inherited from this external crate's own enclosing workspace.
    pub inherited_path_targets: BTreeMap<String, String>,
    /// Enclosing workspace root when this external crate belongs to its own workspace.
    pub enclosing_workspace_root: Option<String>,
    /// `[workspace.package]` fields from this external crate's own enclosing workspace.
    pub enclosing_workspace_package: Option<WorkspacePackageFields>,
    /// True when this external crate's own enclosing workspace defines `[workspace.lints]`.
    pub enclosing_has_workspace_lints: bool,
    /// Relevant `[workspace.dependencies]` entries from this external crate's own enclosing workspace.
    pub enclosing_workspace_deps: BTreeMap<String, WorkspaceDepObserved>,
    /// Non-empty when resolving this external crate's own enclosing workspace failed.
    pub enclosing_workspace_error: Option<String>,
}

/// Observed manifest metadata for canonical `contracts/crates/shared/kernel/domain/Cargo.toml`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct KernelManifestObserved {
    pub package_name: Option<String>,
    pub lib_name: Option<String>,
    pub lib_path: Option<String>,
    pub has_build_deps: bool,
    pub build_dep_labels: Vec<String>,
    pub parse_error: Option<String>,
}

/// Normalized path reference inside a kernel Rust AST (never executes macros or project code).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct KernelPath {
    pub leading_colon: bool,
    pub segments: Vec<String>,
}

/// Normalized type reference for the supported bounded kernel port subset.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KernelType {
    Unit,
    I64,
    ByteArray16,
    SelfType,
    NamedPath(KernelPath),
    Unsupported(String),
}

/// Normalized method receiver kind for kernel traits and inherent `impl` methods.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KernelReceiver {
    None,
    /// Unqualified `&self` with no explicit lifetime annotation.
    RefSelf,
    /// `&'a self` (explicit lifetime on receiver).
    RefSelfWithLifetime,
    MutRefSelf,
    ValSelf,
    Arbitrary,
}

/// Normalized function/method signature extracted from `syn` AST.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KernelFnSig {
    pub name: String,
    pub public: bool,
    pub is_async: bool,
    pub is_unsafe: bool,
    pub is_const: bool,
    pub has_abi: bool,
    pub is_variadic: bool,
    pub has_generics: bool,
    pub has_type_or_const_generics: bool,
    pub has_where_self_sized: bool,
    pub mentions_self_type: bool,
    pub receiver: KernelReceiver,
    pub param_types: Vec<KernelType>,
    pub return_type: KernelType,
    pub has_body: bool,
    pub unsupported_attr: Option<String>,
}

/// Normalized item inside a kernel `trait { ... }` block.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KernelTraitItem {
    Fn(KernelFnSig),
    AssocType {
        name: String,
        has_default: bool,
        unsupported_attr: Option<String>,
    },
    AssocConst {
        name: String,
        has_default: bool,
        unsupported_attr: Option<String>,
    },
    Unsupported(String),
}

/// Normalized `trait` definition extracted from a kernel module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KernelTraitApi {
    pub public: bool,
    pub is_unsafe: bool,
    pub is_auto: bool,
    pub has_generics: bool,
    pub supertraits: Vec<String>,
    pub has_unsupported_supertrait: Option<String>,
    pub items: Vec<KernelTraitItem>,
    pub unsupported_attr: Option<String>,
}

/// Normalized `struct` definition extracted from a kernel module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KernelStructApi {
    pub public: bool,
    pub has_generics: bool,
    pub unsupported_attr: Option<String>,
}

/// Normalized inherent `impl TargetPath { ... }` block extracted from a kernel module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KernelInherentImpl {
    pub target_path: KernelPath,
    pub is_unsafe: bool,
    pub has_generics: bool,
    pub unsupported_attr: Option<String>,
    pub methods: Vec<KernelFnSig>,
}

/// Target leaf of a flattened Rust `use` statement.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KernelUseTarget {
    Named { orig: String, exported_as: String },
    Glob,
}

/// Normalized unconditional `use` or `pub use` edge inside a kernel module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KernelUseEdge {
    pub leading_colon: bool,
    pub leading_crate: bool,
    pub super_count: usize,
    pub leading_self: bool,
    pub path_segments: Vec<String>,
    pub target: KernelUseTarget,
}

/// Normalized public and local-resolution API surface of one kernel Rust module.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct KernelModuleApi {
    pub traits: BTreeMap<String, KernelTraitApi>,
    pub structs: BTreeMap<String, KernelStructApi>,
    /// Direct unconditional child `mod` declarations in this module (`name -> is_unrestricted_pub`).
    pub submodules: BTreeMap<String, bool>,
    /// Public non-trait/non-struct definitions (enum, type, fn, static, const, union) or
    /// conditional/unsupported declarations occupying a name in this module.
    pub other_items: BTreeMap<String, String>,
    /// Non-public item names and private `use` bindings in this module (used to detect
    /// `E0603` private shadowing of `pub use ...::*` glob re-exports).
    pub private_names: std::collections::BTreeSet<String>,
    /// Reserved primitive/prelude names (`u8`, `i64`, `Send`, `Sync`, `Debug`, `Sized`)
    /// shadowed by a local definition or non-canonical import in this module.
    pub shadowed_reserved_names: std::collections::BTreeSet<String>,
    /// Trait paths implemented via a blanket `impl<..., T, ...> TraitPath for T` in this module
    /// (used to reject `E0119` conflicting blanket impls).
    pub blanket_trait_impls: Vec<KernelPath>,
    pub pub_uses: Vec<KernelUseEdge>,
    pub local_uses: Vec<KernelUseEdge>,
    pub inherent_impls: Vec<KernelInherentImpl>,
}

/// Normalized AST API surface across all unconditionally loaded modules of `shared-kernel-domain`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct KernelCrateApi {
    pub modules: BTreeMap<Vec<String>, KernelModuleApi>,
}

/// Enclosing ancestor `[workspace]` observed above the inspected `workspace_root` inside the repo.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AncestorWorkspaceObserved {
    /// Normalized repo-relative ancestor workspace root (`"."` for repository root, or `"a/b"`).
    pub ancestor_root: String,
    /// Relative path from `ancestor_root` to the inspected child `workspace_root` (e.g. `"sdk"`).
    pub child_rel_in_ancestor: String,
    pub excludes: Vec<String>,
    pub literal_members: Vec<String>,
    pub member_globs: Vec<String>,
    pub default_member_literals: Vec<String>,
    pub default_member_globs: Vec<String>,
    /// Unparsed/unsupported `[workspace].members` entries (e.g. containing `..` or invalid globs)
    /// preserved fail-closed rather than silently discarded.
    pub unparsed_member_patterns: Vec<String>,
    /// Count of additional unparsed `[workspace].members` patterns omitted after cap.
    pub unparsed_member_patterns_omitted: usize,
    /// Unparsed/unsupported `[workspace].default-members` entries preserved fail-closed.
    pub unparsed_default_member_patterns: Vec<String>,
    /// Count of additional unparsed `[workspace].default-members` patterns omitted after cap.
    pub unparsed_default_member_patterns_omitted: usize,
    /// Symlinks along non-excluded ancestor `members`/`default-members` prefixes that resolve
    /// into, alias, or contain the inspected child `workspace_root`.
    pub symlink_alias_conflicts: Vec<String>,
}

/// Observed live Cargo & owner wiring for one installed block (used by `verify` and install).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceWiringSnapshot {
    pub workspace_members: Vec<String>,
    /// Validated literal (non-glob) `[workspace].members` entries (including `"."` if listed),
    /// used to apply Cargo's exact literal-member-overrides-exclude precedence.
    pub workspace_literal_members: Vec<String>,
    /// Validated raw `[workspace].members` glob patterns (e.g. `"crates/*"`).
    pub workspace_member_globs: Vec<String>,
    /// Raw filesystem hit count per `[workspace].members` glob BEFORE applying
    /// `[workspace].exclude` or checking for `Cargo.toml` (matches Cargo semantics).
    pub workspace_member_glob_raw_hits: BTreeMap<String, usize>,
    /// Validated literal (non-glob) `[workspace].default-members` entries (including `"."`).
    pub workspace_default_member_literals: Vec<String>,
    /// Existing non-symlink filesystem entries matching literal `[workspace].default-members`
    /// entries, mapped to `is_dir` (used to distinguish existing excluded paths from missing paths).
    pub workspace_default_member_existing_literals: BTreeMap<String, bool>,
    /// Validated raw `[workspace].default-members` glob patterns (e.g. `"crates/*"`).
    pub workspace_default_member_globs: Vec<String>,
    /// Raw filesystem hit count per `[workspace].default-members` glob (matches Cargo semantics).
    pub workspace_default_member_glob_raw_hits: BTreeMap<String, usize>,
    /// Deduplicated existing filesystem directories matched by `[workspace].default-members`
    /// globs, mapping each unique directory path to the first matching raw glob pattern.
    pub workspace_default_member_matched_dirs: BTreeMap<String, String>,
    /// Count of unique `[workspace].default-members` glob-matched directories omitted after
    /// hitting the recorded directory cap.
    pub workspace_default_member_matched_dirs_overflow: usize,
    /// Enclosing ancestor `[workspace]` definitions inside the repository root.
    pub ancestor_workspaces: Vec<AncestorWorkspaceObserved>,
    /// Validated literal normalized `[workspace].exclude` directory paths.
    pub workspace_excludes: Vec<String>,
    pub workspace_package: WorkspacePackageFields,
    /// True when `[workspace.lints]` is defined as a TOML table in the workspace manifest.
    pub has_workspace_lints: bool,
    pub workspace_dep_keys: BTreeMap<String, WorkspaceDepObserved>,
    pub crate_packages: BTreeMap<String, CratePackageObserved>,
    pub crate_dep_edges: BTreeMap<String, Vec<CrateDepObserved>>,
    pub path_dep_crates: BTreeMap<String, LocalCrateObserved>,
    pub malformed_manifests: Vec<String>,
    pub owner_entries: BTreeMap<String, OwnerEntryObserved>,
    /// Exact raw text of `<ws_root>/Cargo.toml` captured during wiring inspection (eliminates
    /// double-read TOCTOU between preflight validation and Phase 5 patching).
    pub raw_workspace_cargo: Option<String>,
    /// Exact raw text of `<ws_root>/dependency-owners.toml` captured during wiring inspection.
    pub raw_owners_toml: Option<String>,
    /// Canonical repo-relative paths of ALL structural Cargo/owner manifests read during wiring
    /// inspection (`<ws_root>/Cargo.toml`, `<ws_root>/dependency-owners.toml`, workspace members,
    /// local path-dep crates, enclosing external workspaces, and enclosing ancestor workspaces),
    /// mapped to the exact SHA-256 hex digest of the bytes parsed during inspection.
    pub inspected_manifest_digests: BTreeMap<String, String>,
}

/// Symlink-resolved, mount-case-aware physical path identity used to detect filesystem
/// aliasing across case-insensitive mounts, symlinks, and hardlinks.
#[derive(Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct PhysicalPathKey {
    /// Canonical slash-separated path (case-folded when its deepest existing ancestor lives
    /// on a case-insensitive filesystem).
    pub canonical_path: String,
    /// Optional Unix `(dev, ino)` identity when the target path already exists on disk.
    pub file_id: Option<(u64, u64)>,
}

impl PhysicalPathKey {
    /// Returns `true` when two physical path keys refer to the exact same filesystem entry.
    pub fn same_target(&self, other: &Self) -> bool {
        self.canonical_path == other.canonical_path
            || (self.file_id.is_some() && self.file_id == other.file_id)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CrateDepObserved {
    pub key: String,
    pub kind: CrateDepKind,
    pub workspace: bool,
    pub optional: Option<bool>,
    pub version: Option<String>,
    pub git: Option<String>,
    pub rev: Option<String>,
    pub branch: Option<String>,
    pub tag: Option<String>,
    pub path: Option<String>,
    pub registry: Option<String>,
    pub registry_index: Option<String>,
    pub package_alias: Option<String>,
    pub default_features: Option<bool>,
    /// True when the dependency used deprecated underscored `default_features` (rejected in Edition 2024).
    pub uses_underscore_default_features: bool,
    pub features: Vec<String>,
    pub target_cfg: Option<String>,
    /// Unrecognized or extra keys present on the crate dependency table.
    pub extra_keys: Vec<String>,
    /// Source/alias/feature keys whose TOML value type was malformed (fail-closed).
    pub invalid_keys: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WorkspaceDepObserved {
    pub version: Option<String>,
    pub git: Option<String>,
    pub rev: Option<String>,
    pub branch: Option<String>,
    pub tag: Option<String>,
    pub path: Option<String>,
    pub registry: Option<String>,
    pub registry_index: Option<String>,
    pub package_alias: Option<String>,
    pub default_features: Option<bool>,
    /// True when `[workspace.dependencies]` used deprecated underscored `default_features` (rejected when inherited in Edition 2024).
    pub uses_underscore_default_features: bool,
    pub features: Vec<String>,
    /// True whenever the raw `features` key is present (even if `features = []`).
    pub has_features_key: bool,
    /// Unrecognized or extra keys present on the workspace dependency table.
    pub extra_keys: Vec<String>,
    /// Source/alias/feature keys whose TOML value type was malformed (fail-closed).
    pub invalid_keys: Vec<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct OwnerEntryObserved {
    /// True when `[owners.<key>]` is a legacy string-array entry (`key = ["crate-a", ...]`)
    /// rather than a `[owners.<key>]` TOML table.
    pub is_legacy_array: bool,
    pub crate_path: Option<String>,
    pub package: Option<String>,
    pub block_id: Option<String>,
    pub mode: Option<String>,
    pub notice_sha256: Option<String>,
    /// Crates declared via catalog-managed `owns_external = [...]` or a legacy string-array entry.
    pub owns_external: Vec<String>,
    /// Crates declared via legacy/SDK `external = [...]`.
    pub legacy_external: Vec<String>,
    /// True whenever the raw `external` key is present on `[owners.<key>]`.
    pub has_legacy_external_key: bool,
}

/// Read-only access to the immutable catalog index, on-demand manifests, and verified sources.
pub trait CatalogStore {
    fn load_index(&self) -> Result<CatalogSnapshot>;
    fn load_manifest(&self, id: &str) -> Result<BlockManifest>;
    fn read_template_file(&self, block: &BlockManifest, rel_path: &str) -> Result<Vec<u8>>;
    fn has_distribution_bundle(&self, block: &BlockManifest) -> Result<bool>;
    fn read_distribution_file(&self, block: &BlockManifest, rel_path: &str) -> Result<Vec<u8>>;
    /// Canonical repo-relative paths and exact SHA-256 hex digests of any in-repo catalog files
    /// (indexes, selected manifests, templates, or in-repo cache files) read by this store.
    fn in_repo_read_digests(&self) -> BTreeMap<String, String> {
        BTreeMap::new()
    }
}

/// Read-only inspection and non-destructive TOML rendering for consumer workspaces.
///
/// NOTE: File writes NEVER happen through this port. All mutations flow through
/// `hachi.change_plan/v1` and Hachi's single transactional `hachi_apply_plan` journal.
pub trait WorkspaceStore {
    fn read_file(&self, rel_path: &str) -> Result<Option<String>>;
    /// Read `.hachi/blocks.lock.toml` once, returning both the parsed [`BlocksLock`] and the
    /// exact raw file text (`None` if absent) so planners bind write preconditions to the exact
    /// snapshot they planned from without a second disk read.
    fn read_lock_with_raw(&self) -> Result<(BlocksLock, Option<String>)>;
    fn read_lock(&self) -> Result<BlocksLock> {
        self.read_lock_with_raw().map(|(lock, _)| lock)
    }
    fn render_lock(&self, lock: &BlocksLock) -> Result<String>;
    fn scan_local_owners(&self, target: Option<&str>) -> Result<WorkspaceLocalView>;
    /// Scan local owners strictly inside the caller's effective `workspace_root`
    /// (never falling back to default sibling target directories like `sdk/` or `backend/`).
    fn scan_local_owners_in_workspace(
        &self,
        target: &str,
        workspace_root: &str,
    ) -> Result<WorkspaceLocalView>;
    fn patch_cargo_workspace_non_destructive(
        &self,
        cargo_toml: &str,
        members: &[String],
        workspace_deps: &[WorkspaceDepSpec],
    ) -> Result<String>;
    fn render_canonical_crate_cargo_toml(
        &self,
        package_name: &str,
        lib_name: &str,
        ws_package: &WorkspacePackageFields,
        fallback_msrv: &str,
        edges: &[CrateDepEdgeSpec],
    ) -> Result<String>;
    fn patch_dependency_owners_non_destructive(
        &self,
        owners_toml: Option<&str>,
        entries: &[OwnerEntrySpec],
    ) -> Result<String>;
    fn inspect_workspace_wiring(&self, workspace_root: &str) -> Result<WorkspaceWiringSnapshot>;
    /// Re-inspect workspace wiring using effective post-install literal members (re-expanding
    /// existing on-disk subtrees un-excluded by `planned_literal_members`, without flagging the
    /// planned new member directories themselves as missing `Cargo.toml` before writes).
    fn inspect_workspace_wiring_with_planned_members(
        &self,
        workspace_root: &str,
        planned_literal_members: &[String],
    ) -> Result<WorkspaceWiringSnapshot>;
    fn resolve_physical_path_key(&self, repo_rel_path: &str) -> Result<PhysicalPathKey>;
    fn inspect_canonical_kernel_manifest(&self) -> Result<Option<KernelManifestObserved>>;
    fn inspect_canonical_kernel_api(
        &self,
        root_file: &str,
    ) -> Result<std::result::Result<KernelCrateApi, String>>;
}

/// Cryptographic SHA-256 hashing port.
pub trait DigestPort {
    fn sha256_hex(&self, bytes: &[u8]) -> String;
}
