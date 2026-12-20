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
//!   `Sync`, `Debug`, `Sized`), use non-local wildcard globs, declare conflicting blanket
//!   `impl<T> Trait for T`, have competing ambiguous glob exports, or have private names shadowing
//!   a `pub use ...::*` glob export.

use crate::ports::{
    KernelCrateApi, KernelFnSig, KernelPath, KernelReceiver, KernelTraitApi, KernelTraitItem,
    KernelType, KernelUseEdge, KernelUseTarget, WorkspaceStore, WorkspaceWiringSnapshot,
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

/// Maximum fixed-point propagation rounds for `pub use` / `use` re-export chains (units: hops;
/// shipped default: 32 hops; safe bound preventing cyclic re-exports from looping).
const MAX_REEXPORT_HOPS: usize = 32;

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
            || obs.version.is_some()
            || obs.package_alias.is_some()
            || !obs.features.is_empty()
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
    Other,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct DefId {
    mod_path: Vec<String>,
    name: String,
    kind: DefKind,
}

/// Export slot tracking provenance so competing globs (`E0659`), duplicate explicit exports, and
/// private shadowing of public globs (`E0603`) fail closed cleanly.
#[derive(Clone, Debug, Eq, PartialEq)]
enum ExportSlot {
    Direct(DefId),
    ExplicitUse(DefId),
    Glob(DefId),
    Ambiguous(String),
    ShadowedByPrivate(String),
}

impl ExportSlot {
    fn resolved_def(&self) -> Option<&DefId> {
        match self {
            Self::Direct(d) | Self::ExplicitUse(d) | Self::Glob(d) => Some(d),
            Self::Ambiguous(_) | Self::ShadowedByPrivate(_) => None,
        }
    }
}

struct ResolvedCrate<'a> {
    api: &'a KernelCrateApi,
    pub_exports: BTreeMap<Vec<String>, BTreeMap<String, ExportSlot>>,
    lexical_scope: BTreeMap<Vec<String>, BTreeMap<String, DefId>>,
    modules_with_external_glob: BTreeSet<Vec<String>>,
    inherent_methods: BTreeMap<DefId, Vec<(Vec<String>, KernelFnSig)>>,
}

/// Verifies a normalized [`KernelCrateApi`] against `required` within the bounded supported subset.
pub fn verify_kernel_api(
    api: &KernelCrateApi,
    required: RequiredKernelPort,
    block_id: &str,
) -> std::result::Result<(), String> {
    let resolved = resolve_crate_symbols(api);
    let root_exports = resolved
        .pub_exports
        .get(&Vec::new())
        .ok_or_else(|| "canonical kernel crate root exports could not be resolved".to_string())?;

    match required {
        RequiredKernelPort::IdFactory => verify_id_factory(&resolved, root_exports, block_id),
        RequiredKernelPort::Clock => verify_clock(&resolved, root_exports, block_id),
    }
}

fn merge_export_slot(
    existing: Option<&ExportSlot>,
    incoming: ExportSlot,
    name: &str,
) -> Option<ExportSlot> {
    match (existing, incoming) {
        (None, slot) => Some(slot),
        (Some(ExportSlot::Direct(_)), ExportSlot::Glob(_)) => None,
        (Some(ExportSlot::ExplicitUse(_)), ExportSlot::Glob(_)) => None,
        (Some(ExportSlot::ShadowedByPrivate(_)), ExportSlot::Glob(_)) => None,
        (Some(ExportSlot::Ambiguous(_)), _) => None,
        (Some(ExportSlot::Glob(a)), ExportSlot::Glob(b)) => {
            if a == &b {
                None
            } else {
                Some(ExportSlot::Ambiguous(format!(
                    "competing `pub use ...::*` glob re-exports both export `{name}`"
                )))
            }
        }
        (Some(ExportSlot::Glob(_)), ExportSlot::ExplicitUse(b)) => Some(ExportSlot::ExplicitUse(b)),
        (Some(ExportSlot::Direct(a)), ExportSlot::ExplicitUse(b))
        | (Some(ExportSlot::ExplicitUse(a)), ExportSlot::ExplicitUse(b)) => {
            if a == &b {
                None
            } else {
                Some(ExportSlot::Ambiguous(format!(
                    "duplicate public definitions/re-exports for `{name}`"
                )))
            }
        }
        (Some(ExportSlot::ShadowedByPrivate(_)), ExportSlot::ExplicitUse(b)) => {
            Some(ExportSlot::ExplicitUse(b))
        }
        (Some(cur), ExportSlot::ShadowedByPrivate(msg)) => {
            if matches!(cur, ExportSlot::Glob(_)) {
                Some(ExportSlot::ShadowedByPrivate(msg))
            } else {
                None
            }
        }
        (_, ExportSlot::Ambiguous(msg)) => Some(ExportSlot::Ambiguous(msg)),
        (_, ExportSlot::Direct(_)) => None,
    }
}

fn resolve_crate_symbols<'a>(api: &'a KernelCrateApi) -> ResolvedCrate<'a> {
    let mut pub_exports: BTreeMap<Vec<String>, BTreeMap<String, ExportSlot>> = BTreeMap::new();
    let mut lexical_scope: BTreeMap<Vec<String>, BTreeMap<String, DefId>> = BTreeMap::new();
    let mut modules_with_external_glob: BTreeSet<Vec<String>> = BTreeSet::new();

    for (mod_path, m) in &api.modules {
        let mut pub_map = BTreeMap::new();
        let mut lex_map = BTreeMap::new();

        for (name, tr) in &m.traits {
            let id = DefId {
                mod_path: mod_path.clone(),
                name: name.clone(),
                kind: DefKind::Trait,
            };
            lex_map.insert(name.clone(), id.clone());
            if tr.public {
                pub_map.insert(name.clone(), ExportSlot::Direct(id));
            }
        }
        for (name, st) in &m.structs {
            let id = DefId {
                mod_path: mod_path.clone(),
                name: name.clone(),
                kind: DefKind::Struct,
            };
            lex_map.insert(name.clone(), id.clone());
            if st.public {
                pub_map.insert(name.clone(), ExportSlot::Direct(id));
            }
        }
        for name in m.other_items.keys() {
            let id = DefId {
                mod_path: mod_path.clone(),
                name: name.clone(),
                kind: DefKind::Other,
            };
            lex_map.insert(name.clone(), id.clone());
            pub_map.insert(name.clone(), ExportSlot::Direct(id));
        }

        pub_exports.insert(mod_path.clone(), pub_map);
        lexical_scope.insert(mod_path.clone(), lex_map);
    }

    // 1. Delta-based fixed-point propagation of unconditional `pub use` re-exports (no full-map cloning).
    for _ in 0..MAX_REEXPORT_HOPS {
        let mut deltas: Vec<(Vec<String>, String, ExportSlot)> = Vec::new();
        for (mod_path, m) in &api.modules {
            let current_exports = pub_exports.get(mod_path);
            for edge in &m.pub_uses {
                let Some(target_mod) = resolve_use_module_path(api, mod_path, edge) else {
                    if matches!(edge.target, KernelUseTarget::Glob) {
                        modules_with_external_glob.insert(mod_path.clone());
                    }
                    continue;
                };
                let Some(target_exports) = pub_exports.get(&target_mod) else {
                    continue;
                };
                match &edge.target {
                    KernelUseTarget::Named { orig, exported_as } => {
                        if let Some(slot) = target_exports.get(orig) {
                            let incoming = if m.private_names.contains(exported_as) {
                                ExportSlot::ShadowedByPrivate(format!(
                                    "`pub use` re-export of `{exported_as}` conflicts with a private item or import in the same module (E0252)"
                                ))
                            } else {
                                match slot {
                                    ExportSlot::Ambiguous(msg) => {
                                        ExportSlot::Ambiguous(msg.clone())
                                    }
                                    ExportSlot::ShadowedByPrivate(msg) => {
                                        ExportSlot::ShadowedByPrivate(msg.clone())
                                    }
                                    other => match other.resolved_def() {
                                        Some(def_id) => ExportSlot::ExplicitUse(def_id.clone()),
                                        None => continue,
                                    },
                                }
                            };
                            let existing = current_exports.and_then(|c| c.get(exported_as));
                            if let Some(next_slot) =
                                merge_export_slot(existing, incoming, exported_as)
                            {
                                deltas.push((mod_path.clone(), exported_as.clone(), next_slot));
                            }
                        }
                    }
                    KernelUseTarget::Glob => {
                        for (name, slot) in target_exports {
                            let incoming = if m.private_names.contains(name) {
                                ExportSlot::ShadowedByPrivate(format!(
                                    "`pub use ...::*` re-export of `{name}` is shadowed by a private item or import in the same module (E0603)"
                                ))
                            } else {
                                match slot {
                                    ExportSlot::Ambiguous(msg) => {
                                        ExportSlot::Ambiguous(msg.clone())
                                    }
                                    ExportSlot::ShadowedByPrivate(msg) => {
                                        ExportSlot::ShadowedByPrivate(msg.clone())
                                    }
                                    other => match other.resolved_def() {
                                        Some(def_id) => ExportSlot::Glob(def_id.clone()),
                                        None => continue,
                                    },
                                }
                            };
                            let existing = current_exports.and_then(|c| c.get(name));
                            if let Some(next_slot) = merge_export_slot(existing, incoming, name) {
                                deltas.push((mod_path.clone(), name.clone(), next_slot));
                            }
                        }
                    }
                }
            }
        }
        if deltas.is_empty() {
            break;
        }
        for (mod_path, name, next_slot) in deltas {
            let dest = pub_exports.entry(mod_path.clone()).or_default();
            // Re-merge in case multiple edges in the same round touched the same key (e.g. two competing globs!).
            let merged = merge_export_slot(dest.get(&name), next_slot, &name);
            if let Some(final_slot) = merged {
                if let Some(def_id) = final_slot.resolved_def() {
                    lexical_scope
                        .entry(mod_path)
                        .or_default()
                        .entry(name.clone())
                        .or_insert_with(|| def_id.clone());
                }
                dest.insert(name, final_slot);
            }
        }
    }

    // 2. Delta-based fixed-point propagation of non-public `use` imports into lexical scope.
    for _ in 0..MAX_REEXPORT_HOPS {
        let mut lex_deltas: Vec<(Vec<String>, String, DefId)> = Vec::new();
        for (mod_path, m) in &api.modules {
            let current_lex = lexical_scope.get(mod_path);
            for edge in &m.local_uses {
                let Some(target_mod) = resolve_use_module_path(api, mod_path, edge) else {
                    if matches!(edge.target, KernelUseTarget::Glob) {
                        modules_with_external_glob.insert(mod_path.clone());
                    }
                    continue;
                };
                match &edge.target {
                    KernelUseTarget::Named { orig, exported_as } => {
                        let def_id = pub_exports
                            .get(&target_mod)
                            .and_then(|e| e.get(orig))
                            .and_then(ExportSlot::resolved_def)
                            .or_else(|| lexical_scope.get(&target_mod).and_then(|s| s.get(orig)));
                        if let Some(def_id) = def_id
                            && current_lex.and_then(|c| c.get(exported_as)) != Some(def_id)
                        {
                            lex_deltas.push((
                                mod_path.clone(),
                                exported_as.clone(),
                                def_id.clone(),
                            ));
                        }
                    }
                    KernelUseTarget::Glob => {
                        if let Some(target_pub) = pub_exports.get(&target_mod) {
                            for (name, slot) in target_pub {
                                if let Some(def_id) = slot.resolved_def()
                                    && !current_lex.is_some_and(|c| c.contains_key(name))
                                {
                                    lex_deltas.push((
                                        mod_path.clone(),
                                        name.clone(),
                                        def_id.clone(),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
        if lex_deltas.is_empty() {
            break;
        }
        for (mod_path, name, def_id) in lex_deltas {
            lexical_scope
                .entry(mod_path)
                .or_default()
                .insert(name, def_id);
        }
    }

    // 3. Attach inherent `impl Target { ... }` methods STRICTLY to their exact resolved `DefId`.
    let mut inherent_methods: BTreeMap<DefId, Vec<(Vec<String>, KernelFnSig)>> = BTreeMap::new();
    for (mod_path, m) in &api.modules {
        for imp in &m.inherent_impls {
            if imp.is_unsafe || imp.has_generics || imp.unsupported_attr.is_some() {
                continue;
            }
            if let Some(target_def) = resolve_type_path(
                api,
                &pub_exports,
                &lexical_scope,
                mod_path,
                &imp.target_path,
            ) {
                let entry = inherent_methods.entry(target_def).or_default();
                for method in &imp.methods {
                    entry.push((mod_path.clone(), method.clone()));
                }
            }
        }
    }

    ResolvedCrate {
        api,
        pub_exports,
        lexical_scope,
        modules_with_external_glob,
        inherent_methods,
    }
}

fn resolve_use_module_path(
    api: &KernelCrateApi,
    current_mod: &[String],
    edge: &KernelUseEdge,
) -> Option<Vec<String>> {
    if edge.leading_colon || edge.leading_crate {
        let candidate = edge.path_segments.clone();
        return api.modules.contains_key(&candidate).then_some(candidate);
    }
    if edge.super_count > 0 {
        if edge.super_count > current_mod.len() {
            return None;
        }
        let mut candidate = current_mod[..current_mod.len() - edge.super_count].to_vec();
        candidate.extend(edge.path_segments.iter().cloned());
        return api.modules.contains_key(&candidate).then_some(candidate);
    }
    if edge.leading_self {
        let mut candidate = current_mod.to_vec();
        candidate.extend(edge.path_segments.iter().cloned());
        return api.modules.contains_key(&candidate).then_some(candidate);
    }
    let mut rel = current_mod.to_vec();
    rel.extend(edge.path_segments.iter().cloned());
    if api.modules.contains_key(&rel) {
        return Some(rel);
    }
    let root_rel = edge.path_segments.clone();
    api.modules.contains_key(&root_rel).then_some(root_rel)
}

fn resolve_type_path(
    api: &KernelCrateApi,
    pub_exports: &BTreeMap<Vec<String>, BTreeMap<String, ExportSlot>>,
    lexical_scope: &BTreeMap<Vec<String>, BTreeMap<String, DefId>>,
    current_mod: &[String],
    path: &KernelPath,
) -> Option<DefId> {
    if path.segments.is_empty() {
        return None;
    }
    if !path.leading_colon && path.segments.len() == 1 {
        let ident = &path.segments[0];
        return lexical_scope
            .get(current_mod)
            .and_then(|s| s.get(ident))
            .cloned();
    }
    let (item_name, mod_segs) = path.segments.split_last()?;
    let mut idx = 0usize;
    let mut base: Vec<String> = if path.leading_colon {
        Vec::new()
    } else if mod_segs.first().map(String::as_str) == Some("crate") {
        idx = 1;
        Vec::new()
    } else if mod_segs.first().map(String::as_str) == Some("self") {
        idx = 1;
        current_mod.to_vec()
    } else if mod_segs.first().map(String::as_str) == Some("super") {
        let mut supers = 0usize;
        while mod_segs.get(idx).map(String::as_str) == Some("super") {
            supers += 1;
            idx += 1;
        }
        if supers > current_mod.len() {
            return None;
        }
        current_mod[..current_mod.len() - supers].to_vec()
    } else {
        let mut candidate = current_mod.to_vec();
        candidate.extend(mod_segs.iter().cloned());
        if api.modules.contains_key(&candidate) {
            return pub_exports
                .get(&candidate)
                .and_then(|e| e.get(item_name))
                .and_then(ExportSlot::resolved_def)
                .or_else(|| lexical_scope.get(&candidate).and_then(|s| s.get(item_name)))
                .cloned();
        }
        Vec::new()
    };
    base.extend(mod_segs[idx..].iter().cloned());
    if !api.modules.contains_key(&base) {
        return None;
    }
    pub_exports
        .get(&base)
        .and_then(|e| e.get(item_name))
        .and_then(ExportSlot::resolved_def)
        .or_else(|| lexical_scope.get(&base).and_then(|s| s.get(item_name)))
        .cloned()
}

fn check_module_unshadowed(
    resolved: &ResolvedCrate<'_>,
    mod_path: &[String],
    item_label: &str,
    block_id: &str,
) -> std::result::Result<(), String> {
    if let Some(m) = resolved.api.modules.get(mod_path)
        && !m.shadowed_reserved_names.is_empty()
    {
        let names: Vec<&str> = m
            .shadowed_reserved_names
            .iter()
            .map(String::as_str)
            .collect();
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' module defining `{item_label}` shadows reserved primitive/prelude name(s) {names:?}, outside the supported verification subset for '{block_id}'"
        ));
    }
    if resolved.modules_with_external_glob.contains(mod_path) {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' module defining `{item_label}` contains a non-local wildcard `use ...::*` import that may shadow prelude/primitive types, outside the supported subset for '{block_id}'"
        ));
    }
    Ok(())
}

fn check_no_blanket_trait_impl(
    resolved: &ResolvedCrate<'_>,
    trait_def_id: &DefId,
    trait_name: &str,
    block_id: &str,
) -> std::result::Result<(), String> {
    for (mod_path, m) in &resolved.api.modules {
        for blanket_path in &m.blanket_trait_impls {
            let resolved_trait = resolve_type_path(
                resolved.api,
                &resolved.pub_exports,
                &resolved.lexical_scope,
                mod_path,
                blanket_path,
            );
            if resolved_trait.as_ref() == Some(trait_def_id) {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' declares a blanket `impl<T> {trait_name} for T` which conflicts with generated adapters (E0119) for '{block_id}'"
                ));
            }
        }
    }
    Ok(())
}

fn resolve_root_export<'a>(
    root_exports: &'a BTreeMap<String, ExportSlot>,
    name: &str,
    missing_help: &str,
) -> std::result::Result<&'a DefId, String> {
    let Some(slot) = root_exports.get(name) else {
        return Err(missing_help.to_string());
    };
    match slot {
        ExportSlot::Direct(d) | ExportSlot::ExplicitUse(d) | ExportSlot::Glob(d) => Ok(d),
        ExportSlot::Ambiguous(msg) => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' export `{name}` is ambiguous: {msg}"
        )),
        ExportSlot::ShadowedByPrivate(msg) => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' export `{name}` is shadowed: {msg}"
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

fn verify_id_factory(
    resolved: &ResolvedCrate<'_>,
    root_exports: &BTreeMap<String, ExportSlot>,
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
    check_module_unshadowed(resolved, &def_id.mod_path, "IdFactory", block_id)?;
    check_no_blanket_trait_impl(resolved, def_id, "IdFactory", block_id)?;

    let Some(tr) = resolved
        .api
        .modules
        .get(&def_id.mod_path)
        .and_then(|m| m.traits.get(&def_id.name))
    else {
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

fn verify_clock(
    resolved: &ResolvedCrate<'_>,
    root_exports: &BTreeMap<String, ExportSlot>,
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
    check_module_unshadowed(resolved, &ts_id.mod_path, "Timestamp", block_id)?;

    let Some(ts_struct) = resolved
        .api
        .modules
        .get(&ts_id.mod_path)
        .and_then(|m| m.structs.get(&ts_id.name))
    else {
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
    check_module_unshadowed(resolved, &clock_id.mod_path, "Clock", block_id)?;
    check_no_blanket_trait_impl(resolved, clock_id, "Clock", block_id)?;

    let Some(clock_tr) = resolved
        .api
        .modules
        .get(&clock_id.mod_path)
        .and_then(|m| m.traits.get(&clock_id.name))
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
                    resolve_type_path(
                        resolved.api,
                        &resolved.pub_exports,
                        &resolved.lexical_scope,
                        &clock_id.mod_path,
                        path,
                    )
                    .as_ref()
                        == Some(ts_id)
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
        .get(ts_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut has_from = false;
    let mut has_as = false;
    for (impl_mod, m) in methods {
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
                    resolve_type_path(
                        resolved.api,
                        &resolved.pub_exports,
                        &resolved.lexical_scope,
                        impl_mod,
                        path,
                    )
                    .as_ref()
                        == Some(ts_id)
                }
                _ => false,
            }
        {
            check_module_unshadowed(resolved, impl_mod, "Timestamp::from_unix_millis", block_id)?;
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
            check_module_unshadowed(resolved, impl_mod, "Timestamp::as_unix_millis", block_id)?;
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
}
