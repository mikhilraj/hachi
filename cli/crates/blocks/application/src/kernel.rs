//! Shared canonical `shared-kernel-domain` package, path, and normalized port-contract verifier.
//!
//! Used identically by `install.rs` (before writes) and `verify.rs` (post-install). All Rust
//! syntax parsing lives in `blocks-infrastructure` via `shared-syntax-infrastructure` (`syn`)
//! behind `WorkspaceStore::inspect_canonical_kernel_api`, while this module performs pure
//! deterministic name/re-export/`DefId` resolution and compiler-aligned signature verification.

use crate::ports::{
    KernelCrateApi, KernelFnSig, KernelPath, KernelReceiver, KernelTraitApi, KernelTraitItem,
    KernelType, KernelUseEdge, KernelUseTarget, WorkspaceStore, WorkspaceWiringSnapshot,
};
use blocks_domain::model::BlockManifest;
use shared_kernel_domain::error::Result;
use std::collections::BTreeMap;

/// Canonical repo-relative directory of Hachi's shared kernel domain crate.
pub const CANONICAL_KERNEL_DIR: &str = "contracts/crates/shared/kernel/domain";
/// Canonical Cargo package name of Hachi's shared kernel domain crate.
pub const CANONICAL_KERNEL_PKG: &str = "shared-kernel-domain";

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
    /// Canonical kernel crate exists at exact path/package name, workspace wiring (if present) is
    /// exact, and the required port is unconditionally exported at crate root with a compatible signature.
    Compatible,
    /// Kernel path, package name, manifest TOML, build-deps, or `[workspace.dependencies]` entry is misconfigured.
    InvalidConfig { path: String, message: String },
    /// Canonical kernel exists but lacks the block's required port or exports an incompatible signature.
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

    // 2. Validate canonical `contracts/crates/shared/kernel/domain/Cargo.toml`.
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
// Pure Normalized Semantic Resolver & Compiler-Aligned Port Contract Checker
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

struct ResolvedCrate<'a> {
    api: &'a KernelCrateApi,
    /// Publicly exported items visible in each module (direct `pub` items + `pub use` chains).
    pub_exports: BTreeMap<Vec<String>, BTreeMap<String, DefId>>,
    /// All items in lexical scope within each module (local items + `pub use` + `use` imports).
    lexical_scope: BTreeMap<Vec<String>, BTreeMap<String, DefId>>,
    /// Inherent `impl` methods attached strictly to the exact resolved target `DefId`!
    inherent_methods: BTreeMap<DefId, Vec<(Vec<String>, KernelFnSig)>>,
}

fn verify_kernel_api(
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

fn resolve_crate_symbols<'a>(api: &'a KernelCrateApi) -> ResolvedCrate<'a> {
    let mut pub_exports: BTreeMap<Vec<String>, BTreeMap<String, DefId>> = BTreeMap::new();
    let mut lexical_scope: BTreeMap<Vec<String>, BTreeMap<String, DefId>> = BTreeMap::new();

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
                pub_map.insert(name.clone(), id);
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
                pub_map.insert(name.clone(), id);
            }
        }
        for name in m.other_items.keys() {
            let id = DefId {
                mod_path: mod_path.clone(),
                name: name.clone(),
                kind: DefKind::Other,
            };
            lex_map.insert(name.clone(), id.clone());
            pub_map.insert(name.clone(), id);
        }

        pub_exports.insert(mod_path.clone(), pub_map);
        lexical_scope.insert(mod_path.clone(), lex_map);
    }

    // 1. Fixed-point propagation of unconditional `pub use` re-exports across all modules.
    for _ in 0..MAX_REEXPORT_HOPS {
        let mut changed = false;
        let snapshot = pub_exports.clone();
        for (mod_path, m) in &api.modules {
            for edge in &m.pub_uses {
                if let Some(target_mod) = resolve_use_module_path(api, mod_path, edge)
                    && let Some(target_exports) = snapshot.get(&target_mod)
                {
                    let pub_dest = pub_exports.entry(mod_path.clone()).or_default();
                    let lex_dest = lexical_scope.entry(mod_path.clone()).or_default();
                    match &edge.target {
                        KernelUseTarget::Named { orig, exported_as } => {
                            if let Some(def_id) = target_exports.get(orig) {
                                if pub_dest.get(exported_as) != Some(def_id) {
                                    pub_dest.insert(exported_as.clone(), def_id.clone());
                                    changed = true;
                                }
                                lex_dest.insert(exported_as.clone(), def_id.clone());
                            }
                        }
                        KernelUseTarget::Glob => {
                            for (name, def_id) in target_exports {
                                if !pub_dest.contains_key(name) {
                                    pub_dest.insert(name.clone(), def_id.clone());
                                    changed = true;
                                }
                                lex_dest
                                    .entry(name.clone())
                                    .or_insert_with(|| def_id.clone());
                            }
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // 2. Populate each module's lexical scope with non-public `use` imports for exact type
    //    resolution inside inherent `impl` blocks and `Clock::now() -> Timestamp`.
    for _ in 0..MAX_REEXPORT_HOPS {
        let mut changed = false;
        let snapshot_pub = pub_exports.clone();
        let snapshot_lex = lexical_scope.clone();
        for (mod_path, m) in &api.modules {
            for edge in &m.local_uses {
                if let Some(target_mod) = resolve_use_module_path(api, mod_path, edge) {
                    // Within the same crate, private `use` can reference public exports or sibling/child items.
                    let source_map = snapshot_pub
                        .get(&target_mod)
                        .or_else(|| snapshot_lex.get(&target_mod));
                    if let Some(target_items) = source_map {
                        let lex_dest = lexical_scope.entry(mod_path.clone()).or_default();
                        match &edge.target {
                            KernelUseTarget::Named { orig, exported_as } => {
                                if let Some(def_id) = target_items.get(orig).or_else(|| {
                                    snapshot_lex.get(&target_mod).and_then(|s| s.get(orig))
                                }) && lex_dest.get(exported_as) != Some(def_id)
                                {
                                    lex_dest.insert(exported_as.clone(), def_id.clone());
                                    changed = true;
                                }
                            }
                            KernelUseTarget::Glob => {
                                for (name, def_id) in target_items {
                                    if !lex_dest.contains_key(name) {
                                        lex_dest.insert(name.clone(), def_id.clone());
                                        changed = true;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // 3. Attach inherent `impl Target { ... }` methods STRICTLY to their exact resolved `DefId`
    //    so an unrelated `Timestamp` struct in another module NEVER supplies methods for crate-root `Timestamp`!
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

/// Resolves a type path inside `current_mod` strictly to a crate-local `DefId`.
fn resolve_type_path(
    api: &KernelCrateApi,
    pub_exports: &BTreeMap<Vec<String>, BTreeMap<String, DefId>>,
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
        // Relative module path from `current_mod`, or fallback from crate root.
        let mut candidate = current_mod.to_vec();
        candidate.extend(mod_segs.iter().cloned());
        if api.modules.contains_key(&candidate) {
            return pub_exports
                .get(&candidate)
                .and_then(|e| e.get(item_name))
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
        .or_else(|| lexical_scope.get(&base).and_then(|s| s.get(item_name)))
        .cloned()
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
            Ok(())
        }
        KernelTraitItem::AssocType { name, .. } => Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` declares associated type '{name}' incompatible with '{block_id}'"
        )),
        KernelTraitItem::AssocConst {
            name,
            has_default,
            unsupported_attr,
        } => {
            if let Some(attr) = unsupported_attr {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}::{name}` carries conditional or unsupported attribute '{attr}' incompatible with '{block_id}'"
                ));
            }
            if !has_default {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` declares required associated const '{name}' without a default value (incompatible with '{block_id}')"
                ));
            }
            Ok(())
        }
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
    root_exports: &BTreeMap<String, DefId>,
    block_id: &str,
) -> std::result::Result<(), String> {
    let Some(def_id) = root_exports.get("IdFactory") else {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not unconditionally export `IdFactory` at crate root; add `pub trait IdFactory: Send + Sync {{ fn new_id(&self) -> [u8; 16]; }}` (or `pub use ...::IdFactory;`) before installing '{block_id}'"
        ));
    };
    if def_id.kind != DefKind::Trait {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `IdFactory` as a non-trait item; '{block_id}' requires `pub trait IdFactory: Send + Sync {{ fn new_id(&self) -> [u8; 16]; }}`"
        ));
    }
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
    root_exports: &BTreeMap<String, DefId>,
    block_id: &str,
) -> std::result::Result<(), String> {
    // 1. Resolve crate-root `Timestamp` struct DefId strictly.
    let Some(ts_id) = root_exports.get("Timestamp") else {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not unconditionally export `Timestamp` at crate root; add `pub struct Timestamp` with `from_unix_millis(i64)` and `as_unix_millis(&self) -> i64` before installing '{block_id}'"
        ));
    };
    if ts_id.kind != DefKind::Struct {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `Timestamp` as a non-struct item; '{block_id}' requires `pub struct Timestamp`"
        ));
    }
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

    // 2. Verify crate-root `Clock` trait AND verify `Clock::now(&self)` returns the EXACT same
    //    `Timestamp` DefId exported at crate root (rejecting unrelated `Timestamp` structs!).
    let Some(clock_id) = root_exports.get("Clock") else {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not unconditionally export `Clock` at crate root; add `pub trait Clock: Send + Sync {{ fn now(&self) -> Timestamp; }}` before installing '{block_id}'"
        ));
    };
    if clock_id.kind != DefKind::Trait {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `Clock` as a non-trait item; '{block_id}' requires `pub trait Clock`"
        ));
    }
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

    // 3. Verify inherent methods attached STRICTLY to `ts_id` (never merging methods from an
    //    unrelated `Timestamp` struct defined in another module!).
    let methods = resolved
        .inherent_methods
        .get(ts_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let has_from = methods.iter().any(|(impl_mod, m)| {
        m.public
            && !m.is_async
            && !m.is_unsafe
            && !m.has_abi
            && !m.is_variadic
            && !m.has_generics
            && m.unsupported_attr.is_none()
            && m.name == "from_unix_millis"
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
    });
    if !has_from {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Timestamp` is missing compatible unconditional `pub fn from_unix_millis(i64) -> Self` required by '{block_id}'"
        ));
    }

    let has_as = methods.iter().any(|(_, m)| {
        m.public
            && !m.is_async
            && !m.is_unsafe
            && !m.has_abi
            && !m.is_variadic
            && !m.has_generics
            && m.unsupported_attr.is_none()
            && m.name == "as_unix_millis"
            && matches!(
                m.receiver,
                KernelReceiver::RefSelf | KernelReceiver::ValSelf
            )
            && m.param_types.is_empty()
            && m.return_type == KernelType::I64
    });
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
