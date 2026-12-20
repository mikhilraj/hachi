//! Shared canonical `shared-kernel-domain` package, path, and normalized port-contract verifier.
//!
//! Used identically by `install.rs` (before writes) and `verify.rs` (post-install). All Rust
//! syntax parsing lives in `blocks-infrastructure` via `shared-syntax-infrastructure` (`syn`)
//! behind `WorkspaceStore::inspect_canonical_kernel_api`.
//!
//! # Bounded Supported Subset (Conservative Refusal Scope)
//! This verifier intentionally avoids re-implementing `rustc`. It validates a strict, documented
//! unconditional subset of `contracts/crates/shared/kernel/domain` and fails closed conservatively
//! outside that subset:
//! - Exact package name (`shared-kernel-domain`), canonical lib name (`shared_kernel_domain`),
//!   canonical directory (`contracts/crates/shared/kernel/domain`), zero build-dependencies.
//! - Unconditional `pub` traits/structs, `pub use` re-exports, and inherent `impl` blocks resolved
//!   to exact crate-local `DefId`s (no `#[cfg]`, `#[cfg_attr]`, or proc-macro attrs on port items).
//! - Required methods match exact synchronous non-generic signatures; extra trait items must be
//!   ordinary dyn-safe defaulted methods or explicit `where Self: Sized` defaulted helpers (no
//!   associated types, associated consts, un-defaulted methods, async methods, or `Self`-typed args
//!   without `where Self: Sized`).
//! - Conservative refusal when port-defining modules shadow reserved names (`u8`, `i64`, `Send`,
//!   `Sync`, `Debug`, `Sized`, `core`, `std`, `fmt`, `marker` via direct items, explicit imports,
//!   or local/public wildcard globs), use non-local wildcard globs, use local module imports or
//!   aliases (`use crate::mod as alias;`), declare blanket impls targeting the required trait or
//!   an unresolvable trait path, have competing ambiguous glob exports, have private names
//!   shadowing a `pub use ...::*` glob export, reference duplicate module files via `#[path]`, or
//!   exceed the bounded re-export convergence / slot / visit limits.

use crate::ports::{
    KernelCrateApi, KernelFnSig, KernelModuleApi, KernelPath, KernelReceiver, KernelTraitApi,
    KernelTraitItem, KernelType, KernelUseEdge, KernelUseTarget, WorkspaceStore,
    WorkspaceWiringSnapshot,
};
use blocks_domain::model::BlockManifest;
use shared_kernel_domain::error::Result;
use std::collections::{BTreeMap, BTreeSet};

/// Canonical repo-relative directory of Hachi's shared kernel domain crate.
pub const CANONICAL_KERNEL_DIR: &str = "contracts/crates/shared/kernel/domain";
/// Canonical Cargo package name of Hachi's shared kernel domain crate.
pub const CANONICAL_KERNEL_PKG: &str = "shared-kernel-domain";
/// Canonical Rust library crate identifier expected by generated kernel facades.
pub const CANONICAL_KERNEL_LIB: &str = "shared_kernel_domain";

/// Maximum kernel modules accepted by the semantic resolver (units: modules; shipped default: 64).
const MAX_RESOLVED_MODULES: usize = 64;
/// Maximum fixed-point propagation rounds for `pub use` / `use` re-export chains (units: hops;
/// shipped default: 32 hops; resolver fails closed if the graph has not strictly converged).
const MAX_REEXPORT_HOPS: usize = 32;
/// Maximum total `(module, name)` slots retained across `pub_exports` or `lexical_scope`
/// (units: slots; shipped default: 8_192 slots; safe bound capping peak resolver heap).
const MAX_RESOLVED_SLOTS: usize = 8_192;
/// Maximum total `use` / `pub use` edges accepted across all modules before allocating per-edge
/// target-index caches (units: edges; shipped default: 4_096 edges; bounds pre-resolution heap).
const MAX_KERNEL_USE_EDGES: usize = 4_096;
const _: () = assert!(MAX_KERNEL_USE_EDGES <= u16::MAX as usize);
/// Maximum total `use` edge slot evaluations across fixed-point resolution (units: visits;
/// shipped default: 65_536 visits; safe bound capping CPU work on high fan-in glob graphs).
const MAX_RESOLUTION_EDGE_VISITS: usize = 65_536;

fn is_reserved_contract_name(name: &str) -> bool {
    matches!(
        name,
        "u8" | "i64" | "Send" | "Sync" | "Debug" | "Sized" | "core" | "std" | "fmt" | "marker"
    )
}

/// Canonical kernel port contract required by a `reuse_kernel_port = true` catalog block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequiredKernelPort {
    /// `shared_kernel_domain::{Clock, Timestamp}` with `Clock::now(&self) -> Timestamp`,
    /// `Timestamp::from_unix_millis(i64) -> Timestamp/Self`, and `Timestamp::as_unix_millis(&self|self) -> i64`.
    Clock,
    /// `shared_kernel_domain::IdFactory` with `IdFactory::new_id(&self) -> [u8; 16]`.
    IdFactory,
}

impl RequiredKernelPort {
    pub fn for_block(block: &BlockManifest) -> Option<Self> {
        if !block.reuse_kernel_port {
            return None;
        }
        match block.capability.as_str() {
            "clock" => Some(Self::Clock),
            "id" => Some(Self::IdFactory),
            _ => None,
        }
    }
}

/// Authoritative shared evaluation of a workspace's `shared-kernel-domain` for one block.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KernelPortDecision {
    /// Block does not opt into kernel port reuse (`reuse_kernel_port = false`).
    NotApplicable,
    /// Neither canonical kernel crate nor `[workspace.dependencies].shared-kernel-domain` exists.
    Absent,
    /// Canonical kernel crate exists at exact path/package/lib name, workspace wiring (if present)
    /// is exact, and the required port is unconditionally exported at crate root in the supported subset.
    Compatible,
    /// Kernel path, package/lib name, manifest TOML, build-deps, or `[workspace.dependencies]` is misconfigured.
    InvalidConfig { path: String, message: String },
    /// Canonical kernel exists but lacks the block's required port or falls outside the supported subset.
    IncompatiblePort { path: String, message: String },
}

/// Normalize a workspace-relative path (e.g. `backend` + `../contracts/crates/shared/kernel/domain`)
/// into a clean repo-relative slash-separated path without touching the filesystem.
pub fn normalize_joined_rel_path(base: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in base.split('/').chain(rel.split('/')) {
        match seg {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// Compute the workspace-relative path from `ws_root` to `contracts/crates/shared/kernel/domain`.
pub fn relative_path_to_canonical_kernel(ws_root: &str) -> String {
    let depth = ws_root
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .count();
    let mut prefix = String::new();
    for _ in 0..depth {
        prefix.push_str("../");
    }
    format!("{prefix}{CANONICAL_KERNEL_DIR}")
}

/// Shared canonical package, path, and exported required-port verification used by both
/// `install.rs` (pre-write) and `verify.rs` (post-install).
pub fn evaluate_kernel_port_for_block(
    workspace: &impl WorkspaceStore,
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
    block: &BlockManifest,
) -> Result<KernelPortDecision> {
    if !block.reuse_kernel_port {
        return Ok(KernelPortDecision::NotApplicable);
    }
    let Some(required_port) = RequiredKernelPort::for_block(block) else {
        return Ok(KernelPortDecision::InvalidConfig {
            path: format!("{CANONICAL_KERNEL_DIR}/Cargo.toml"),
            message: format!(
                "block '{}' declares reuse_kernel_port = true for capability '{}' which has no registered kernel port verifier",
                block.id, block.capability
            ),
        });
    };
    evaluate_kernel_port(workspace, ws_root, wiring, required_port, &block.id)
}

/// Evaluates whether `shared-kernel-domain` is absent, misconfigured, incompatible, or
/// canonically compatible for `required_port`.
pub fn evaluate_kernel_port(
    workspace: &impl WorkspaceStore,
    ws_root: &str,
    wiring: &WorkspaceWiringSnapshot,
    required_port: RequiredKernelPort,
    block_id: &str,
) -> Result<KernelPortDecision> {
    let ws_dep = wiring.workspace_dep_keys.get(CANONICAL_KERNEL_PKG);
    let canonical_manifest = workspace.inspect_canonical_kernel_manifest()?;

    if ws_dep.is_none() && canonical_manifest.is_none() {
        return Ok(KernelPortDecision::Absent);
    }

    // 1. Validate `[workspace.dependencies].shared-kernel-domain` whenever declared.
    if let Some(obs) = ws_dep {
        let ws_cargo_path = format!("{ws_root}/Cargo.toml");
        let resolved = obs
            .path
            .as_deref()
            .and_then(|p| normalize_joined_rel_path(ws_root, p));
        if resolved.as_deref() != Some(CANONICAL_KERNEL_DIR) {
            return Ok(KernelPortDecision::InvalidConfig {
                path: ws_cargo_path,
                message: format!(
                    "{ws_root}/Cargo.toml [workspace.dependencies].{CANONICAL_KERNEL_PKG} path '{:?}' does not resolve to canonical '{CANONICAL_KERNEL_DIR}'",
                    obs.path
                ),
            });
        }
        if obs.git.is_some()
            || obs.rev.is_some()
            || obs.branch.is_some()
            || obs.tag.is_some()
            || obs.version.is_some()
            || obs.registry.is_some()
            || obs.registry_index.is_some()
            || obs.package_alias.is_some()
            || obs.default_features.is_some()
            || !obs.features.is_empty()
            || !obs.invalid_keys.is_empty()
        {
            return Ok(KernelPortDecision::InvalidConfig {
                path: ws_cargo_path,
                message: format!(
                    "{ws_root}/Cargo.toml [workspace.dependencies].{CANONICAL_KERNEL_PKG} has unexpected source/alias/feature override ({obs:?})"
                ),
            });
        }
    }

    // 2. Validate canonical `contracts/crates/shared/kernel/domain/Cargo.toml` package & lib name.
    let kernel_cargo_path = format!("{CANONICAL_KERNEL_DIR}/Cargo.toml");
    let Some(manifest) = canonical_manifest else {
        return Ok(KernelPortDecision::InvalidConfig {
            path: kernel_cargo_path,
            message: format!(
                "{ws_root}/Cargo.toml references '{CANONICAL_KERNEL_PKG}' but canonical '{CANONICAL_KERNEL_DIR}/Cargo.toml' is missing"
            ),
        });
    };
    if let Some(err) = manifest.parse_error {
        return Ok(KernelPortDecision::InvalidConfig {
            path: kernel_cargo_path,
            message: format!(
                "malformed canonical kernel manifest '{CANONICAL_KERNEL_DIR}/Cargo.toml': {err}"
            ),
        });
    }
    if manifest.package_name.as_deref() != Some(CANONICAL_KERNEL_PKG) {
        return Ok(KernelPortDecision::InvalidConfig {
            path: kernel_cargo_path,
            message: format!(
                "canonical '{CANONICAL_KERNEL_DIR}/Cargo.toml' [package].name '{:?}' != expected '{CANONICAL_KERNEL_PKG}'",
                manifest.package_name
            ),
        });
    }
    if let Some(lib_name) = manifest.lib_name.as_deref()
        && lib_name != CANONICAL_KERNEL_LIB
    {
        return Ok(KernelPortDecision::InvalidConfig {
            path: kernel_cargo_path,
            message: format!(
                "canonical '{CANONICAL_KERNEL_DIR}/Cargo.toml' [lib].name '{lib_name}' != expected '{CANONICAL_KERNEL_LIB}'"
            ),
        });
    }
    if manifest.has_build_deps {
        return Ok(KernelPortDecision::InvalidConfig {
            path: kernel_cargo_path,
            message: format!(
                "canonical '{CANONICAL_KERNEL_DIR}/Cargo.toml' pure kernel domain crate has forbidden build-dependencies: {:?}",
                manifest.build_dep_labels
            ),
        });
    }

    // 3. Extract normalized AST surface via `shared-syntax-infrastructure` (`syn`) in infrastructure.
    let lib_rel = manifest.lib_path.as_deref().unwrap_or("src/lib.rs");
    let root_file = normalize_joined_rel_path(CANONICAL_KERNEL_DIR, lib_rel).ok_or_else(|| {
        shared_kernel_domain::error::HachiError::InvalidManifest(format!(
            "invalid [lib].path '{lib_rel}' in '{CANONICAL_KERNEL_DIR}/Cargo.toml'"
        ))
    })?;
    if !root_file.starts_with(&format!("{CANONICAL_KERNEL_DIR}/")) {
        return Ok(KernelPortDecision::InvalidConfig {
            path: kernel_cargo_path,
            message: format!(
                "canonical '{CANONICAL_KERNEL_DIR}/Cargo.toml' [lib].path '{lib_rel}' escapes '{CANONICAL_KERNEL_DIR}'"
            ),
        });
    }

    let api = match workspace.inspect_canonical_kernel_api(&root_file)? {
        Ok(api) => api,
        Err(reason) => {
            return Ok(KernelPortDecision::IncompatiblePort {
                path: root_file,
                message: format!(
                    "failed to inspect canonical '{CANONICAL_KERNEL_PKG}' exports for '{block_id}': {reason}"
                ),
            });
        }
    };

    match verify_kernel_api(&api, required_port, block_id) {
        Ok(()) => Ok(KernelPortDecision::Compatible),
        Err(message) => Ok(KernelPortDecision::IncompatiblePort {
            path: root_file,
            message,
        }),
    }
}

// ---------------------------------------------------------------------------
// Pure Normalized Semantic Resolver & Conservative Port Contract Verifier
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum DefKind {
    Trait,
    Struct,
    Module,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct DefId<'a> {
    mod_idx: usize,
    name: &'a str,
    kind: DefKind,
}

/// Compact `Copy` public export slot tracking provenance without heap allocations per slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ExportSlot<'a> {
    Direct(DefId<'a>),
    ExplicitUse {
        def: DefId<'a>,
        source_edge: u16,
    },
    /// Explicit `pub use` targeting an external, conditional, or unresolved item; overrides
    /// wildcard globs fail-closed while allowing the same `source_edge` to upgrade once resolved.
    ExternalOpaque {
        source_edge: Option<u16>,
    },
    Glob {
        def: DefId<'a>,
        source_edge: u16,
    },
    /// Wildcard glob contribution originating from an opaque/provisional target; upgrades cleanly
    /// if the same glob edge resolves on a later round, never overrides explicit exports, and
    /// conflicts (`AmbiguousGlob`) against a different glob edge.
    GlobOpaque {
        source_edge: u16,
    },
    AmbiguousGlob,
    Ambiguous,
    ShadowedByPrivate,
}

impl<'a> ExportSlot<'a> {
    fn resolved_def(self) -> Option<DefId<'a>> {
        match self {
            Self::Direct(d) | Self::ExplicitUse { def: d, .. } | Self::Glob { def: d, .. } => {
                Some(d)
            }
            Self::ExternalOpaque { .. }
            | Self::GlobOpaque { .. }
            | Self::AmbiguousGlob
            | Self::Ambiguous
            | Self::ShadowedByPrivate => None,
        }
    }
}

/// Compact `Copy` lexical scope slot rebuilt strictly from converged public exports plus
/// converged local `use` statements (never stale across glob-to-explicit overrides).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LexSlot<'a> {
    Direct(DefId<'a>),
    ExplicitUse {
        def: DefId<'a>,
        source_edge: Option<u16>,
    },
    /// Explicit local `use` targeting an external, private, or unresolved item; overrides globs
    /// fail-closed while allowing the same `source_edge` to upgrade if resolved on a later round.
    ExternalOpaque {
        source_edge: Option<u16>,
    },
    Glob {
        def: DefId<'a>,
        source_edge: Option<u16>,
    },
    /// Wildcard glob contribution originating from an opaque/provisional target; upgrades cleanly
    /// if the same glob edge resolves on a later round and never masks explicit imports.
    GlobOpaque {
        source_edge: Option<u16>,
    },
    AmbiguousGlob,
    Ambiguous,
}

impl<'a> LexSlot<'a> {
    fn resolved_def(self) -> Option<DefId<'a>> {
        match self {
            Self::Direct(d) | Self::ExplicitUse { def: d, .. } | Self::Glob { def: d, .. } => {
                Some(d)
            }
            Self::ExternalOpaque { .. }
            | Self::GlobOpaque { .. }
            | Self::AmbiguousGlob
            | Self::Ambiguous => None,
        }
    }
}

struct ResolvedCrate<'a> {
    mod_paths: Vec<&'a [String]>,
    mod_apis: Vec<&'a KernelModuleApi>,
    path_to_idx: BTreeMap<&'a [String], usize>,
    pub_exports: Vec<BTreeMap<&'a str, ExportSlot<'a>>>,
    lexical_scope: Vec<BTreeMap<&'a str, LexSlot<'a>>>,
    modules_with_external_glob: Vec<bool>,
    modules_with_module_alias: Vec<bool>,
    glob_shadowed_reserved: Vec<BTreeSet<&'a str>>,
    inherent_methods: BTreeMap<DefId<'a>, Vec<(usize, &'a KernelFnSig)>>,
}

/// Verifies a normalized [`KernelCrateApi`] against `required` within the bounded supported subset.
pub fn verify_kernel_api(
    api: &KernelCrateApi,
    required: RequiredKernelPort,
    block_id: &str,
) -> std::result::Result<(), String> {
    let resolved = resolve_crate_symbols(api)?;
    let root_idx = *resolved
        .path_to_idx
        .get([].as_slice())
        .ok_or_else(|| "canonical kernel crate root exports could not be resolved".to_string())?;
    let root_exports = &resolved.pub_exports[root_idx];

    match required {
        RequiredKernelPort::IdFactory => verify_id_factory(&resolved, root_exports, block_id),
        RequiredKernelPort::Clock => verify_clock(&resolved, root_exports, block_id),
    }
}

fn merge_export_slot<'a>(
    existing: Option<ExportSlot<'a>>,
    incoming: ExportSlot<'a>,
) -> Option<ExportSlot<'a>> {
    match (existing, incoming) {
        (None, slot) => Some(slot),
        (
            Some(
                ExportSlot::Direct(_)
                | ExportSlot::ExplicitUse { .. }
                | ExportSlot::ExternalOpaque { .. },
            ),
            ExportSlot::Glob { .. } | ExportSlot::GlobOpaque { .. } | ExportSlot::AmbiguousGlob,
        ) => None,
        (
            Some(ExportSlot::ShadowedByPrivate),
            ExportSlot::Glob { .. } | ExportSlot::GlobOpaque { .. } | ExportSlot::AmbiguousGlob,
        ) => None,
        (Some(ExportSlot::Ambiguous), _) => None,
        (
            Some(ExportSlot::AmbiguousGlob),
            ExportSlot::Glob { .. } | ExportSlot::GlobOpaque { .. } | ExportSlot::AmbiguousGlob,
        ) => None,
        (
            Some(ExportSlot::Glob {
                def: a,
                source_edge: ea,
            }),
            ExportSlot::Glob {
                def: b,
                source_edge: eb,
            },
        ) => {
            if a == b {
                None
            } else if ea == eb {
                Some(ExportSlot::Glob {
                    def: b,
                    source_edge: eb,
                })
            } else {
                Some(ExportSlot::AmbiguousGlob)
            }
        }
        (
            Some(ExportSlot::GlobOpaque { source_edge: ea }),
            ExportSlot::Glob {
                def: b,
                source_edge: eb,
            },
        ) => {
            if ea == eb {
                Some(ExportSlot::Glob {
                    def: b,
                    source_edge: eb,
                })
            } else {
                Some(ExportSlot::AmbiguousGlob)
            }
        }
        (
            Some(ExportSlot::Glob {
                source_edge: ea, ..
            }),
            ExportSlot::GlobOpaque { source_edge: eb },
        ) => {
            if ea == eb {
                Some(ExportSlot::GlobOpaque { source_edge: eb })
            } else {
                Some(ExportSlot::AmbiguousGlob)
            }
        }
        (
            Some(ExportSlot::GlobOpaque { source_edge: ea }),
            ExportSlot::GlobOpaque { source_edge: eb },
        ) => {
            if ea == eb {
                None
            } else {
                Some(ExportSlot::AmbiguousGlob)
            }
        }
        (
            Some(ExportSlot::Glob { .. } | ExportSlot::GlobOpaque { .. }),
            ExportSlot::AmbiguousGlob,
        ) => Some(ExportSlot::AmbiguousGlob),
        (
            Some(
                ExportSlot::Glob { .. } | ExportSlot::GlobOpaque { .. } | ExportSlot::AmbiguousGlob,
            ),
            ExportSlot::ExplicitUse { def, source_edge },
        ) => Some(ExportSlot::ExplicitUse { def, source_edge }),
        (
            Some(
                ExportSlot::Glob { .. } | ExportSlot::GlobOpaque { .. } | ExportSlot::AmbiguousGlob,
            ),
            ExportSlot::ExternalOpaque { source_edge },
        ) => Some(ExportSlot::ExternalOpaque { source_edge }),
        (Some(ExportSlot::Direct(a)), ExportSlot::ExplicitUse { def: b, .. }) => {
            if a == b {
                None
            } else {
                Some(ExportSlot::Ambiguous)
            }
        }
        (
            Some(ExportSlot::ExplicitUse {
                def: a,
                source_edge: ea,
            }),
            ExportSlot::ExplicitUse {
                def: b,
                source_edge: eb,
            },
        ) => {
            if a == b {
                None
            } else if ea == eb {
                Some(ExportSlot::ExplicitUse {
                    def: b,
                    source_edge: eb,
                })
            } else {
                Some(ExportSlot::Ambiguous)
            }
        }
        (
            Some(ExportSlot::ExternalOpaque {
                source_edge: Some(ea),
            }),
            ExportSlot::ExplicitUse {
                def: b,
                source_edge: eb,
            },
        ) if ea == eb => Some(ExportSlot::ExplicitUse {
            def: b,
            source_edge: eb,
        }),
        (
            Some(ExportSlot::ExplicitUse {
                source_edge: ea, ..
            }),
            ExportSlot::ExternalOpaque {
                source_edge: Some(eb),
            },
        ) if ea == eb => Some(ExportSlot::ExternalOpaque {
            source_edge: Some(eb),
        }),
        (
            Some(ExportSlot::ExternalOpaque { source_edge: ea }),
            ExportSlot::ExternalOpaque { source_edge: eb },
        ) => {
            if ea == eb {
                None
            } else {
                Some(ExportSlot::Ambiguous)
            }
        }
        (
            Some(
                ExportSlot::Direct(_)
                | ExportSlot::ExplicitUse { .. }
                | ExportSlot::ExternalOpaque { .. },
            ),
            ExportSlot::ExternalOpaque { .. } | ExportSlot::ExplicitUse { .. },
        ) => Some(ExportSlot::Ambiguous),
        (Some(ExportSlot::ShadowedByPrivate), ExportSlot::ExplicitUse { def, source_edge }) => {
            Some(ExportSlot::ExplicitUse { def, source_edge })
        }
        (Some(ExportSlot::ShadowedByPrivate), ExportSlot::ExternalOpaque { source_edge }) => {
            Some(ExportSlot::ExternalOpaque { source_edge })
        }
        (Some(cur), ExportSlot::ShadowedByPrivate) => {
            if matches!(
                cur,
                ExportSlot::Glob { .. } | ExportSlot::GlobOpaque { .. } | ExportSlot::AmbiguousGlob
            ) {
                Some(ExportSlot::ShadowedByPrivate)
            } else if matches!(cur, ExportSlot::ShadowedByPrivate) {
                None
            } else {
                Some(ExportSlot::Ambiguous)
            }
        }
        (_, ExportSlot::Ambiguous) => Some(ExportSlot::Ambiguous),
        (_, ExportSlot::Direct(_)) => None,
    }
}

fn merge_lex_slot<'a>(existing: Option<LexSlot<'a>>, incoming: LexSlot<'a>) -> Option<LexSlot<'a>> {
    match (existing, incoming) {
        (None, slot) => Some(slot),
        (
            Some(LexSlot::Direct(_) | LexSlot::ExplicitUse { .. } | LexSlot::ExternalOpaque { .. }),
            LexSlot::Glob { .. } | LexSlot::GlobOpaque { .. } | LexSlot::AmbiguousGlob,
        ) => None,
        (Some(LexSlot::Ambiguous), _) => None,
        (
            Some(LexSlot::AmbiguousGlob),
            LexSlot::Glob { .. } | LexSlot::GlobOpaque { .. } | LexSlot::AmbiguousGlob,
        ) => None,
        (
            Some(LexSlot::Glob {
                def: a,
                source_edge: ea,
            }),
            LexSlot::Glob {
                def: b,
                source_edge: eb,
            },
        ) => {
            if a == b {
                None
            } else if ea.is_some() && ea == eb {
                Some(LexSlot::Glob {
                    def: b,
                    source_edge: eb,
                })
            } else {
                Some(LexSlot::AmbiguousGlob)
            }
        }
        (
            Some(LexSlot::GlobOpaque { source_edge: ea }),
            LexSlot::Glob {
                def: b,
                source_edge: eb,
            },
        ) => {
            if ea.is_some() && ea == eb {
                Some(LexSlot::Glob {
                    def: b,
                    source_edge: eb,
                })
            } else {
                Some(LexSlot::AmbiguousGlob)
            }
        }
        (
            Some(LexSlot::Glob {
                source_edge: ea, ..
            }),
            LexSlot::GlobOpaque { source_edge: eb },
        ) => {
            if ea.is_some() && ea == eb {
                Some(LexSlot::GlobOpaque { source_edge: eb })
            } else {
                Some(LexSlot::AmbiguousGlob)
            }
        }
        (
            Some(LexSlot::GlobOpaque { source_edge: ea }),
            LexSlot::GlobOpaque { source_edge: eb },
        ) => {
            if ea == eb {
                None
            } else {
                Some(LexSlot::AmbiguousGlob)
            }
        }
        (Some(LexSlot::Glob { .. } | LexSlot::GlobOpaque { .. }), LexSlot::AmbiguousGlob) => {
            Some(LexSlot::AmbiguousGlob)
        }
        (
            Some(LexSlot::Glob { .. } | LexSlot::GlobOpaque { .. } | LexSlot::AmbiguousGlob),
            LexSlot::ExplicitUse { def, source_edge },
        ) => Some(LexSlot::ExplicitUse { def, source_edge }),
        (
            Some(LexSlot::Glob { .. } | LexSlot::GlobOpaque { .. } | LexSlot::AmbiguousGlob),
            LexSlot::ExternalOpaque { source_edge },
        ) => Some(LexSlot::ExternalOpaque { source_edge }),
        (Some(LexSlot::Direct(a)), LexSlot::ExplicitUse { def: b, .. }) => {
            if a == b {
                None
            } else {
                Some(LexSlot::Ambiguous)
            }
        }
        (
            Some(LexSlot::ExplicitUse {
                def: a,
                source_edge: ea,
            }),
            LexSlot::ExplicitUse {
                def: b,
                source_edge: eb,
            },
        ) => {
            if a == b {
                None
            } else if ea.is_some() && ea == eb {
                Some(LexSlot::ExplicitUse {
                    def: b,
                    source_edge: eb,
                })
            } else {
                Some(LexSlot::Ambiguous)
            }
        }
        (
            Some(LexSlot::ExternalOpaque {
                source_edge: Some(ea),
            }),
            LexSlot::ExplicitUse {
                def: b,
                source_edge: Some(eb),
            },
        ) if ea == eb => Some(LexSlot::ExplicitUse {
            def: b,
            source_edge: Some(eb),
        }),
        (
            Some(LexSlot::ExplicitUse {
                source_edge: Some(ea),
                ..
            }),
            LexSlot::ExternalOpaque {
                source_edge: Some(eb),
            },
        ) if ea == eb => Some(LexSlot::ExternalOpaque {
            source_edge: Some(eb),
        }),
        (
            Some(LexSlot::ExternalOpaque { source_edge: ea }),
            LexSlot::ExternalOpaque { source_edge: eb },
        ) => {
            if ea == eb {
                None
            } else {
                Some(LexSlot::Ambiguous)
            }
        }
        (
            Some(LexSlot::Direct(_) | LexSlot::ExplicitUse { .. } | LexSlot::ExternalOpaque { .. }),
            LexSlot::ExternalOpaque { .. } | LexSlot::ExplicitUse { .. },
        ) => Some(LexSlot::Ambiguous),
        (Some(LexSlot::Direct(a)), LexSlot::Direct(b)) => {
            if a == b {
                None
            } else {
                Some(LexSlot::Ambiguous)
            }
        }
        (_, LexSlot::Ambiguous) => Some(LexSlot::Ambiguous),
        (_, LexSlot::Direct(b)) => Some(LexSlot::Direct(b)),
    }
}

fn insert_bounded_slot<'a, V>(
    map: &mut BTreeMap<&'a str, V>,
    key: &'a str,
    val: V,
    counter: &mut usize,
    label: &str,
) -> std::result::Result<(), String> {
    if !map.contains_key(key) {
        if *counter >= MAX_RESOLVED_SLOTS {
            return Err(format!(
                "canonical '{CANONICAL_KERNEL_PKG}' exceeds resolver {label} cap ({MAX_RESOLVED_SLOTS})"
            ));
        }
        *counter += 1;
    }
    map.insert(key, val);
    Ok(())
}

fn insert_bounded_round_delta<'a, V>(
    base: &BTreeMap<&'a str, V>,
    delta: &mut BTreeMap<&'a str, V>,
    key: &'a str,
    val: V,
    base_total: usize,
    round_new_total: &mut usize,
    label: &str,
) -> std::result::Result<(), String> {
    if !base.contains_key(key) && !delta.contains_key(key) {
        if base_total.saturating_add(*round_new_total) >= MAX_RESOLVED_SLOTS {
            return Err(format!(
                "canonical '{CANONICAL_KERNEL_PKG}' exceeds resolver {label} cap ({MAX_RESOLVED_SLOTS})"
            ));
        }
        *round_new_total += 1;
    }
    delta.insert(key, val);
    Ok(())
}

fn recompute_pub_glob_slot<'a>(
    mod_idx: usize,
    name: &'a str,
    mod_apis: &[&'a KernelModuleApi],
    pub_use_targets: &[Vec<Option<usize>>],
    pub_exports: &[BTreeMap<&'a str, ExportSlot<'a>>],
    edge_visits: &mut usize,
) -> std::result::Result<Option<ExportSlot<'a>>, String> {
    let m = mod_apis[mod_idx];
    if m.private_names.contains(name) {
        return Ok(Some(ExportSlot::ShadowedByPrivate));
    }
    let mut acc: Option<ExportSlot<'a>> = None;
    for (g_edge_i, g_edge) in m.pub_uses.iter().enumerate() {
        let g_edge_u16 = u16::try_from(g_edge_i).map_err(|_| {
            format!(
                "canonical '{CANONICAL_KERNEL_PKG}' public use edge index exceeds u16 cap ({MAX_KERNEL_USE_EDGES})"
            )
        })?;
        if !matches!(g_edge.target, KernelUseTarget::Glob) {
            continue;
        }
        let Some(g_target_idx) = pub_use_targets[mod_idx][g_edge_i] else {
            continue;
        };
        *edge_visits += 1;
        if *edge_visits > MAX_RESOLUTION_EDGE_VISITS {
            return Err(format!(
                "canonical '{CANONICAL_KERNEL_PKG}' public glob resolution exceeded work cap ({MAX_RESOLUTION_EDGE_VISITS} evaluations)"
            ));
        }
        let Some(&slot) = pub_exports[g_target_idx].get(name) else {
            continue;
        };
        let incoming = match slot {
            ExportSlot::Ambiguous => ExportSlot::Ambiguous,
            ExportSlot::AmbiguousGlob => ExportSlot::AmbiguousGlob,
            ExportSlot::ExternalOpaque { .. } | ExportSlot::GlobOpaque { .. } => {
                ExportSlot::GlobOpaque {
                    source_edge: g_edge_u16,
                }
            }
            ExportSlot::ShadowedByPrivate => ExportSlot::ShadowedByPrivate,
            other => match other.resolved_def() {
                Some(def_id) => ExportSlot::Glob {
                    def: def_id,
                    source_edge: g_edge_u16,
                },
                None => continue,
            },
        };
        if let Some(next_slot) = merge_export_slot(acc, incoming) {
            acc = Some(next_slot);
        }
    }
    Ok(acc)
}

struct LexGlobRecomputeCtx<'r, 'a> {
    mod_paths: &'r [&'a [String]],
    mod_apis: &'r [&'a KernelModuleApi],
    local_use_targets: &'r [Vec<Option<usize>>],
    pub_exports: &'r [BTreeMap<&'a str, ExportSlot<'a>>],
    lexical_scope: &'r [BTreeMap<&'a str, LexSlot<'a>>],
}

fn recompute_lex_glob_slot<'a>(
    ctx: &LexGlobRecomputeCtx<'_, 'a>,
    mod_idx: usize,
    name: &'a str,
    edge_visits: &mut usize,
) -> std::result::Result<Option<LexSlot<'a>>, String> {
    let mut acc: Option<LexSlot<'a>> =
        ctx.pub_exports[mod_idx]
            .get(name)
            .copied()
            .and_then(|slot| match slot {
                ExportSlot::Glob { def, .. } => Some(LexSlot::Glob {
                    def,
                    source_edge: None,
                }),
                ExportSlot::GlobOpaque { .. } => Some(LexSlot::GlobOpaque { source_edge: None }),
                ExportSlot::AmbiguousGlob => Some(LexSlot::AmbiguousGlob),
                _ => None,
            });
    let m = ctx.mod_apis[mod_idx];
    for (g_edge_i, g_edge) in m.local_uses.iter().enumerate() {
        let g_edge_u16 = u16::try_from(g_edge_i).map_err(|_| {
            format!(
                "canonical '{CANONICAL_KERNEL_PKG}' local use edge index exceeds u16 cap ({MAX_KERNEL_USE_EDGES})"
            )
        })?;
        if !matches!(g_edge.target, KernelUseTarget::Glob) {
            continue;
        }
        let Some(g_target_idx) = ctx.local_use_targets[mod_idx][g_edge_i] else {
            continue;
        };
        *edge_visits += 1;
        if *edge_visits > MAX_RESOLUTION_EDGE_VISITS {
            return Err(format!(
                "canonical '{CANONICAL_KERNEL_PKG}' local glob resolution exceeded work cap ({MAX_RESOLUTION_EDGE_VISITS} evaluations)"
            ));
        }
        let incoming = if is_same_or_ancestor(ctx.mod_paths[g_target_idx], ctx.mod_paths[mod_idx]) {
            let Some(&slot) = ctx.lexical_scope[g_target_idx].get(name) else {
                continue;
            };
            match slot {
                LexSlot::Direct(d)
                | LexSlot::ExplicitUse { def: d, .. }
                | LexSlot::Glob { def: d, .. } => LexSlot::Glob {
                    def: d,
                    source_edge: Some(g_edge_u16),
                },
                LexSlot::ExternalOpaque { .. } | LexSlot::GlobOpaque { .. } => {
                    LexSlot::GlobOpaque {
                        source_edge: Some(g_edge_u16),
                    }
                }
                LexSlot::Ambiguous => LexSlot::Ambiguous,
                LexSlot::AmbiguousGlob => LexSlot::AmbiguousGlob,
            }
        } else {
            let Some(&slot) = ctx.pub_exports[g_target_idx].get(name) else {
                continue;
            };
            match slot {
                ExportSlot::Ambiguous => LexSlot::Ambiguous,
                ExportSlot::AmbiguousGlob => LexSlot::AmbiguousGlob,
                ExportSlot::ExternalOpaque { .. } | ExportSlot::GlobOpaque { .. } => {
                    LexSlot::GlobOpaque {
                        source_edge: Some(g_edge_u16),
                    }
                }
                ExportSlot::ShadowedByPrivate => continue,
                other => match other.resolved_def() {
                    Some(def_id) => LexSlot::Glob {
                        def: def_id,
                        source_edge: Some(g_edge_u16),
                    },
                    None => continue,
                },
            }
        };
        if let Some(next_slot) = merge_lex_slot(acc, incoming) {
            acc = Some(next_slot);
        }
    }
    Ok(acc)
}

fn resolve_crate_symbols<'a>(
    api: &'a KernelCrateApi,
) -> std::result::Result<ResolvedCrate<'a>, String> {
    if api.modules.len() > MAX_RESOLVED_MODULES {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' contains {} modules exceeding resolver cap ({MAX_RESOLVED_MODULES})",
            api.modules.len()
        ));
    }

    let total_use_edges: usize = api
        .modules
        .values()
        .map(|m| m.pub_uses.len().saturating_add(m.local_uses.len()))
        .fold(0usize, usize::saturating_add);
    if total_use_edges > MAX_KERNEL_USE_EDGES {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' contains {total_use_edges} use edges exceeding resolver cap ({MAX_KERNEL_USE_EDGES})"
        ));
    }

    let n = api.modules.len();
    let mut mod_paths: Vec<&'a [String]> = Vec::with_capacity(n);
    let mut mod_apis: Vec<&'a KernelModuleApi> = Vec::with_capacity(n);
    let mut path_to_idx: BTreeMap<&'a [String], usize> = BTreeMap::new();
    for (path, m) in &api.modules {
        let idx = mod_paths.len();
        mod_paths.push(path.as_slice());
        mod_apis.push(m);
        path_to_idx.insert(path.as_slice(), idx);
    }

    let mut pub_exports: Vec<BTreeMap<&'a str, ExportSlot<'a>>> =
        (0..n).map(|_| BTreeMap::new()).collect();
    let mut direct_private_items: Vec<BTreeMap<&'a str, DefId<'a>>> =
        (0..n).map(|_| BTreeMap::new()).collect();
    let mut total_pub_slots = 0usize;
    let mut total_direct_private_slots = 0usize;

    for mod_idx in 0..n {
        let m = mod_apis[mod_idx];
        for (name, tr) in &m.traits {
            let id = DefId {
                mod_idx,
                name: name.as_str(),
                kind: DefKind::Trait,
            };
            if tr.public {
                insert_bounded_slot(
                    &mut pub_exports[mod_idx],
                    name.as_str(),
                    ExportSlot::Direct(id),
                    &mut total_pub_slots,
                    "public slot",
                )?;
            } else {
                insert_bounded_slot(
                    &mut direct_private_items[mod_idx],
                    name.as_str(),
                    id,
                    &mut total_direct_private_slots,
                    "private slot",
                )?;
            }
        }
        for (name, st) in &m.structs {
            let id = DefId {
                mod_idx,
                name: name.as_str(),
                kind: DefKind::Struct,
            };
            if st.public {
                insert_bounded_slot(
                    &mut pub_exports[mod_idx],
                    name.as_str(),
                    ExportSlot::Direct(id),
                    &mut total_pub_slots,
                    "public slot",
                )?;
            } else {
                insert_bounded_slot(
                    &mut direct_private_items[mod_idx],
                    name.as_str(),
                    id,
                    &mut total_direct_private_slots,
                    "private slot",
                )?;
            }
        }
        for name in m.other_items.keys() {
            let id = DefId {
                mod_idx,
                name: name.as_str(),
                kind: DefKind::Other,
            };
            insert_bounded_slot(
                &mut pub_exports[mod_idx],
                name.as_str(),
                ExportSlot::Direct(id),
                &mut total_pub_slots,
                "public slot",
            )?;
        }
        for (sub_name, &is_pub) in &m.submodules {
            let mut sub_path = mod_paths[mod_idx].to_vec();
            sub_path.push(sub_name.clone());
            let sub_id = match path_to_idx.get(sub_path.as_slice()) {
                Some(&sub_idx) => DefId {
                    mod_idx: sub_idx,
                    name: sub_name.as_str(),
                    kind: DefKind::Module,
                },
                None => DefId {
                    mod_idx,
                    name: sub_name.as_str(),
                    kind: DefKind::Other,
                },
            };
            if is_pub {
                insert_bounded_slot(
                    &mut pub_exports[mod_idx],
                    sub_name.as_str(),
                    ExportSlot::Direct(sub_id),
                    &mut total_pub_slots,
                    "public slot",
                )?;
            } else {
                insert_bounded_slot(
                    &mut direct_private_items[mod_idx],
                    sub_name.as_str(),
                    sub_id,
                    &mut total_direct_private_slots,
                    "private slot",
                )?;
            }
        }
    }

    let mut modules_with_external_glob = vec![false; n];
    let mut modules_with_module_alias = vec![false; n];
    let mut glob_shadowed_reserved: Vec<BTreeSet<&'a str>> =
        (0..n).map(|_| BTreeSet::new()).collect();
    let mut edge_visits = 0usize;

    // Pre-resolve target module indices once for all `pub_uses` and `local_uses`.
    let pub_use_targets: Vec<Vec<Option<usize>>> = (0..n)
        .map(|mod_idx| {
            mod_apis[mod_idx]
                .pub_uses
                .iter()
                .map(|edge| resolve_use_module_idx(&path_to_idx, mod_paths[mod_idx], edge))
                .collect()
        })
        .collect();
    let local_use_targets: Vec<Vec<Option<usize>>> = (0..n)
        .map(|mod_idx| {
            mod_apis[mod_idx]
                .local_uses
                .iter()
                .map(|edge| resolve_use_module_idx(&path_to_idx, mod_paths[mod_idx], edge))
                .collect()
        })
        .collect();

    // Phase A: Coalesced, dirty-tracked fixed-point propagation of `pub use` re-exports.
    // Strictly requires convergence within `MAX_REEXPORT_HOPS`; refuses non-converged graphs.
    let mut dirty_mods = vec![true; n];
    let mut pub_round_deltas: Vec<BTreeMap<&'a str, ExportSlot<'a>>> =
        (0..n).map(|_| BTreeMap::new()).collect();
    let mut pub_converged = false;

    for round in 0..=MAX_REEXPORT_HOPS {
        for delta in &mut pub_round_deltas {
            delta.clear();
        }
        let mut round_new_pub_slots = 0usize;

        for mod_idx in 0..n {
            let m = mod_apis[mod_idx];
            let mut recomputed_pub_ambig: BTreeSet<&'a str> = BTreeSet::new();
            for (edge_i, edge) in m.pub_uses.iter().enumerate() {
                let edge_u16 = u16::try_from(edge_i).map_err(|_| {
                    format!(
                        "canonical '{CANONICAL_KERNEL_PKG}' public use edge index exceeds u16 cap ({MAX_KERNEL_USE_EDGES})"
                    )
                })?;
                let Some(target_mod_idx) = pub_use_targets[mod_idx][edge_i] else {
                    match &edge.target {
                        KernelUseTarget::Glob => {
                            modules_with_external_glob[mod_idx] = true;
                        }
                        KernelUseTarget::Named { exported_as, .. } if round == 0 => {
                            let name = exported_as.as_str();
                            let current = pub_round_deltas[mod_idx]
                                .get(name)
                                .copied()
                                .or_else(|| pub_exports[mod_idx].get(name).copied());
                            if let Some(next_slot) = merge_export_slot(
                                current,
                                ExportSlot::ExternalOpaque {
                                    source_edge: Some(edge_u16),
                                },
                            ) {
                                insert_bounded_round_delta(
                                    &pub_exports[mod_idx],
                                    &mut pub_round_deltas[mod_idx],
                                    name,
                                    next_slot,
                                    total_pub_slots,
                                    &mut round_new_pub_slots,
                                    "public slot",
                                )?;
                            }
                        }
                        KernelUseTarget::Named { .. } => {}
                    }
                    continue;
                };
                if round > 0 && !dirty_mods[target_mod_idx] {
                    continue;
                }
                match &edge.target {
                    KernelUseTarget::Named { orig, exported_as } => {
                        edge_visits += 1;
                        if edge_visits > MAX_RESOLUTION_EDGE_VISITS {
                            return Err(format!(
                                "canonical '{CANONICAL_KERNEL_PKG}' public re-export resolution exceeded work cap ({MAX_RESOLUTION_EDGE_VISITS} evaluations)"
                            ));
                        }
                        let incoming = if m.private_names.contains(exported_as.as_str()) {
                            ExportSlot::ShadowedByPrivate
                        } else if let Some(&slot) = pub_exports[target_mod_idx].get(orig.as_str()) {
                            if slot
                                .resolved_def()
                                .is_some_and(|d| d.kind == DefKind::Module)
                            {
                                modules_with_module_alias[mod_idx] = true;
                            }
                            match slot {
                                ExportSlot::Ambiguous => ExportSlot::Ambiguous,
                                ExportSlot::AmbiguousGlob
                                | ExportSlot::ExternalOpaque { .. }
                                | ExportSlot::GlobOpaque { .. } => ExportSlot::ExternalOpaque {
                                    source_edge: Some(edge_u16),
                                },
                                ExportSlot::ShadowedByPrivate => ExportSlot::ShadowedByPrivate,
                                other => match other.resolved_def() {
                                    Some(def_id) => ExportSlot::ExplicitUse {
                                        def: def_id,
                                        source_edge: edge_u16,
                                    },
                                    None => continue,
                                },
                            }
                        } else {
                            // Reserve unresolved explicit `pub use` as opaque immediately so it
                            // cannot leave a stale glob behind; if `target_mod_idx` resolves on a
                            // later round, the matching `source_edge` upgrades cleanly.
                            ExportSlot::ExternalOpaque {
                                source_edge: Some(edge_u16),
                            }
                        };
                        let name = exported_as.as_str();
                        let current = pub_round_deltas[mod_idx]
                            .get(name)
                            .copied()
                            .or_else(|| pub_exports[mod_idx].get(name).copied());
                        if let Some(next_slot) = merge_export_slot(current, incoming) {
                            insert_bounded_round_delta(
                                &pub_exports[mod_idx],
                                &mut pub_round_deltas[mod_idx],
                                name,
                                next_slot,
                                total_pub_slots,
                                &mut round_new_pub_slots,
                                "public slot",
                            )?;
                        }
                    }
                    KernelUseTarget::Glob => {
                        for (&name, &slot) in &pub_exports[target_mod_idx] {
                            edge_visits += 1;
                            if edge_visits > MAX_RESOLUTION_EDGE_VISITS {
                                return Err(format!(
                                    "canonical '{CANONICAL_KERNEL_PKG}' public glob resolution exceeded work cap ({MAX_RESOLUTION_EDGE_VISITS} evaluations)"
                                ));
                            }
                            if is_reserved_contract_name(name) {
                                glob_shadowed_reserved[mod_idx].insert(name);
                            }
                            if pub_exports[mod_idx].get(name) == Some(&ExportSlot::AmbiguousGlob)
                                && !pub_round_deltas[mod_idx].contains_key(name)
                                && recomputed_pub_ambig.insert(name)
                            {
                                if let Some(recomputed) = recompute_pub_glob_slot(
                                    mod_idx,
                                    name,
                                    &mod_apis,
                                    &pub_use_targets,
                                    &pub_exports,
                                    &mut edge_visits,
                                )? && recomputed != ExportSlot::AmbiguousGlob
                                {
                                    insert_bounded_round_delta(
                                        &pub_exports[mod_idx],
                                        &mut pub_round_deltas[mod_idx],
                                        name,
                                        recomputed,
                                        total_pub_slots,
                                        &mut round_new_pub_slots,
                                        "public slot",
                                    )?;
                                }
                                continue;
                            }
                            let incoming = if m.private_names.contains(name) {
                                ExportSlot::ShadowedByPrivate
                            } else {
                                match slot {
                                    ExportSlot::Ambiguous => ExportSlot::Ambiguous,
                                    ExportSlot::AmbiguousGlob => ExportSlot::AmbiguousGlob,
                                    ExportSlot::ExternalOpaque { .. }
                                    | ExportSlot::GlobOpaque { .. } => ExportSlot::GlobOpaque {
                                        source_edge: edge_u16,
                                    },
                                    ExportSlot::ShadowedByPrivate => ExportSlot::ShadowedByPrivate,
                                    other => match other.resolved_def() {
                                        Some(def_id) => ExportSlot::Glob {
                                            def: def_id,
                                            source_edge: edge_u16,
                                        },
                                        None => continue,
                                    },
                                }
                            };
                            let current = pub_round_deltas[mod_idx]
                                .get(name)
                                .copied()
                                .or_else(|| pub_exports[mod_idx].get(name).copied());
                            if let Some(next_slot) = merge_export_slot(current, incoming) {
                                insert_bounded_round_delta(
                                    &pub_exports[mod_idx],
                                    &mut pub_round_deltas[mod_idx],
                                    name,
                                    next_slot,
                                    total_pub_slots,
                                    &mut round_new_pub_slots,
                                    "public slot",
                                )?;
                            }
                        }
                    }
                }
            }
        }

        let mut next_dirty = vec![false; n];
        let mut any_changed = false;
        for mod_idx in 0..n {
            for (name, next_slot) in std::mem::take(&mut pub_round_deltas[mod_idx]) {
                let prev = pub_exports[mod_idx].get(name).copied();
                if prev != Some(next_slot) {
                    insert_bounded_slot(
                        &mut pub_exports[mod_idx],
                        name,
                        next_slot,
                        &mut total_pub_slots,
                        "public slot",
                    )?;
                    next_dirty[mod_idx] = true;
                    any_changed = true;
                }
            }
        }
        if !any_changed {
            pub_converged = true;
            break;
        }
        dirty_mods = next_dirty;
    }

    if !pub_converged {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' public re-export graph did not converge within {MAX_REEXPORT_HOPS} hops (outside the supported verification subset)"
        ));
    }

    // Phase B: Rebuild `lexical_scope` cleanly from scratch AFTER `pub_exports` has converged,
    // charging every direct/public/local slot BEFORE inserting, then run a bounded, coalesced,
    // strict-convergence fixed-point loop for `local_uses` (including ancestor `use super::*`).
    let mut lexical_scope: Vec<BTreeMap<&'a str, LexSlot<'a>>> =
        (0..n).map(|_| BTreeMap::new()).collect();
    let mut total_lex_slots = 0usize;

    for mod_idx in 0..n {
        for (&name, &def_id) in &direct_private_items[mod_idx] {
            insert_bounded_slot(
                &mut lexical_scope[mod_idx],
                name,
                LexSlot::Direct(def_id),
                &mut total_lex_slots,
                "lexical slot",
            )?;
        }
        for (&name, &slot) in &pub_exports[mod_idx] {
            let incoming = match slot {
                ExportSlot::Direct(d) => LexSlot::Direct(d),
                ExportSlot::ExplicitUse { def, .. } => LexSlot::ExplicitUse {
                    def,
                    source_edge: None,
                },
                ExportSlot::ExternalOpaque { .. } => LexSlot::ExternalOpaque { source_edge: None },
                ExportSlot::Glob { def, .. } => LexSlot::Glob {
                    def,
                    source_edge: None,
                },
                ExportSlot::GlobOpaque { .. } => LexSlot::GlobOpaque { source_edge: None },
                ExportSlot::AmbiguousGlob => LexSlot::AmbiguousGlob,
                ExportSlot::Ambiguous => LexSlot::Ambiguous,
                ExportSlot::ShadowedByPrivate => {
                    // Private item/use shadows the public glob; local_uses or direct_private_items
                    // supplies the true lexical binding in this module.
                    continue;
                }
            };
            let current = lexical_scope[mod_idx].get(name).copied();
            if let Some(next_slot) = merge_lex_slot(current, incoming) {
                insert_bounded_slot(
                    &mut lexical_scope[mod_idx],
                    name,
                    next_slot,
                    &mut total_lex_slots,
                    "lexical slot",
                )?;
            }
        }
    }

    let mut lex_dirty = vec![true; n];
    let mut lex_round_deltas: Vec<BTreeMap<&'a str, LexSlot<'a>>> =
        (0..n).map(|_| BTreeMap::new()).collect();
    let mut lex_converged = false;

    for round in 0..=MAX_REEXPORT_HOPS {
        for delta in &mut lex_round_deltas {
            delta.clear();
        }
        let mut round_new_lex_slots = 0usize;
        let mut shadow_propagated = vec![false; n];

        for mod_idx in 0..n {
            let m = mod_apis[mod_idx];
            let mut recomputed_lex_ambig: BTreeSet<&'a str> = BTreeSet::new();
            for (edge_i, edge) in m.local_uses.iter().enumerate() {
                let edge_u16 = u16::try_from(edge_i).map_err(|_| {
                    format!(
                        "canonical '{CANONICAL_KERNEL_PKG}' local use edge index exceeds u16 cap ({MAX_KERNEL_USE_EDGES})"
                    )
                })?;
                let Some(target_mod_idx) = local_use_targets[mod_idx][edge_i] else {
                    match &edge.target {
                        KernelUseTarget::Glob => {
                            modules_with_external_glob[mod_idx] = true;
                        }
                        KernelUseTarget::Named { exported_as, .. } if round == 0 => {
                            let name = exported_as.as_str();
                            let current = lex_round_deltas[mod_idx]
                                .get(name)
                                .copied()
                                .or_else(|| lexical_scope[mod_idx].get(name).copied());
                            if let Some(next_slot) = merge_lex_slot(
                                current,
                                LexSlot::ExternalOpaque {
                                    source_edge: Some(edge_u16),
                                },
                            ) {
                                insert_bounded_round_delta(
                                    &lexical_scope[mod_idx],
                                    &mut lex_round_deltas[mod_idx],
                                    name,
                                    next_slot,
                                    total_lex_slots,
                                    &mut round_new_lex_slots,
                                    "lexical slot",
                                )?;
                            }
                        }
                        KernelUseTarget::Named { .. } => {}
                    }
                    continue;
                };
                if round > 0 && !lex_dirty[target_mod_idx] {
                    continue;
                }
                let is_ancestor =
                    is_same_or_ancestor(mod_paths[target_mod_idx], mod_paths[mod_idx]);
                match &edge.target {
                    KernelUseTarget::Named { orig, exported_as } => {
                        edge_visits += 1;
                        if edge_visits > MAX_RESOLUTION_EDGE_VISITS {
                            return Err(format!(
                                "canonical '{CANONICAL_KERNEL_PKG}' local import resolution exceeded work cap ({MAX_RESOLUTION_EDGE_VISITS} evaluations)"
                            ));
                        }
                        let incoming = if let Some(&pub_slot) =
                            pub_exports[target_mod_idx].get(orig.as_str())
                        {
                            match pub_slot {
                                ExportSlot::Direct(d)
                                | ExportSlot::ExplicitUse { def: d, .. }
                                | ExportSlot::Glob { def: d, .. } => {
                                    if d.kind == DefKind::Module {
                                        modules_with_module_alias[mod_idx] = true;
                                    }
                                    LexSlot::ExplicitUse {
                                        def: d,
                                        source_edge: Some(edge_u16),
                                    }
                                }
                                ExportSlot::ExternalOpaque { .. }
                                | ExportSlot::GlobOpaque { .. } => LexSlot::ExternalOpaque {
                                    source_edge: Some(edge_u16),
                                },
                                ExportSlot::Ambiguous | ExportSlot::AmbiguousGlob => {
                                    LexSlot::Ambiguous
                                }
                                ExportSlot::ShadowedByPrivate => LexSlot::ExternalOpaque {
                                    source_edge: Some(edge_u16),
                                },
                            }
                        } else if is_ancestor
                            && let Some(&lex_slot) =
                                lexical_scope[target_mod_idx].get(orig.as_str())
                        {
                            match lex_slot {
                                LexSlot::Direct(d)
                                | LexSlot::ExplicitUse { def: d, .. }
                                | LexSlot::Glob { def: d, .. } => {
                                    if d.kind == DefKind::Module {
                                        modules_with_module_alias[mod_idx] = true;
                                    }
                                    LexSlot::ExplicitUse {
                                        def: d,
                                        source_edge: Some(edge_u16),
                                    }
                                }
                                LexSlot::ExternalOpaque { .. }
                                | LexSlot::GlobOpaque { .. }
                                | LexSlot::AmbiguousGlob => LexSlot::ExternalOpaque {
                                    source_edge: Some(edge_u16),
                                },
                                LexSlot::Ambiguous => LexSlot::Ambiguous,
                            }
                        } else {
                            if direct_private_items[target_mod_idx]
                                .get(orig.as_str())
                                .is_some_and(|d| d.kind == DefKind::Module)
                            {
                                modules_with_module_alias[mod_idx] = true;
                            }
                            // Reserve unresolved/private explicit local import as opaque
                            // immediately so it overrides any earlier wildcard glob cleanly!
                            LexSlot::ExternalOpaque {
                                source_edge: Some(edge_u16),
                            }
                        };
                        let name = exported_as.as_str();
                        let current = lex_round_deltas[mod_idx]
                            .get(name)
                            .copied()
                            .or_else(|| lexical_scope[mod_idx].get(name).copied());
                        if let Some(next_slot) = merge_lex_slot(current, incoming) {
                            insert_bounded_round_delta(
                                &lexical_scope[mod_idx],
                                &mut lex_round_deltas[mod_idx],
                                name,
                                next_slot,
                                total_lex_slots,
                                &mut round_new_lex_slots,
                                "lexical slot",
                            )?;
                        }
                    }
                    KernelUseTarget::Glob => {
                        if is_ancestor {
                            // Child modules using `use super::*` / `use crate::*` see BOTH public
                            // exports AND private items/imports from the ancestor module!
                            let target_shadows: Vec<&'a str> = mod_apis[target_mod_idx]
                                .shadowed_reserved_names
                                .iter()
                                .map(String::as_str)
                                .chain(glob_shadowed_reserved[target_mod_idx].iter().copied())
                                .collect();
                            for reserved in target_shadows {
                                if glob_shadowed_reserved[mod_idx].insert(reserved) {
                                    shadow_propagated[mod_idx] = true;
                                }
                            }
                            if modules_with_external_glob[target_mod_idx]
                                && !modules_with_external_glob[mod_idx]
                            {
                                modules_with_external_glob[mod_idx] = true;
                                shadow_propagated[mod_idx] = true;
                            }
                            for (&name, &slot) in &lexical_scope[target_mod_idx] {
                                edge_visits += 1;
                                if edge_visits > MAX_RESOLUTION_EDGE_VISITS {
                                    return Err(format!(
                                        "canonical '{CANONICAL_KERNEL_PKG}' ancestor glob resolution exceeded work cap ({MAX_RESOLUTION_EDGE_VISITS} evaluations)"
                                    ));
                                }
                                if is_reserved_contract_name(name)
                                    && glob_shadowed_reserved[mod_idx].insert(name)
                                {
                                    shadow_propagated[mod_idx] = true;
                                }
                                if lexical_scope[mod_idx].get(name) == Some(&LexSlot::AmbiguousGlob)
                                    && !lex_round_deltas[mod_idx].contains_key(name)
                                    && recomputed_lex_ambig.insert(name)
                                {
                                    let ctx = LexGlobRecomputeCtx {
                                        mod_paths: &mod_paths,
                                        mod_apis: &mod_apis,
                                        local_use_targets: &local_use_targets,
                                        pub_exports: &pub_exports,
                                        lexical_scope: &lexical_scope,
                                    };
                                    if let Some(recomputed) = recompute_lex_glob_slot(
                                        &ctx,
                                        mod_idx,
                                        name,
                                        &mut edge_visits,
                                    )? && recomputed != LexSlot::AmbiguousGlob
                                    {
                                        insert_bounded_round_delta(
                                            &lexical_scope[mod_idx],
                                            &mut lex_round_deltas[mod_idx],
                                            name,
                                            recomputed,
                                            total_lex_slots,
                                            &mut round_new_lex_slots,
                                            "lexical slot",
                                        )?;
                                    }
                                    continue;
                                }
                                let incoming = match slot {
                                    LexSlot::Direct(d)
                                    | LexSlot::ExplicitUse { def: d, .. }
                                    | LexSlot::Glob { def: d, .. } => LexSlot::Glob {
                                        def: d,
                                        source_edge: Some(edge_u16),
                                    },
                                    LexSlot::ExternalOpaque { .. } | LexSlot::GlobOpaque { .. } => {
                                        LexSlot::GlobOpaque {
                                            source_edge: Some(edge_u16),
                                        }
                                    }
                                    LexSlot::Ambiguous => LexSlot::Ambiguous,
                                    LexSlot::AmbiguousGlob => LexSlot::AmbiguousGlob,
                                };
                                let current = lex_round_deltas[mod_idx]
                                    .get(name)
                                    .copied()
                                    .or_else(|| lexical_scope[mod_idx].get(name).copied());
                                if let Some(next_slot) = merge_lex_slot(current, incoming) {
                                    insert_bounded_round_delta(
                                        &lexical_scope[mod_idx],
                                        &mut lex_round_deltas[mod_idx],
                                        name,
                                        next_slot,
                                        total_lex_slots,
                                        &mut round_new_lex_slots,
                                        "lexical slot",
                                    )?;
                                }
                            }
                        } else {
                            if round > 0 {
                                continue;
                            }
                            for (&name, &slot) in &pub_exports[target_mod_idx] {
                                edge_visits += 1;
                                if edge_visits > MAX_RESOLUTION_EDGE_VISITS {
                                    return Err(format!(
                                        "canonical '{CANONICAL_KERNEL_PKG}' local glob resolution exceeded work cap ({MAX_RESOLUTION_EDGE_VISITS} evaluations)"
                                    ));
                                }
                                if is_reserved_contract_name(name)
                                    && glob_shadowed_reserved[mod_idx].insert(name)
                                {
                                    shadow_propagated[mod_idx] = true;
                                }
                                if lexical_scope[mod_idx].get(name) == Some(&LexSlot::AmbiguousGlob)
                                    && !lex_round_deltas[mod_idx].contains_key(name)
                                    && recomputed_lex_ambig.insert(name)
                                {
                                    let ctx = LexGlobRecomputeCtx {
                                        mod_paths: &mod_paths,
                                        mod_apis: &mod_apis,
                                        local_use_targets: &local_use_targets,
                                        pub_exports: &pub_exports,
                                        lexical_scope: &lexical_scope,
                                    };
                                    if let Some(recomputed) = recompute_lex_glob_slot(
                                        &ctx,
                                        mod_idx,
                                        name,
                                        &mut edge_visits,
                                    )? && recomputed != LexSlot::AmbiguousGlob
                                    {
                                        insert_bounded_round_delta(
                                            &lexical_scope[mod_idx],
                                            &mut lex_round_deltas[mod_idx],
                                            name,
                                            recomputed,
                                            total_lex_slots,
                                            &mut round_new_lex_slots,
                                            "lexical slot",
                                        )?;
                                    }
                                    continue;
                                }
                                let incoming = match slot {
                                    ExportSlot::Ambiguous => LexSlot::Ambiguous,
                                    ExportSlot::AmbiguousGlob => LexSlot::AmbiguousGlob,
                                    ExportSlot::ExternalOpaque { .. }
                                    | ExportSlot::GlobOpaque { .. } => LexSlot::GlobOpaque {
                                        source_edge: Some(edge_u16),
                                    },
                                    ExportSlot::ShadowedByPrivate => continue,
                                    other => match other.resolved_def() {
                                        Some(def_id) => LexSlot::Glob {
                                            def: def_id,
                                            source_edge: Some(edge_u16),
                                        },
                                        None => continue,
                                    },
                                };
                                let current = lex_round_deltas[mod_idx]
                                    .get(name)
                                    .copied()
                                    .or_else(|| lexical_scope[mod_idx].get(name).copied());
                                if let Some(next_slot) = merge_lex_slot(current, incoming) {
                                    insert_bounded_round_delta(
                                        &lexical_scope[mod_idx],
                                        &mut lex_round_deltas[mod_idx],
                                        name,
                                        next_slot,
                                        total_lex_slots,
                                        &mut round_new_lex_slots,
                                        "lexical slot",
                                    )?;
                                }
                            }
                        }
                    }
                }
            }
        }

        let mut next_dirty = shadow_propagated;
        let mut any_changed = next_dirty.iter().any(|&d| d);
        for mod_idx in 0..n {
            for (name, next_slot) in std::mem::take(&mut lex_round_deltas[mod_idx]) {
                let prev = lexical_scope[mod_idx].get(name).copied();
                if prev != Some(next_slot) {
                    insert_bounded_slot(
                        &mut lexical_scope[mod_idx],
                        name,
                        next_slot,
                        &mut total_lex_slots,
                        "lexical slot",
                    )?;
                    next_dirty[mod_idx] = true;
                    any_changed = true;
                }
            }
        }
        if !any_changed {
            lex_converged = true;
            break;
        }
        lex_dirty = next_dirty;
    }

    if !lex_converged {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' local import graph did not converge within {MAX_REEXPORT_HOPS} hops (outside the supported verification subset)"
        ));
    }

    // Conservatively refuse crates using local module imports or aliases (e.g. `use crate::m as a;`)
    // anywhere in the crate, as module-alias re-exports fall outside the supported subset.
    if let Some(alias_idx) = modules_with_module_alias
        .iter()
        .position(|&has_alias| has_alias)
    {
        let label = if mod_paths[alias_idx].is_empty() {
            "crate root".to_string()
        } else {
            mod_paths[alias_idx].join("::")
        };
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' module '{label}' imports or aliases a local module, outside the supported verification subset"
        ));
    }

    // Phase C: Attach inherent `impl Target { ... }` methods STRICTLY to their exact resolved `DefId`.
    let mut inherent_methods: BTreeMap<DefId<'a>, Vec<(usize, &'a KernelFnSig)>> = BTreeMap::new();
    for (mod_idx, m) in mod_apis.iter().enumerate() {
        for imp in &m.inherent_impls {
            if imp.is_unsafe || imp.has_generics || imp.unsupported_attr.is_some() {
                continue;
            }
            if let Some(target_def) = resolve_type_path_indexed(
                &mod_paths,
                &path_to_idx,
                &pub_exports,
                &lexical_scope,
                mod_idx,
                &imp.target_path,
            ) {
                let entry = inherent_methods.entry(target_def).or_default();
                for method in &imp.methods {
                    entry.push((mod_idx, method));
                }
            }
        }
    }

    Ok(ResolvedCrate {
        mod_paths,
        mod_apis,
        path_to_idx,
        pub_exports,
        lexical_scope,
        modules_with_external_glob,
        modules_with_module_alias,
        glob_shadowed_reserved,
        inherent_methods,
    })
}

fn resolve_use_module_idx(
    path_to_idx: &BTreeMap<&[String], usize>,
    current_mod: &[String],
    edge: &KernelUseEdge,
) -> Option<usize> {
    if edge.leading_colon || edge.leading_crate {
        return path_to_idx.get(edge.path_segments.as_slice()).copied();
    }
    if edge.super_count > 0 {
        if edge.super_count > current_mod.len() {
            return None;
        }
        let mut candidate = current_mod[..current_mod.len() - edge.super_count].to_vec();
        candidate.extend(edge.path_segments.iter().cloned());
        return path_to_idx.get(candidate.as_slice()).copied();
    }
    if edge.leading_self {
        let mut candidate = current_mod.to_vec();
        candidate.extend(edge.path_segments.iter().cloned());
        return path_to_idx.get(candidate.as_slice()).copied();
    }
    let mut rel = current_mod.to_vec();
    rel.extend(edge.path_segments.iter().cloned());
    if let Some(&idx) = path_to_idx.get(rel.as_slice()) {
        return Some(idx);
    }
    path_to_idx.get(edge.path_segments.as_slice()).copied()
}

fn is_same_or_ancestor(ancestor: &[String], descendant: &[String]) -> bool {
    ancestor.len() <= descendant.len() && descendant[..ancestor.len()] == *ancestor
}

fn resolve_type_path_indexed<'a>(
    mod_paths: &[&'a [String]],
    path_to_idx: &BTreeMap<&'a [String], usize>,
    pub_exports: &[BTreeMap<&'a str, ExportSlot<'a>>],
    lexical_scope: &[BTreeMap<&'a str, LexSlot<'a>>],
    current_mod_idx: usize,
    path: &KernelPath,
) -> Option<DefId<'a>> {
    if path.segments.is_empty() {
        return None;
    }
    if !path.leading_colon && path.segments.len() == 1 {
        let ident = path.segments[0].as_str();
        return lexical_scope[current_mod_idx]
            .get(ident)
            .copied()
            .and_then(LexSlot::resolved_def);
    }
    let current_mod = mod_paths[current_mod_idx];
    let (item_name, mod_segs) = path.segments.split_last()?;
    let target_mod_idx = if path.leading_colon {
        *path_to_idx.get(mod_segs)?
    } else if mod_segs.first().map(String::as_str) == Some("crate") {
        *path_to_idx.get(&mod_segs[1..])?
    } else if mod_segs.first().map(String::as_str) == Some("self") {
        let mut candidate = current_mod.to_vec();
        candidate.extend(mod_segs[1..].iter().cloned());
        *path_to_idx.get(candidate.as_slice())?
    } else if mod_segs.first().map(String::as_str) == Some("super") {
        let mut supers = 0usize;
        while mod_segs.get(supers).map(String::as_str) == Some("super") {
            supers += 1;
        }
        if supers > current_mod.len() {
            return None;
        }
        let mut candidate = current_mod[..current_mod.len() - supers].to_vec();
        candidate.extend(mod_segs[supers..].iter().cloned());
        *path_to_idx.get(candidate.as_slice())?
    } else {
        let mut rel = current_mod.to_vec();
        rel.extend(mod_segs.iter().cloned());
        if let Some(&idx) = path_to_idx.get(rel.as_slice()) {
            idx
        } else {
            *path_to_idx.get(mod_segs)?
        }
    };

    if let Some(slot) = pub_exports[target_mod_idx].get(item_name.as_str()).copied() {
        return slot.resolved_def();
    }
    if is_same_or_ancestor(mod_paths[target_mod_idx], current_mod) {
        return lexical_scope[target_mod_idx]
            .get(item_name.as_str())
            .copied()
            .and_then(LexSlot::resolved_def);
    }
    None
}

fn check_module_unshadowed(
    resolved: &ResolvedCrate<'_>,
    mod_idx: usize,
    item_label: &str,
    block_id: &str,
) -> std::result::Result<(), String> {
    let m = resolved.mod_apis[mod_idx];
    if !m.shadowed_reserved_names.is_empty() || !resolved.glob_shadowed_reserved[mod_idx].is_empty()
    {
        let mut names: BTreeSet<&str> = m
            .shadowed_reserved_names
            .iter()
            .map(String::as_str)
            .collect();
        names.extend(resolved.glob_shadowed_reserved[mod_idx].iter().copied());
        let names_vec: Vec<&str> = names.into_iter().collect();
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' module defining `{item_label}` shadows reserved primitive/prelude name(s) {names_vec:?}, outside the supported verification subset for '{block_id}'"
        ));
    }
    if resolved.modules_with_external_glob[mod_idx] {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' module defining `{item_label}` contains a non-local wildcard `use ...::*` import that may shadow prelude/primitive types, outside the supported subset for '{block_id}'"
        ));
    }
    if resolved.modules_with_module_alias[mod_idx] {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' module defining `{item_label}` imports or aliases a local module, outside the supported verification subset for '{block_id}'"
        ));
    }
    Ok(())
}

fn check_no_blanket_trait_impl(
    resolved: &ResolvedCrate<'_>,
    trait_def_id: DefId<'_>,
    trait_name: &str,
    block_id: &str,
) -> std::result::Result<(), String> {
    for (mod_idx, m) in resolved.mod_apis.iter().enumerate() {
        for blanket_path in &m.blanket_trait_impls {
            if resolved.modules_with_module_alias[mod_idx] {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' declares a blanket trait impl in a module with local module aliases/imports, outside the supported verification subset for '{block_id}'"
                ));
            }
            let resolved_trait = resolve_type_path_indexed(
                &resolved.mod_paths,
                &resolved.path_to_idx,
                &resolved.pub_exports,
                &resolved.lexical_scope,
                mod_idx,
                blanket_path,
            );
            match resolved_trait {
                Some(def_id) if def_id == trait_def_id => {
                    return Err(format!(
                        "canonical '{CANONICAL_KERNEL_PKG}' declares a blanket `impl<...> {trait_name} for T` which is outside the supported verification subset for '{block_id}' (may conflict with generated adapters)"
                    ));
                }
                Some(_) => {
                    // Unambiguously resolved to a different crate-local trait.
                }
                None => {
                    let display = blanket_path.segments.join("::");
                    return Err(format!(
                        "canonical '{CANONICAL_KERNEL_PKG}' declares a blanket impl for unresolved or ambiguous trait path `{display}` which is outside the supported verification subset for '{block_id}'"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn resolve_root_export<'a>(
    root_exports: &BTreeMap<&'a str, ExportSlot<'a>>,
    name: &str,
    missing_help: &str,
) -> std::result::Result<DefId<'a>, String> {
    let Some(&slot) = root_exports.get(name) else {
        return Err(missing_help.to_string());
    };
    match slot {
        ExportSlot::Direct(d)
        | ExportSlot::ExplicitUse { def: d, .. }
        | ExportSlot::Glob { def: d, .. } => Ok(d),
        ExportSlot::ExternalOpaque { .. } | ExportSlot::GlobOpaque { .. } => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' export `{name}` refers to an external, conditional, or unresolvable item outside the supported verification subset"
        )),
        ExportSlot::AmbiguousGlob => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' export `{name}` is ambiguous or unprovably overlapping across competing `pub use ...::*` glob re-exports"
        )),
        ExportSlot::Ambiguous => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' export `{name}` is ambiguous across duplicate public definitions or re-exports"
        )),
        ExportSlot::ShadowedByPrivate => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' export `{name}` is shadowed by a private item or import in the same module (E0603/E0252)"
        )),
    }
}

fn validate_trait_header(
    trait_name: &str,
    tr: &KernelTraitApi,
    block_id: &str,
) -> std::result::Result<(), String> {
    if !tr.public {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` trait must be unrestricted `pub` for '{block_id}'"
        ));
    }
    if let Some(attr) = &tr.unsupported_attr {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` carries conditional or unsupported attribute '{attr}' incompatible with '{block_id}'"
        ));
    }
    if tr.is_unsafe {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` is an `unsafe trait` incompatible with '{block_id}'"
        ));
    }
    if tr.is_auto {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` is an `auto trait` incompatible with '{block_id}'"
        ));
    }
    if tr.has_generics {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` declares generic parameters or unsupported `where` bounds incompatible with '{block_id}'"
        ));
    }
    if let Some(bad) = &tr.has_unsupported_supertrait {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` has unsupported supertrait bound '{bad}' incompatible with '{block_id}'"
        ));
    }
    Ok(())
}

/// Validates extra items inside `IdFactory` or `Clock`, enforcing dyn-compatibility (`E0038`)
/// while permitting ordinary dyn-safe defaulted methods and explicit `where Self: Sized` helpers.
fn validate_extra_trait_item(
    trait_name: &str,
    item: &KernelTraitItem,
    block_id: &str,
) -> std::result::Result<(), String> {
    match item {
        KernelTraitItem::Fn(f) => {
            if let Some(attr) = &f.unsupported_attr {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{}` carries conditional or unsupported attribute '{attr}' incompatible with '{block_id}'",
                    f.name
                ));
            }
            if !f.has_body {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` declares unsupported required method '{}' without a default body (incompatible with '{block_id}')",
                    f.name
                ));
            }
            if f.has_where_self_sized {
                // Explicit `where Self: Sized` defaulted helper is skipped from the `dyn` vtable.
                return Ok(());
            }
            if matches!(
                f.receiver,
                KernelReceiver::None | KernelReceiver::ValSelf | KernelReceiver::Arbitrary
            ) {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{}` has no dyn-dispatchable reference receiver without `where Self: Sized` (breaks `&dyn {trait_name}`, E0038) for '{block_id}'",
                    f.name
                ));
            }
            if f.has_type_or_const_generics {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{}` declares type/const generic parameters without `where Self: Sized` (breaks `&dyn {trait_name}`, E0038) for '{block_id}'",
                    f.name
                ));
            }
            if f.is_async || f.is_const {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{}` is `async`/`const` without `where Self: Sized` (breaks `&dyn {trait_name}`, E0038) for '{block_id}'",
                    f.name
                ));
            }
            if f.mentions_self_type {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{}` references `Self` or `impl Trait` without `where Self: Sized` (breaks `&dyn {trait_name}`, E0038) for '{block_id}'",
                    f.name
                ));
            }
            Ok(())
        }
        KernelTraitItem::AssocType { name, .. } => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` declares associated type '{name}' incompatible with '{block_id}'"
        )),
        KernelTraitItem::AssocConst { name, .. } => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` declares associated constant '{name}' which breaks `&dyn {trait_name}` dyn-compatibility (E0038) for '{block_id}'"
        )),
        KernelTraitItem::Unsupported(desc) => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` contains {desc} incompatible with '{block_id}'"
        )),
    }
}

fn validate_required_sync_trait_method_base(
    trait_name: &str,
    f: &KernelFnSig,
    expected_sig: &str,
    block_id: &str,
) -> std::result::Result<(), String> {
    if let Some(attr) = &f.unsupported_attr {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{}` carries conditional or unsupported attribute '{attr}' incompatible with '{block_id}'",
            f.name
        ));
    }
    if f.is_async || f.is_unsafe || f.is_const || f.has_abi || f.is_variadic || f.has_generics {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{}` has incompatible qualifier or generic signature for '{block_id}' (expected `{expected_sig}`)",
            f.name
        ));
    }
    if f.receiver != KernelReceiver::RefSelf || !f.param_types.is_empty() {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{}` receiver/parameters are incompatible with '{block_id}' (expected `{expected_sig}`)",
            f.name
        ));
    }
    Ok(())
}

fn verify_id_factory<'a>(
    resolved: &ResolvedCrate<'a>,
    root_exports: &BTreeMap<&'a str, ExportSlot<'a>>,
    block_id: &str,
) -> std::result::Result<(), String> {
    let missing_help = format!(
        "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not unconditionally export `IdFactory` at crate root; add `pub trait IdFactory: Send + Sync {{ fn new_id(&self) -> [u8; 16]; }}` (or `pub use ...::IdFactory;`) before installing '{block_id}'"
    );
    let def_id = resolve_root_export(root_exports, "IdFactory", &missing_help)?;
    if def_id.kind != DefKind::Trait {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `IdFactory` as a non-trait item; '{block_id}' requires `pub trait IdFactory: Send + Sync {{ fn new_id(&self) -> [u8; 16]; }}`"
        ));
    }
    check_module_unshadowed(resolved, def_id.mod_idx, "IdFactory", block_id)?;
    check_no_blanket_trait_impl(resolved, def_id, "IdFactory", block_id)?;

    let Some(tr) = resolved.mod_apis[def_id.mod_idx].traits.get(def_id.name) else {
        return Err("internal error resolving IdFactory trait definition".to_string());
    };
    validate_trait_header("IdFactory", tr, block_id)?;

    let mut matched_new_id = false;
    for item in &tr.items {
        if let KernelTraitItem::Fn(f) = item
            && f.name == "new_id"
        {
            validate_required_sync_trait_method_base(
                "IdFactory",
                f,
                "fn new_id(&self) -> [u8; 16]",
                block_id,
            )?;
            if f.return_type != KernelType::ByteArray16 {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `IdFactory::new_id` return type is incompatible with '{block_id}' (expected `fn new_id(&self) -> [u8; 16]`)"
                ));
            }
            matched_new_id = true;
        } else {
            validate_extra_trait_item("IdFactory", item, block_id)?;
        }
    }
    if !matched_new_id {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `IdFactory` trait is missing required method `fn new_id(&self) -> [u8; 16]` for '{block_id}'"
        ));
    }
    Ok(())
}

fn verify_clock<'a>(
    resolved: &ResolvedCrate<'a>,
    root_exports: &BTreeMap<&'a str, ExportSlot<'a>>,
    block_id: &str,
) -> std::result::Result<(), String> {
    let missing_ts = format!(
        "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not unconditionally export `Timestamp` at crate root; add `pub struct Timestamp` with `from_unix_millis(i64)` and `as_unix_millis(&self) -> i64` before installing '{block_id}'"
    );
    let ts_id = resolve_root_export(root_exports, "Timestamp", &missing_ts)?;
    if ts_id.kind != DefKind::Struct {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `Timestamp` as a non-struct item; '{block_id}' requires `pub struct Timestamp`"
        ));
    }
    check_module_unshadowed(resolved, ts_id.mod_idx, "Timestamp", block_id)?;

    let Some(ts_struct) = resolved.mod_apis[ts_id.mod_idx].structs.get(ts_id.name) else {
        return Err("internal error resolving Timestamp struct definition".to_string());
    };
    if !ts_struct.public || ts_struct.has_generics {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Timestamp` struct must be unrestricted `pub` and non-generic for '{block_id}'"
        ));
    }
    if let Some(attr) = &ts_struct.unsupported_attr {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Timestamp` carries conditional or unsupported attribute '{attr}' incompatible with '{block_id}'"
        ));
    }

    let missing_clock = format!(
        "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not unconditionally export `Clock` at crate root; add `pub trait Clock: Send + Sync {{ fn now(&self) -> Timestamp; }}` before installing '{block_id}'"
    );
    let clock_id = resolve_root_export(root_exports, "Clock", &missing_clock)?;
    if clock_id.kind != DefKind::Trait {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `Clock` as a non-trait item; '{block_id}' requires `pub trait Clock`"
        ));
    }
    check_module_unshadowed(resolved, clock_id.mod_idx, "Clock", block_id)?;
    check_no_blanket_trait_impl(resolved, clock_id, "Clock", block_id)?;

    let Some(clock_tr) = resolved.mod_apis[clock_id.mod_idx]
        .traits
        .get(clock_id.name)
    else {
        return Err("internal error resolving Clock trait definition".to_string());
    };
    validate_trait_header("Clock", clock_tr, block_id)?;

    let mut matched_now = false;
    for item in &clock_tr.items {
        if let KernelTraitItem::Fn(f) = item
            && f.name == "now"
        {
            validate_required_sync_trait_method_base(
                "Clock",
                f,
                "fn now(&self) -> Timestamp",
                block_id,
            )?;
            let ret_matches = match &f.return_type {
                KernelType::NamedPath(path) => {
                    resolve_type_path_indexed(
                        &resolved.mod_paths,
                        &resolved.path_to_idx,
                        &resolved.pub_exports,
                        &resolved.lexical_scope,
                        clock_id.mod_idx,
                        path,
                    ) == Some(ts_id)
                }
                _ => false,
            };
            if !ret_matches {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `Clock::now` return type does not resolve to the crate-root `Timestamp` struct required by '{block_id}'"
                ));
            }
            matched_now = true;
        } else {
            validate_extra_trait_item("Clock", item, block_id)?;
        }
    }
    if !matched_now {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Clock` trait is missing required method `fn now(&self) -> Timestamp` for '{block_id}'"
        ));
    }

    // Verify inherent methods attached STRICTLY to `ts_id` inside unshadowed modules.
    let methods = resolved
        .inherent_methods
        .get(&ts_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut has_from = false;
    let mut has_as = false;
    for &(impl_mod_idx, m) in methods {
        if !m.public
            || m.is_async
            || m.is_unsafe
            || m.has_abi
            || m.is_variadic
            || m.has_generics
            || m.unsupported_attr.is_some()
        {
            continue;
        }
        if m.name == "from_unix_millis"
            && m.receiver == KernelReceiver::None
            && m.param_types.len() == 1
            && m.param_types[0] == KernelType::I64
            && match &m.return_type {
                KernelType::SelfType => true,
                KernelType::NamedPath(path) => {
                    resolve_type_path_indexed(
                        &resolved.mod_paths,
                        &resolved.path_to_idx,
                        &resolved.pub_exports,
                        &resolved.lexical_scope,
                        impl_mod_idx,
                        path,
                    ) == Some(ts_id)
                }
                _ => false,
            }
        {
            check_module_unshadowed(
                resolved,
                impl_mod_idx,
                "Timestamp::from_unix_millis",
                block_id,
            )?;
            has_from = true;
        }
        if m.name == "as_unix_millis"
            && matches!(
                m.receiver,
                KernelReceiver::RefSelf | KernelReceiver::ValSelf
            )
            && m.param_types.is_empty()
            && m.return_type == KernelType::I64
        {
            check_module_unshadowed(
                resolved,
                impl_mod_idx,
                "Timestamp::as_unix_millis",
                block_id,
            )?;
            has_as = true;
        }
    }

    if !has_from {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Timestamp` is missing compatible unconditional `pub fn from_unix_millis(i64) -> Self` required by '{block_id}'"
        ));
    }
    if !has_as {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Timestamp` is missing compatible unconditional `pub fn as_unix_millis(&self) -> i64` required by '{block_id}'"
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_kernel_path_scales_with_workspace_nesting() {
        assert_eq!(
            relative_path_to_canonical_kernel("backend"),
            "../contracts/crates/shared/kernel/domain"
        );
        assert_eq!(
            relative_path_to_canonical_kernel("services/backend"),
            "../../contracts/crates/shared/kernel/domain"
        );
        assert_eq!(
            relative_path_to_canonical_kernel("."),
            "contracts/crates/shared/kernel/domain"
        );
    }

    #[test]
    fn coalesced_resolver_bounds_overlapping_glob_fan_in_and_caps_work() {
        let mut api = KernelCrateApi::default();
        let mut root = KernelModuleApi::default();
        let mut src = KernelModuleApi::default();
        src.traits.insert(
            "IdFactory".into(),
            KernelTraitApi {
                public: true,
                is_unsafe: false,
                is_auto: false,
                has_generics: false,
                supertraits: vec!["Send".into(), "Sync".into()],
                has_unsupported_supertrait: None,
                items: vec![KernelTraitItem::Fn(KernelFnSig {
                    name: "new_id".into(),
                    public: true,
                    is_async: false,
                    is_unsafe: false,
                    is_const: false,
                    has_abi: false,
                    is_variadic: false,
                    has_generics: false,
                    has_type_or_const_generics: false,
                    has_where_self_sized: false,
                    mentions_self_type: false,
                    receiver: KernelReceiver::RefSelf,
                    param_types: Vec::new(),
                    return_type: KernelType::ByteArray16,
                    has_body: false,
                    unsupported_attr: None,
                })],
                unsupported_attr: None,
            },
        );
        for i in 0..250 {
            src.other_items.insert(format!("Item{i}"), "struct".into());
        }
        api.modules.insert(vec!["src_core".into()], src);

        // 12 intermediate modules all re-exporting the exact same 251 items via glob,
        // then all 12 glob-imported into root (coalescing duplicates in-place).
        for k in 0..12 {
            let name = format!("re{k}");
            let mut m = KernelModuleApi::default();
            m.pub_uses.push(KernelUseEdge {
                leading_colon: false,
                leading_crate: true,
                super_count: 0,
                leading_self: false,
                path_segments: vec!["src_core".into()],
                target: KernelUseTarget::Glob,
            });
            api.modules.insert(vec![name.clone()], m);
            root.pub_uses.push(KernelUseEdge {
                leading_colon: false,
                leading_crate: true,
                super_count: 0,
                leading_self: false,
                path_segments: vec![name],
                target: KernelUseTarget::Glob,
            });
        }
        api.modules.insert(Vec::new(), root);

        assert!(
            verify_kernel_api(&api, RequiredKernelPort::IdFactory, "rust-identity").is_ok(),
            "coalesced 12-way overlapping glob fan-in within slot cap must succeed cleanly"
        );

        // Exceeding MAX_RESOLVED_SLOTS must fail closed cleanly rather than growing unboundedly.
        let mut huge = KernelCrateApi::default();
        let mut huge_root = KernelModuleApi::default();
        for i in 0..=MAX_RESOLVED_SLOTS {
            huge_root
                .other_items
                .insert(format!("S{i}"), "struct".into());
        }
        huge.modules.insert(Vec::new(), huge_root);
        assert!(
            verify_kernel_api(&huge, RequiredKernelPort::IdFactory, "rust-identity")
                .unwrap_err()
                .contains("public slot cap")
        );

        // Private direct items must ALSO be charged BEFORE inserting into direct_private_items.
        let mut huge_priv = KernelCrateApi::default();
        let mut priv_root = KernelModuleApi::default();
        for i in 0..=MAX_RESOLVED_SLOTS {
            priv_root.structs.insert(
                format!("Priv{i}"),
                crate::ports::KernelStructApi {
                    public: false,
                    has_generics: false,
                    unsupported_attr: None,
                },
            );
        }
        huge_priv.modules.insert(Vec::new(), priv_root);
        assert!(
            verify_kernel_api(&huge_priv, RequiredKernelPort::IdFactory, "rust-identity")
                .unwrap_err()
                .contains("private slot cap")
        );

        // Preflight cap on total use edges rejects BEFORE allocating target-index caches.
        let mut huge_edges = KernelCrateApi::default();
        let mut edge_root = KernelModuleApi::default();
        for i in 0..=MAX_KERNEL_USE_EDGES {
            edge_root.local_uses.push(KernelUseEdge {
                leading_colon: false,
                leading_crate: true,
                super_count: 0,
                leading_self: false,
                path_segments: vec![format!("m{i}")],
                target: KernelUseTarget::Glob,
            });
        }
        huge_edges.modules.insert(Vec::new(), edge_root);
        assert!(
            verify_kernel_api(&huge_edges, RequiredKernelPort::IdFactory, "rust-identity")
                .unwrap_err()
                .contains("use edges exceeding resolver cap")
        );
    }
}
