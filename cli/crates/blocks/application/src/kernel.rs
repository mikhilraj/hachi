//! Shared canonical `shared-kernel-domain` package, path, and exported Rust port inspector.
//!
//! Used identically by `install.rs` (before writes) and `verify.rs` (post-install) so a workspace
//! with a wrong kernel path, wrong package name, missing required port (e.g. Clock-only kernel
//! when installing `rust-identity`), or incompatible port signature fails closed cleanly before
//! modifying any file and cannot pass `verify` with broken Cargo wiring.

use crate::ports::{WorkspaceStore, WorkspaceWiringSnapshot};
use blocks_domain::model::BlockManifest;
use shared_kernel_domain::error::Result;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Canonical repo-relative directory of Hachi's shared kernel domain crate.
pub const CANONICAL_KERNEL_DIR: &str = "contracts/crates/shared/kernel/domain";
/// Canonical Cargo package name of Hachi's shared kernel domain crate.
pub const CANONICAL_KERNEL_PKG: &str = "shared-kernel-domain";

/// Maximum Rust source files inspected under `contracts/crates/shared/kernel/domain` (units:
/// files; shipped default: 64 files; safe bound keeping kernel inspection fast and bounded).
const MAX_KERNEL_MODULES: usize = 64;
/// Maximum size of any single inspected kernel Rust source file (units: bytes; shipped default:
/// 524_288 bytes = 512 KiB; safe bound preventing unbounded reads or allocations).
const MAX_KERNEL_FILE_BYTES: usize = 512 * 1024;
/// Maximum nested delimiter depth accepted by the iterative Rust tokenizer (units: nesting
/// levels; shipped default: 64 levels; safe bound against adversarial token nesting).
const MAX_DELIMITER_DEPTH: usize = 64;
/// Maximum fixed-point propagation rounds for `pub use` re-export chains (units: hops; shipped
/// default: 32 hops; safe bound preventing cycles from looping).
const MAX_REEXPORT_HOPS: usize = 32;
/// Maximum recursion depth for nested `use a::{b::{c}};` trees (units: nesting levels; shipped
/// default: 16 levels; safe bound well within small thread stacks).
const MAX_USE_TREE_DEPTH: usize = 16;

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
    /// exact, and the required port is publicly exported at crate root with a compatible signature.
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

    // 3. Inspect canonical kernel Rust crate-root exports (including `pub mod` & `pub use`).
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

    let crate_exports = match inspect_kernel_crate_exports(workspace, &root_file)? {
        Ok(exports) => exports,
        Err(reason) => {
            return Ok(KernelPortDecision::IncompatiblePort {
                path: root_file,
                message: format!(
                    "failed to inspect canonical '{CANONICAL_KERNEL_PKG}' exports for '{block_id}': {reason}"
                ),
            });
        }
    };

    match verify_required_port(&crate_exports, required_port, block_id) {
        Ok(()) => Ok(KernelPortDecision::Compatible),
        Err(message) => Ok(KernelPortDecision::IncompatiblePort {
            path: root_file,
            message,
        }),
    }
}

// ---------------------------------------------------------------------------
// Bounded Iterative Pure-Rust Kernel Export Inspector
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Eq, PartialEq)]
enum Token {
    Ident(String),
    Lifetime(String),
    Punct(char),
    StrLiteral(String),
    Literal,
    Group(char, Vec<Token>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Visibility {
    Public,
    Restricted,
    Private,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReceiverKind {
    None,
    RefSelf,
    MutRefSelf,
    ValSelf,
}

#[derive(Clone, Debug)]
struct FnSig {
    name: String,
    public: bool,
    has_generics: bool,
    receiver: ReceiverKind,
    param_types: Vec<Vec<String>>,
    return_type: Option<Vec<String>>,
    has_body: bool,
}

#[derive(Clone, Debug)]
struct TraitDef {
    public: bool,
    has_generics: bool,
    supertraits: Vec<Vec<String>>,
    methods: Vec<FnSig>,
}

#[derive(Clone, Debug)]
struct StructDef {
    public: bool,
    has_generics: bool,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct DefId {
    mod_path: Vec<String>,
    name: String,
    kind: DefKindTag,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum DefKindTag {
    Trait,
    Struct,
    Other,
}

#[derive(Clone, Debug)]
enum UseTarget {
    Named { orig: String, exported_as: String },
    Glob,
}

#[derive(Clone, Debug)]
struct UseExport {
    leading_crate: bool,
    super_count: usize,
    leading_self: bool,
    path_segments: Vec<String>,
    target: UseTarget,
}

#[derive(Default)]
struct ParsedModule {
    submodules: Vec<(String, Visibility)>,
    traits: BTreeMap<String, TraitDef>,
    structs: BTreeMap<String, StructDef>,
    others: BTreeSet<String>,
    pub_uses: Vec<UseExport>,
    /// Inherent `impl TypeName { ... }` blocks declared in this module.
    inherent_impls: Vec<(Vec<String>, bool, Vec<FnSig>)>,
}

struct CrateExports {
    modules: BTreeMap<Vec<String>, ParsedModule>,
    /// Resolved publicly exported definitions visible in each module (`mod_path -> export_name -> DefId`).
    visible_exports: BTreeMap<Vec<String>, BTreeMap<String, DefId>>,
    /// All inherent `pub` methods collected across the crate keyed by target type's final name.
    inherent_methods_by_type: BTreeMap<String, Vec<FnSig>>,
}

fn verify_required_port(
    exports: &CrateExports,
    required: RequiredKernelPort,
    block_id: &str,
) -> std::result::Result<(), String> {
    let root_exports = exports
        .visible_exports
        .get(&Vec::new())
        .ok_or_else(|| "canonical kernel crate root exports could not be resolved".to_string())?;

    match required {
        RequiredKernelPort::IdFactory => verify_id_factory_port(exports, root_exports, block_id),
        RequiredKernelPort::Clock => verify_clock_port(exports, root_exports, block_id),
    }
}

fn verify_id_factory_port(
    exports: &CrateExports,
    root_exports: &BTreeMap<String, DefId>,
    block_id: &str,
) -> std::result::Result<(), String> {
    let Some(def_id) = root_exports.get("IdFactory") else {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not publicly export `IdFactory` at crate root; add `pub trait IdFactory: Send + Sync {{ fn new_id(&self) -> [u8; 16]; }}` (or `pub use ...::IdFactory;`) before installing '{block_id}'"
        ));
    };
    if def_id.kind != DefKindTag::Trait {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `IdFactory` as a non-trait item; '{block_id}' requires `pub trait IdFactory: Send + Sync {{ fn new_id(&self) -> [u8; 16]; }}`"
        ));
    }
    let Some(tr) = exports
        .modules
        .get(&def_id.mod_path)
        .and_then(|m| m.traits.get(&def_id.name))
    else {
        return Err("internal error resolving IdFactory trait definition".to_string());
    };
    if !tr.public {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `IdFactory` trait must be unrestricted `pub` for '{block_id}'"
        ));
    }
    if tr.has_generics {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `IdFactory` trait declares generic parameters; '{block_id}' requires non-generic `pub trait IdFactory`"
        ));
    }
    validate_standard_supertraits("IdFactory", &tr.supertraits, block_id)?;

    let mut matched_new_id = false;
    for m in &tr.methods {
        if m.name == "new_id" {
            let ret_ok = m.return_type.as_deref().is_some_and(is_byte_array_16);
            if m.has_generics
                || m.receiver != ReceiverKind::RefSelf
                || !m.param_types.is_empty()
                || !ret_ok
            {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `IdFactory::new_id` signature is incompatible with '{block_id}' (expected `fn new_id(&self) -> [u8; 16]`)"
                ));
            }
            matched_new_id = true;
        } else if !m.has_body {
            return Err(format!(
                "canonical '{CANONICAL_KERNEL_PKG}' `IdFactory` declares unsupported required method '{}' without a default body (incompatible with '{block_id}')",
                m.name
            ));
        }
    }
    if !matched_new_id {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `IdFactory` trait is missing required method `fn new_id(&self) -> [u8; 16]` for '{block_id}'"
        ));
    }
    Ok(())
}

fn verify_clock_port(
    exports: &CrateExports,
    root_exports: &BTreeMap<String, DefId>,
    block_id: &str,
) -> std::result::Result<(), String> {
    // 2. Verify `pub struct Timestamp` first so Clock::now can match canonical or aliased Timestamp.
    let Some(ts_id) = root_exports.get("Timestamp") else {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not publicly export `Timestamp` at crate root; add `pub struct Timestamp` with `from_unix_millis(i64)` and `as_unix_millis(&self) -> i64` before installing '{block_id}'"
        ));
    };
    if ts_id.kind != DefKindTag::Struct {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `Timestamp` as a non-struct item; '{block_id}' requires `pub struct Timestamp`"
        ));
    }
    let Some(ts_struct) = exports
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

    // 1. Verify `pub trait Clock { fn now(&self) -> Timestamp; }`.
    let Some(clock_id) = root_exports.get("Clock") else {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' at '{CANONICAL_KERNEL_DIR}' does not publicly export `Clock` at crate root; add `pub trait Clock: Send + Sync {{ fn now(&self) -> Timestamp; }}` before installing '{block_id}'"
        ));
    };
    if clock_id.kind != DefKindTag::Trait {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' exports `Clock` as a non-trait item; '{block_id}' requires `pub trait Clock`"
        ));
    }
    let Some(clock_tr) = exports
        .modules
        .get(&clock_id.mod_path)
        .and_then(|m| m.traits.get(&clock_id.name))
    else {
        return Err("internal error resolving Clock trait definition".to_string());
    };
    if !clock_tr.public || clock_tr.has_generics {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Clock` trait must be unrestricted `pub` and non-generic for '{block_id}'"
        ));
    }
    validate_standard_supertraits("Clock", &clock_tr.supertraits, block_id)?;

    let mut matched_now = false;
    for m in &clock_tr.methods {
        if m.name == "now" {
            let ret_ok = m.return_type.as_deref().is_some_and(|t| {
                is_simple_type_named(t, "Timestamp") || is_simple_type_named(t, &ts_id.name)
            });
            if m.has_generics
                || m.receiver != ReceiverKind::RefSelf
                || !m.param_types.is_empty()
                || !ret_ok
            {
                return Err(format!(
                    "canonical '{CANONICAL_KERNEL_PKG}' `Clock::now` signature is incompatible with '{block_id}' (expected `fn now(&self) -> Timestamp`)"
                ));
            }
            matched_now = true;
        } else if !m.has_body {
            return Err(format!(
                "canonical '{CANONICAL_KERNEL_PKG}' `Clock` declares unsupported required method '{}' without a default body (incompatible with '{block_id}')",
                m.name
            ));
        }
    }
    if !matched_now {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Clock` trait is missing required method `fn now(&self) -> Timestamp` for '{block_id}'"
        ));
    }

    let methods = exports
        .inherent_methods_by_type
        .get(&ts_id.name)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let has_from = methods.iter().any(|m| {
        m.public
            && !m.has_generics
            && m.name == "from_unix_millis"
            && m.receiver == ReceiverKind::None
            && m.param_types.len() == 1
            && is_simple_type_named(&m.param_types[0], "i64")
            && m.return_type.as_deref().is_some_and(|r| {
                is_simple_type_named(r, "Self")
                    || is_simple_type_named(r, &ts_id.name)
                    || is_simple_type_named(r, "Timestamp")
            })
    });
    if !has_from {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Timestamp` is missing compatible `pub fn from_unix_millis(i64) -> Self` required by '{block_id}'"
        ));
    }
    let has_as = methods.iter().any(|m| {
        m.public
            && !m.has_generics
            && m.name == "as_unix_millis"
            && matches!(m.receiver, ReceiverKind::RefSelf | ReceiverKind::ValSelf)
            && m.param_types.is_empty()
            && m.return_type
                .as_deref()
                .is_some_and(|r| is_simple_type_named(r, "i64"))
    });
    if !has_as {
        return Err(format!(
            "canonical '{CANONICAL_KERNEL_PKG}' `Timestamp` is missing compatible `pub fn as_unix_millis(&self) -> i64` required by '{block_id}'"
        ));
    }

    Ok(())
}

fn validate_standard_supertraits(
    trait_name: &str,
    supertraits: &[Vec<String>],
    block_id: &str,
) -> std::result::Result<(), String> {
    for bound in supertraits {
        if bound.is_empty() {
            continue;
        }
        let last = bound.last().map(String::as_str).unwrap_or_default();
        let allowed = matches!(last, "Send" | "Sync" | "Debug" | "'static");
        if !allowed {
            return Err(format!(
                "canonical '{CANONICAL_KERNEL_PKG}' `{trait_name}` has unsupported supertrait bound '{}' incompatible with '{block_id}'",
                bound.join("")
            ));
        }
    }
    Ok(())
}

fn is_byte_array_16(ty: &[String]) -> bool {
    ty.len() == 5
        && ty[0] == "["
        && ty[1] == "u8"
        && ty[2] == ";"
        && matches!(ty[3].as_str(), "16" | "16usize" | "16_usize" | "0x10")
        && ty[4] == "]"
}

fn is_simple_type_named(ty: &[String], expected: &str) -> bool {
    if ty.is_empty() {
        return false;
    }
    // Reject generic/wrapper types like `Result<Timestamp, Error>` or `Option<i64>`.
    if ty
        .iter()
        .any(|t| matches!(t.as_str(), "<" | ">" | "(" | ")" | "[" | "]" | "&" | "*"))
    {
        return false;
    }
    ty.last().map(String::as_str) == Some(expected)
}

fn inspect_kernel_crate_exports(
    workspace: &impl WorkspaceStore,
    root_file: &str,
) -> Result<std::result::Result<CrateExports, String>> {
    let Some(root_src) = workspace.read_file(root_file)? else {
        return Ok(Err(format!("crate root file '{root_file}' does not exist")));
    };

    enum QueueEntry {
        File {
            mod_path: Vec<String>,
            file_path: String,
            src: String,
        },
        Inline {
            mod_path: Vec<String>,
            base_file_path: String,
            tokens: Vec<Token>,
        },
    }

    let mut queue: VecDeque<QueueEntry> = VecDeque::new();
    queue.push_back(QueueEntry::File {
        mod_path: Vec::new(),
        file_path: root_file.to_string(),
        src: root_src,
    });

    let mut modules: BTreeMap<Vec<String>, ParsedModule> = BTreeMap::new();
    let mut visited_files: BTreeSet<String> = BTreeSet::new();
    visited_files.insert(root_file.to_string());
    let mut loaded_count = 0usize;

    while let Some(entry) = queue.pop_front() {
        loaded_count += 1;
        if loaded_count > MAX_KERNEL_MODULES {
            return Ok(Err(format!(
                "kernel crate exceeds inspection cap of {MAX_KERNEL_MODULES} modules"
            )));
        }

        let (mod_path, current_file, tokens) = match entry {
            QueueEntry::File {
                mod_path,
                file_path,
                src,
            } => {
                let toks = match tokenize_rust(&src) {
                    Ok(t) => t,
                    Err(e) => return Ok(Err(format!("{file_path}: {e}"))),
                };
                (mod_path, file_path, toks)
            }
            QueueEntry::Inline {
                mod_path,
                base_file_path,
                tokens,
            } => (mod_path, base_file_path, tokens),
        };

        let mut parsed = ParsedModule::default();
        let mut child_files: Vec<(String, Visibility, Option<String>)> = Vec::new();
        let mut inline_mods: Vec<(String, Visibility, Vec<Token>)> = Vec::new();

        parse_module_items(&tokens, &mut parsed, &mut child_files, &mut inline_mods);

        for (child_name, vis, explicit_path) in child_files {
            parsed.submodules.push((child_name.clone(), vis));
            let mut child_mod_path = mod_path.clone();
            child_mod_path.push(child_name.clone());
            if let Some((resolved_file, child_src)) = load_child_module_file(
                workspace,
                &current_file,
                &child_name,
                explicit_path.as_deref(),
            )? && visited_files.insert(resolved_file.clone())
            {
                queue.push_back(QueueEntry::File {
                    mod_path: child_mod_path,
                    file_path: resolved_file,
                    src: child_src,
                });
            }
        }

        for (child_name, vis, child_tokens) in inline_mods {
            parsed.submodules.push((child_name.clone(), vis));
            let mut child_mod_path = mod_path.clone();
            child_mod_path.push(child_name);
            queue.push_back(QueueEntry::Inline {
                mod_path: child_mod_path,
                base_file_path: current_file.clone(),
                tokens: child_tokens,
            });
        }

        modules.insert(mod_path, parsed);
    }

    // Collect inherent methods across all parsed modules of the crate.
    let mut inherent_methods_by_type: BTreeMap<String, Vec<FnSig>> = BTreeMap::new();
    for parsed in modules.values() {
        for (ty_path, has_generics, fns) in &parsed.inherent_impls {
            if *has_generics {
                continue;
            }
            if let Some(last_name) = ty_path.last() {
                inherent_methods_by_type
                    .entry(last_name.clone())
                    .or_default()
                    .extend(fns.iter().cloned());
            }
        }
    }

    // Resolve direct `pub` items plus fixed-point `pub use` re-exports across modules.
    let mut visible_exports: BTreeMap<Vec<String>, BTreeMap<String, DefId>> = BTreeMap::new();
    for (mod_path, parsed) in &modules {
        let mut map = BTreeMap::new();
        for (name, tr) in &parsed.traits {
            if tr.public {
                map.insert(
                    name.clone(),
                    DefId {
                        mod_path: mod_path.clone(),
                        name: name.clone(),
                        kind: DefKindTag::Trait,
                    },
                );
            }
        }
        for (name, st) in &parsed.structs {
            if st.public {
                map.insert(
                    name.clone(),
                    DefId {
                        mod_path: mod_path.clone(),
                        name: name.clone(),
                        kind: DefKindTag::Struct,
                    },
                );
            }
        }
        for name in &parsed.others {
            map.insert(
                name.clone(),
                DefId {
                    mod_path: mod_path.clone(),
                    name: name.clone(),
                    kind: DefKindTag::Other,
                },
            );
        }
        visible_exports.insert(mod_path.clone(), map);
    }

    for _ in 0..MAX_REEXPORT_HOPS {
        let mut changed = false;
        let snapshot = visible_exports.clone();
        for (mod_path, parsed) in &modules {
            for reexport in &parsed.pub_uses {
                let Some(target_mod) = resolve_use_module_path(&modules, mod_path, reexport) else {
                    continue;
                };
                let Some(target_exports) = snapshot.get(&target_mod) else {
                    continue;
                };
                let dest = visible_exports.entry(mod_path.clone()).or_default();
                match &reexport.target {
                    UseTarget::Named { orig, exported_as } => {
                        if let Some(def_id) = target_exports.get(orig)
                            && dest.get(exported_as) != Some(def_id)
                        {
                            dest.insert(exported_as.clone(), def_id.clone());
                            changed = true;
                        }
                    }
                    UseTarget::Glob => {
                        for (name, def_id) in target_exports {
                            if !dest.contains_key(name) {
                                dest.insert(name.clone(), def_id.clone());
                                changed = true;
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

    Ok(Ok(CrateExports {
        modules,
        visible_exports,
        inherent_methods_by_type,
    }))
}

fn resolve_use_module_path(
    modules: &BTreeMap<Vec<String>, ParsedModule>,
    current_mod: &[String],
    use_exp: &UseExport,
) -> Option<Vec<String>> {
    if use_exp.leading_crate {
        let candidate = use_exp.path_segments.clone();
        return modules.contains_key(&candidate).then_some(candidate);
    }
    if use_exp.super_count > 0 {
        if use_exp.super_count > current_mod.len() {
            return None;
        }
        let mut candidate = current_mod[..current_mod.len() - use_exp.super_count].to_vec();
        candidate.extend(use_exp.path_segments.iter().cloned());
        return modules.contains_key(&candidate).then_some(candidate);
    }
    if use_exp.leading_self {
        let mut candidate = current_mod.to_vec();
        candidate.extend(use_exp.path_segments.iter().cloned());
        return modules.contains_key(&candidate).then_some(candidate);
    }
    // Unqualified relative path: try relative to `current_mod` first, then crate root.
    let mut rel = current_mod.to_vec();
    rel.extend(use_exp.path_segments.iter().cloned());
    if modules.contains_key(&rel) {
        return Some(rel);
    }
    let root_rel = use_exp.path_segments.clone();
    modules.contains_key(&root_rel).then_some(root_rel)
}

fn load_child_module_file(
    workspace: &impl WorkspaceStore,
    current_file: &str,
    child_name: &str,
    explicit_path: Option<&str>,
) -> Result<Option<(String, String)>> {
    let parent_dir = match current_file.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => CANONICAL_KERNEL_DIR,
    };
    let mut candidates: Vec<String> = Vec::new();
    if let Some(explicit) = explicit_path {
        if let Some(joined) = normalize_joined_rel_path(parent_dir, explicit)
            && joined.starts_with(&format!("{CANONICAL_KERNEL_DIR}/"))
        {
            candidates.push(joined);
        }
    } else {
        let file_name = current_file
            .rsplit_once('/')
            .map_or(current_file, |(_, f)| f);
        let search_dir = if file_name == "lib.rs" || file_name == "mod.rs" {
            parent_dir.to_string()
        } else {
            let stem = file_name.strip_suffix(".rs").unwrap_or(file_name);
            format!("{parent_dir}/{stem}")
        };
        candidates.push(format!("{search_dir}/{child_name}.rs"));
        candidates.push(format!("{search_dir}/{child_name}/mod.rs"));
    }

    for candidate in candidates {
        if let Some(content) = workspace.read_file(&candidate)? {
            return Ok(Some((candidate, content)));
        }
    }
    Ok(None)
}

fn tokenize_rust(src: &str) -> std::result::Result<Vec<Token>, String> {
    if src.len() > MAX_KERNEL_FILE_BYTES {
        return Err(format!(
            "source file size {} exceeds limit of {MAX_KERNEL_FILE_BYTES} bytes",
            src.len()
        ));
    }
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut stack: Vec<(char, Vec<Token>)> = vec![('\0', Vec::new())];

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment `// ...`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment `/* ... */`
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i + 1 < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth > 0 {
                return Err("unterminated block comment".into());
            }
            continue;
        }

        // Raw string literal: `r"..."`, `r#"..."#`, `br"..."`, `cr"..."`
        if let Some(end_pos) = try_skip_raw_string(bytes, i) {
            i = end_pos;
            stack.last_mut().unwrap().1.push(Token::Literal);
            continue;
        }

        // Raw identifier: `r#ident`
        if b == b'r' && i + 2 < bytes.len() && bytes[i + 1] == b'#' && is_ident_start(bytes[i + 2])
        {
            i += 2;
            let start = i;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            stack
                .last_mut()
                .unwrap()
                .1
                .push(Token::Ident(src[start..i].to_string()));
            continue;
        }

        // Byte/C string or byte char literal: `b"..."`, `c"..."`, `b'...'`
        if (b == b'b' || b == b'c') && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            i = skip_quoted_string(bytes, i + 1)?;
            stack.last_mut().unwrap().1.push(Token::Literal);
            continue;
        }
        if b == b'b' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
            i = skip_char_literal(bytes, i + 1)?;
            stack.last_mut().unwrap().1.push(Token::Literal);
            continue;
        }

        // Standard string literal `"..."`
        if b == b'"' {
            let (end_pos, text) = read_quoted_string(src, i)?;
            i = end_pos;
            stack.last_mut().unwrap().1.push(Token::StrLiteral(text));
            continue;
        }

        // Char literal vs lifetime `'a`
        if b == b'\'' {
            if let Some(end_pos) = try_skip_char_literal(src, i) {
                i = end_pos;
                stack.last_mut().unwrap().1.push(Token::Literal);
                continue;
            }
            i += 1;
            let start = i;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            let lt = format!("'{}", &src[start..i]);
            stack.last_mut().unwrap().1.push(Token::Lifetime(lt));
            continue;
        }

        // Identifier or numeric token
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_continue(bytes[i]) {
                i += 1;
            }
            stack
                .last_mut()
                .unwrap()
                .1
                .push(Token::Ident(src[start..i].to_string()));
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            stack
                .last_mut()
                .unwrap()
                .1
                .push(Token::Ident(src[start..i].to_string()));
            continue;
        }

        // Delimited groups
        match b {
            b'(' | b'[' | b'{' => {
                if stack.len() > MAX_DELIMITER_DEPTH {
                    return Err(format!(
                        "Rust source exceeds maximum delimiter nesting depth ({MAX_DELIMITER_DEPTH})"
                    ));
                }
                stack.push((b as char, Vec::new()));
                i += 1;
            }
            b')' | b']' | b'}' => {
                let expected_open = match b {
                    b')' => '(',
                    b']' => '[',
                    _ => '{',
                };
                if stack.len() <= 1 || stack.last().unwrap().0 != expected_open {
                    return Err(format!("unbalanced closing delimiter '{}'", b as char));
                }
                let (open, group_tokens) = stack.pop().unwrap();
                stack
                    .last_mut()
                    .unwrap()
                    .1
                    .push(Token::Group(open, group_tokens));
                i += 1;
            }
            other => {
                stack
                    .last_mut()
                    .unwrap()
                    .1
                    .push(Token::Punct(other as char));
                i += 1;
            }
        }
    }

    if stack.len() != 1 {
        return Err("unclosed delimiter in Rust source".into());
    }
    Ok(stack.pop().unwrap().1)
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn try_skip_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    if bytes[i] == b'b' || bytes[i] == b'c' {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'r' {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while i < bytes.len() && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    i += 1;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let mut matched = 0usize;
            while matched < hashes
                && i + 1 + matched < bytes.len()
                && bytes[i + 1 + matched] == b'#'
            {
                matched += 1;
            }
            if matched == hashes {
                return Some(i + 1 + hashes);
            }
        }
        i += 1;
    }
    Some(bytes.len())
}

fn read_quoted_string(
    src: &str,
    open_quote: usize,
) -> std::result::Result<(usize, String), String> {
    let bytes = src.as_bytes();
    let mut i = open_quote + 1;
    let mut out = String::new();
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i] != b'\\' && bytes[i] != b'"' {
            i += 1;
        }
        if i > start {
            out.push_str(&src[start..i]);
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'"' {
            return Ok((i + 1, out));
        }
        // Escape byte
        i += 1;
        if i >= bytes.len() {
            break;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    Err("unterminated string literal".into())
}

fn skip_quoted_string(bytes: &[u8], open_quote: usize) -> std::result::Result<usize, String> {
    let mut i = open_quote + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            return Ok(i + 1);
        }
        i += 1;
    }
    Err("unterminated string literal".into())
}

fn skip_char_literal(bytes: &[u8], open_quote: usize) -> std::result::Result<usize, String> {
    let mut i = open_quote + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'\'' {
            return Ok(i + 1);
        }
        i += 1;
    }
    Err("unterminated byte/char literal".into())
}

fn try_skip_char_literal(src: &str, open_quote: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let next = open_quote + 1;
    if next >= bytes.len() {
        return None;
    }
    if bytes[next] == b'\\' {
        let mut i = next + 2;
        while i < bytes.len() && bytes[i] != b'\'' && bytes[i] != b'\n' {
            i += 1;
        }
        return (i < bytes.len() && bytes[i] == b'\'').then_some(i + 1);
    }
    let ch = src[next..].chars().next()?;
    let after = next + ch.len_utf8();
    (after < bytes.len() && bytes[after] == b'\'').then_some(after + 1)
}

fn parse_module_items(
    tokens: &[Token],
    parsed: &mut ParsedModule,
    child_files: &mut Vec<(String, Visibility, Option<String>)>,
    inline_mods: &mut Vec<(String, Visibility, Vec<Token>)>,
) {
    let mut i = 0usize;
    while i < tokens.len() {
        // Consume leading outer/inner attributes (`#[...]` / `#![...]`).
        let mut is_cfg_test = false;
        let mut path_attr: Option<String> = None;
        while i < tokens.len() {
            if matches!(tokens[i], Token::Punct('#')) {
                let mut j = i + 1;
                if j < tokens.len() && matches!(tokens[j], Token::Punct('!')) {
                    j += 1;
                }
                if let Some(Token::Group('[', attr_tokens)) = tokens.get(j) {
                    if attr_is_cfg_test(attr_tokens) {
                        is_cfg_test = true;
                    }
                    if let Some(p) = extract_path_attr(attr_tokens) {
                        path_attr = Some(p);
                    }
                    i = j + 1;
                    continue;
                }
            }
            break;
        }
        if i >= tokens.len() {
            break;
        }

        // Parse optional visibility (`pub`, `pub(...)`).
        let vis = parse_visibility(tokens, &mut i);
        if i >= tokens.len() {
            break;
        }

        // Skip optional item qualifiers (`unsafe`, `async`, `const`, `default`, `extern "..."`).
        while let Some(Token::Ident(kw)) = tokens.get(i) {
            match kw.as_str() {
                "unsafe" | "async" | "const" | "default" => i += 1,
                "extern" => {
                    i += 1;
                    if matches!(tokens.get(i), Some(Token::Literal | Token::StrLiteral(_))) {
                        i += 1;
                    }
                }
                _ => break,
            }
        }

        let Some(Token::Ident(kw)) = tokens.get(i) else {
            i = skip_to_item_end(tokens, i);
            continue;
        };

        if is_cfg_test {
            i = skip_to_item_end(tokens, i);
            continue;
        }

        match kw.as_str() {
            "mod" => {
                i += 1;
                if let Some(Token::Ident(name)) = tokens.get(i) {
                    let name = name.clone();
                    i += 1;
                    match tokens.get(i) {
                        Some(Token::Punct(';')) => {
                            child_files.push((name, vis, path_attr));
                            i += 1;
                        }
                        Some(Token::Group('{', body)) => {
                            inline_mods.push((name, vis, body.clone()));
                            i += 1;
                        }
                        _ => i = skip_to_item_end(tokens, i),
                    }
                } else {
                    i = skip_to_item_end(tokens, i);
                }
            }
            "use" => {
                i += 1;
                let start = i;
                while i < tokens.len() && !matches!(tokens[i], Token::Punct(';')) {
                    i += 1;
                }
                if vis == Visibility::Public {
                    parse_use_tree(&tokens[start..i], &mut parsed.pub_uses);
                }
                if i < tokens.len() {
                    i += 1; // consume `;`
                }
            }
            "trait" => {
                i += 1;
                if let Some(Token::Ident(name)) = tokens.get(i) {
                    let name = name.clone();
                    i += 1;
                    let has_generics = skip_generics(tokens, &mut i);
                    let supertraits = parse_supertraits(tokens, &mut i);
                    skip_where_clause(tokens, &mut i);
                    if let Some(Token::Group('{', body)) = tokens.get(i) {
                        let methods = parse_trait_or_impl_methods(body, true);
                        parsed.traits.insert(
                            name,
                            TraitDef {
                                public: vis == Visibility::Public,
                                has_generics,
                                supertraits,
                                methods,
                            },
                        );
                        i += 1;
                    } else {
                        i = skip_to_item_end(tokens, i);
                    }
                } else {
                    i = skip_to_item_end(tokens, i);
                }
            }
            "struct" => {
                i += 1;
                if let Some(Token::Ident(name)) = tokens.get(i) {
                    let name = name.clone();
                    i += 1;
                    let has_generics = skip_generics(tokens, &mut i);
                    parsed.structs.insert(
                        name,
                        StructDef {
                            public: vis == Visibility::Public,
                            has_generics,
                        },
                    );
                }
                i = skip_to_item_end(tokens, i);
            }
            "enum" | "type" | "fn" | "static" | "union" => {
                i += 1;
                if vis == Visibility::Public
                    && let Some(Token::Ident(name)) = tokens.get(i)
                {
                    parsed.others.insert(name.clone());
                }
                i = skip_to_item_end(tokens, i);
            }
            "impl" => {
                i += 1;
                let has_generics = skip_generics(tokens, &mut i);
                let header_start = i;
                while i < tokens.len() && !matches!(tokens[i], Token::Group('{', _)) {
                    i += 1;
                }
                let header = &tokens[header_start..i];
                let is_trait_impl = header
                    .iter()
                    .any(|t| matches!(t, Token::Ident(s) if s == "for"));
                if let Some(Token::Group('{', body)) = tokens.get(i) {
                    if !is_trait_impl {
                        let ty_path = extract_impl_target_type_path(header);
                        if !ty_path.is_empty() {
                            let methods = parse_trait_or_impl_methods(body, false);
                            parsed.inherent_impls.push((ty_path, has_generics, methods));
                        }
                    }
                    i += 1;
                }
            }
            _ => {
                i = skip_to_item_end(tokens, i);
            }
        }
    }
}

fn attr_is_cfg_test(attr_tokens: &[Token]) -> bool {
    if !matches!(attr_tokens.first(), Some(Token::Ident(s)) if s == "cfg") {
        return false;
    }
    let Some(Token::Group('(', inner)) = attr_tokens.get(1) else {
        return false;
    };
    inner.len() == 1 && matches!(&inner[0], Token::Ident(s) if s == "test")
}

fn extract_path_attr(attr_tokens: &[Token]) -> Option<String> {
    if attr_tokens.len() == 3
        && matches!(&attr_tokens[0], Token::Ident(s) if s == "path")
        && matches!(&attr_tokens[1], Token::Punct('='))
        && let Token::StrLiteral(path) = &attr_tokens[2]
    {
        return Some(path.clone());
    }
    None
}

fn parse_visibility(tokens: &[Token], i: &mut usize) -> Visibility {
    if matches!(tokens.get(*i), Some(Token::Ident(s)) if s == "pub") {
        *i += 1;
        if matches!(tokens.get(*i), Some(Token::Group('(', _))) {
            *i += 1;
            return Visibility::Restricted;
        }
        return Visibility::Public;
    }
    Visibility::Private
}

fn skip_generics(tokens: &[Token], i: &mut usize) -> bool {
    if !matches!(tokens.get(*i), Some(Token::Punct('<'))) {
        return false;
    }
    let mut depth = 0usize;
    while *i < tokens.len() {
        match &tokens[*i] {
            Token::Punct('<') => depth += 1,
            Token::Punct('>') => {
                depth = depth.saturating_sub(1);
                *i += 1;
                if depth == 0 {
                    return true;
                }
                continue;
            }
            _ => {}
        }
        *i += 1;
    }
    true
}

fn parse_supertraits(tokens: &[Token], i: &mut usize) -> Vec<Vec<String>> {
    if !matches!(tokens.get(*i), Some(Token::Punct(':'))) {
        return Vec::new();
    }
    *i += 1;
    let mut bounds: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut angle_depth = 0usize;
    while *i < tokens.len() {
        match &tokens[*i] {
            Token::Group('{', _) => break,
            Token::Ident(kw) if kw == "where" && angle_depth == 0 => break,
            Token::Punct('<') => {
                angle_depth += 1;
                cur.push("<".into());
                *i += 1;
            }
            Token::Punct('>') => {
                angle_depth = angle_depth.saturating_sub(1);
                cur.push(">".into());
                *i += 1;
            }
            Token::Punct('+') if angle_depth == 0 => {
                if !cur.is_empty() {
                    bounds.push(std::mem::take(&mut cur));
                }
                *i += 1;
            }
            Token::Ident(s) => {
                cur.push(s.clone());
                *i += 1;
            }
            Token::Lifetime(lt) => {
                cur.push(lt.clone());
                *i += 1;
            }
            Token::Punct(c) => {
                cur.push(c.to_string());
                *i += 1;
            }
            _ => *i += 1,
        }
    }
    if !cur.is_empty() {
        bounds.push(cur);
    }
    bounds
}

fn skip_where_clause(tokens: &[Token], i: &mut usize) {
    if !matches!(tokens.get(*i), Some(Token::Ident(s)) if s == "where") {
        return;
    }
    while *i < tokens.len() && !matches!(tokens[*i], Token::Group('{', _) | Token::Punct(';')) {
        *i += 1;
    }
}

fn skip_to_item_end(tokens: &[Token], mut i: usize) -> usize {
    while i < tokens.len() {
        match &tokens[i] {
            Token::Punct(';') => return i + 1,
            Token::Group('{', _) => return i + 1,
            _ => i += 1,
        }
    }
    i
}

fn extract_impl_target_type_path(header: &[Token]) -> Vec<String> {
    let mut out = Vec::new();
    for tok in header {
        match tok {
            Token::Ident(s) if s == "where" => break,
            Token::Punct('<') => break,
            Token::Ident(s) => out.push(s.clone()),
            Token::Punct(':') => {}
            _ => break,
        }
    }
    out
}

fn parse_trait_or_impl_methods(body: &[Token], in_trait: bool) -> Vec<FnSig> {
    let mut methods = Vec::new();
    let mut i = 0usize;
    while i < body.len() {
        // Skip attributes
        let mut is_cfg_test = false;
        while i < body.len() && matches!(body[i], Token::Punct('#')) {
            if let Some(Token::Group('[', attr)) = body.get(i + 1) {
                if attr_is_cfg_test(attr) {
                    is_cfg_test = true;
                }
                i += 2;
                continue;
            }
            break;
        }
        if i >= body.len() {
            break;
        }
        let vis = parse_visibility(body, &mut i);
        while let Some(Token::Ident(kw)) = body.get(i) {
            match kw.as_str() {
                "const" | "async" | "unsafe" | "default" => i += 1,
                "extern" => {
                    i += 1;
                    if matches!(body.get(i), Some(Token::Literal | Token::StrLiteral(_))) {
                        i += 1;
                    }
                }
                _ => break,
            }
        }
        if is_cfg_test {
            i = skip_to_item_end(body, i);
            continue;
        }
        if !matches!(body.get(i), Some(Token::Ident(s)) if s == "fn") {
            i = skip_to_item_end(body, i);
            continue;
        }
        i += 1;
        let Some(Token::Ident(name)) = body.get(i) else {
            i = skip_to_item_end(body, i);
            continue;
        };
        let name = name.clone();
        i += 1;
        let has_generics = skip_generics(body, &mut i);
        let Some(Token::Group('(', param_tokens)) = body.get(i) else {
            i = skip_to_item_end(body, i);
            continue;
        };
        let (receiver, param_types) = parse_fn_params(param_tokens);
        i += 1;

        let return_type = if matches!(body.get(i), Some(Token::Punct('-')))
            && matches!(body.get(i + 1), Some(Token::Punct('>')))
        {
            i += 2;
            let start = i;
            while i < body.len()
                && !matches!(body[i], Token::Group('{', _) | Token::Punct(';'))
                && !matches!(&body[i], Token::Ident(s) if s == "where")
            {
                i += 1;
            }
            Some(flatten_type_tokens(&body[start..i]))
        } else {
            None
        };
        skip_where_clause(body, &mut i);
        let has_body = matches!(body.get(i), Some(Token::Group('{', _)));
        if i < body.len() {
            i += 1;
        }
        methods.push(FnSig {
            name,
            public: in_trait || vis == Visibility::Public,
            has_generics,
            receiver,
            param_types,
            return_type,
            has_body,
        });
    }
    methods
}

fn parse_fn_params(tokens: &[Token]) -> (ReceiverKind, Vec<Vec<String>>) {
    let mut parts: Vec<&[Token]> = Vec::new();
    let mut start = 0usize;
    for (idx, tok) in tokens.iter().enumerate() {
        if matches!(tok, Token::Punct(',')) {
            if idx > start {
                parts.push(&tokens[start..idx]);
            }
            start = idx + 1;
        }
    }
    if start < tokens.len() {
        parts.push(&tokens[start..]);
    }

    let mut receiver = ReceiverKind::None;
    let mut param_types = Vec::new();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx == 0
            && let Some(recv) = parse_receiver(part)
        {
            receiver = recv;
            continue;
        }
        if let Some(colon_pos) = part.iter().position(|t| matches!(t, Token::Punct(':'))) {
            param_types.push(flatten_type_tokens(&part[colon_pos + 1..]));
        }
    }
    (receiver, param_types)
}

fn parse_receiver(part: &[Token]) -> Option<ReceiverKind> {
    let mut i = 0usize;
    // Skip attributes on receiver if any.
    while matches!(part.get(i), Some(Token::Punct('#'))) {
        i += 2;
    }
    if matches!(part.get(i), Some(Token::Punct('&'))) {
        i += 1;
        if matches!(part.get(i), Some(Token::Lifetime(_))) {
            i += 1;
        }
        let is_mut = matches!(part.get(i), Some(Token::Ident(s)) if s == "mut");
        if is_mut {
            i += 1;
        }
        if matches!(part.get(i), Some(Token::Ident(s)) if s == "self") {
            return Some(if is_mut {
                ReceiverKind::MutRefSelf
            } else {
                ReceiverKind::RefSelf
            });
        }
        return None;
    }
    if matches!(part.get(i), Some(Token::Ident(s)) if s == "mut") {
        i += 1;
    }
    if matches!(part.get(i), Some(Token::Ident(s)) if s == "self") && i + 1 == part.len() {
        return Some(ReceiverKind::ValSelf);
    }
    None
}

fn flatten_type_tokens(tokens: &[Token]) -> Vec<String> {
    let mut out = Vec::new();
    for tok in tokens {
        match tok {
            Token::Ident(s) => out.push(s.clone()),
            Token::Lifetime(lt) => out.push(lt.clone()),
            Token::Punct(c) => out.push(c.to_string()),
            Token::StrLiteral(_) | Token::Literal => out.push("<lit>".into()),
            Token::Group(open, inner) => {
                let close = match open {
                    '(' => ")",
                    '[' => "]",
                    '{' => "}",
                    _ => "",
                };
                out.push(open.to_string());
                out.extend(flatten_type_tokens(inner));
                out.push(close.to_string());
            }
        }
    }
    out
}

fn parse_use_tree(tokens: &[Token], out: &mut Vec<UseExport>) {
    let mut prefix = Vec::new();
    let mut i = 0usize;
    let mut leading_crate = false;
    let mut leading_self = false;
    let mut super_count = 0usize;

    if matches!(tokens.get(i), Some(Token::Punct(':')))
        && matches!(tokens.get(i + 1), Some(Token::Punct(':')))
    {
        i += 2;
        leading_crate = true;
    }
    if matches!(tokens.get(i), Some(Token::Ident(s)) if s == "crate") {
        leading_crate = true;
        i += 1;
        if matches!(tokens.get(i), Some(Token::Punct(':')))
            && matches!(tokens.get(i + 1), Some(Token::Punct(':')))
        {
            i += 2;
        }
    } else if matches!(tokens.get(i), Some(Token::Ident(s)) if s == "self") {
        leading_self = true;
        i += 1;
        if matches!(tokens.get(i), Some(Token::Punct(':')))
            && matches!(tokens.get(i + 1), Some(Token::Punct(':')))
        {
            i += 2;
        }
    } else {
        while matches!(tokens.get(i), Some(Token::Ident(s)) if s == "super") {
            super_count += 1;
            i += 1;
            if matches!(tokens.get(i), Some(Token::Punct(':')))
                && matches!(tokens.get(i + 1), Some(Token::Punct(':')))
            {
                i += 2;
            }
        }
    }

    expand_use_subtree(
        &tokens[i..],
        leading_crate,
        super_count,
        leading_self,
        &mut prefix,
        0,
        out,
    );
}

fn expand_use_subtree(
    tokens: &[Token],
    leading_crate: bool,
    super_count: usize,
    leading_self: bool,
    prefix: &mut Vec<String>,
    depth: usize,
    out: &mut Vec<UseExport>,
) {
    if depth >= MAX_USE_TREE_DEPTH || tokens.is_empty() {
        return;
    }
    let mut i = 0usize;
    let saved_len = prefix.len();

    while i < tokens.len() {
        match &tokens[i] {
            Token::Group('{', inner) => {
                // Split comma-separated subtrees inside `{ ... }`.
                let mut start = 0usize;
                for (idx, tok) in inner.iter().enumerate() {
                    if matches!(tok, Token::Punct(',')) {
                        expand_use_subtree(
                            &inner[start..idx],
                            leading_crate,
                            super_count,
                            leading_self,
                            prefix,
                            depth + 1,
                            out,
                        );
                        start = idx + 1;
                    }
                }
                if start < inner.len() {
                    expand_use_subtree(
                        &inner[start..],
                        leading_crate,
                        super_count,
                        leading_self,
                        prefix,
                        depth + 1,
                        out,
                    );
                }
                prefix.truncate(saved_len);
                return;
            }
            Token::Punct('*') => {
                out.push(UseExport {
                    leading_crate,
                    super_count,
                    leading_self,
                    path_segments: prefix.clone(),
                    target: UseTarget::Glob,
                });
                prefix.truncate(saved_len);
                return;
            }
            Token::Ident(seg) => {
                // Check for `seg as alias` at end of path.
                if matches!(tokens.get(i + 1), Some(Token::Ident(kw)) if kw == "as")
                    && let Some(Token::Ident(alias)) = tokens.get(i + 2)
                {
                    if seg == "self" {
                        if let Some((orig, mod_segs)) = prefix.split_last() {
                            out.push(UseExport {
                                leading_crate,
                                super_count,
                                leading_self,
                                path_segments: mod_segs.to_vec(),
                                target: UseTarget::Named {
                                    orig: orig.clone(),
                                    exported_as: alias.clone(),
                                },
                            });
                        }
                    } else {
                        out.push(UseExport {
                            leading_crate,
                            super_count,
                            leading_self,
                            path_segments: prefix.clone(),
                            target: UseTarget::Named {
                                orig: seg.clone(),
                                exported_as: alias.clone(),
                            },
                        });
                    }
                    prefix.truncate(saved_len);
                    return;
                }
                // Check for `::` continuation.
                if matches!(tokens.get(i + 1), Some(Token::Punct(':')))
                    && matches!(tokens.get(i + 2), Some(Token::Punct(':')))
                {
                    prefix.push(seg.clone());
                    i += 3;
                    continue;
                }
                // Leaf item: `prefix::seg` (ignore bare `self` which only re-exports the module).
                if seg != "self" {
                    out.push(UseExport {
                        leading_crate,
                        super_count,
                        leading_self,
                        path_segments: prefix.clone(),
                        target: UseTarget::Named {
                            orig: seg.clone(),
                            exported_as: seg.clone(),
                        },
                    });
                }
                prefix.truncate(saved_len);
                return;
            }
            _ => i += 1,
        }
    }

    prefix.truncate(saved_len);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_tokenizer_enforces_depth_and_size_caps_on_small_thread_stack() {
        let handle = std::thread::Builder::new()
            .name("small-stack-kernel-tok".into())
            .stack_size(128 * 1024)
            .spawn(|| {
                let at_limit = format!(
                    "{}{}",
                    "{".repeat(MAX_DELIMITER_DEPTH),
                    "}".repeat(MAX_DELIMITER_DEPTH)
                );
                assert!(tokenize_rust(&at_limit).is_ok());

                let over_limit = format!(
                    "{}{}",
                    "{".repeat(MAX_DELIMITER_DEPTH + 1),
                    "}".repeat(MAX_DELIMITER_DEPTH + 1)
                );
                let err = tokenize_rust(&over_limit).unwrap_err();
                assert!(err.contains("delimiter nesting depth"), "{err}");

                let deep = format!("{}{}", "(".repeat(256), ")".repeat(256));
                assert!(tokenize_rust(&deep).is_err());

                let oversized = " ".repeat(MAX_KERNEL_FILE_BYTES + 1);
                let size_err = tokenize_rust(&oversized).unwrap_err();
                assert!(size_err.contains("exceeds limit"), "{size_err}");

                // Raw strings, nested block comments, and lifetimes tokenize cleanly without confusion.
                let sample = r####"
                    /* outer /* inner */ still comment */
                    pub const RAW: &str = r#"pub trait Fake { fn new_id(&self) -> [u8; 16]; }"#;
                    pub trait IdFactory: Send + Sync {
                        fn new_id(&'static self) -> [u8; 16];
                    }
                "####;
                let toks = tokenize_rust(sample).expect("valid sample");
                let mut parsed = ParsedModule::default();
                let mut cf = Vec::new();
                let mut im = Vec::new();
                parse_module_items(&toks, &mut parsed, &mut cf, &mut im);
                assert!(!parsed.traits.contains_key("Fake"));
                assert!(parsed.traits.contains_key("IdFactory"));
            })
            .expect("spawn small-stack thread");
        handle
            .join()
            .expect("small-stack kernel tokenizer test passed");
    }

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
