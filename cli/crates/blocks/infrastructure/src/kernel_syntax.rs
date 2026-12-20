//! Bounded `shared-syntax-infrastructure` (`syn`) Rust AST extractor for canonical
//! `contracts/crates/shared/kernel/domain` port inspection.
//!
//! Supported bounded subset (fail-closed outside this subset; never executes macros, build
//! scripts, or consumer project code):
//! - Unconditional Rust modules (`mod foo;`, inline `mod foo { ... }`, and literal `#[path = "..."]`
//!   staying within `contracts/crates/shared/kernel/domain`), bounded BEFORE retaining sources by
//!   `MAX_KERNEL_MODULES`, `MAX_KERNEL_FILE_BYTES`, and `MAX_KERNEL_TOTAL_BYTES`.
//! - Unconditional `use` / `pub use` trees (bounded by `MAX_USE_TREE_DEPTH`), traits, structs,
//!   inherent `impl` blocks, and blanket `impl<T> Trait for T` detection.
//! - Pre-parse iterative delimiter depth guard (`MAX_DELIMITER_DEPTH`) executed BEFORE calling
//!   `syn::parse_file` so deeply nested files fail closed within constrained thread stacks.

use blocks_application::kernel::{CANONICAL_KERNEL_DIR, normalize_joined_rel_path};
use blocks_application::ports::{
    KernelCrateApi, KernelFnSig, KernelInherentImpl, KernelModuleApi, KernelPath, KernelReceiver,
    KernelStructApi, KernelTraitApi, KernelTraitItem, KernelType, KernelUseEdge, KernelUseTarget,
};
use shared_kernel_domain::error::Result;
use shared_syntax_infrastructure::syn::{
    self, Attribute, Expr, FnArg, GenericParam, Generics, ImplItem, Item, Lit, Meta, PathArguments,
    ReturnType, Signature, TraitItem, Type, TypeParamBound, UseTree, Visibility, WherePredicate,
    ext::IdentExt, visit::Visit,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Maximum Rust modules (files + inline `mod { ... }`) discovered in `shared-kernel-domain`
/// (units: modules; shipped default: 64 modules; enforced BEFORE reading or queuing children).
const MAX_KERNEL_MODULES: usize = 64;
/// Maximum byte length of any single inspected kernel Rust source file
/// (units: bytes; shipped default: 524_288 bytes = 512 KiB; enforced BEFORE reading into memory).
const MAX_KERNEL_FILE_BYTES: usize = 512 * 1024;
/// Maximum cumulative bytes read across all inspected kernel Rust source files
/// (units: bytes; shipped default: 2_097_152 bytes = 2 MiB; enforced BEFORE reading each file).
const MAX_KERNEL_TOTAL_BYTES: usize = 2 * 1024 * 1024;
/// Maximum nested `()`, `[]`, `{}` delimiter depth accepted before invoking `syn::parse_file`
/// (units: nesting levels; shipped default: 64 levels; safe bound tested at limit on budgeted stack).
const MAX_DELIMITER_DEPTH: usize = 64;
/// Maximum nested `<` generic/angle depth within a single statement before invoking `syn::parse_file`
/// (units: nesting levels; shipped default: 48 levels; prevents deep generic type recursion).
const MAX_ANGLE_DEPTH: usize = 48;
/// Maximum recursion depth when flattening nested `use a::{b::{c}};` trees
/// (units: nesting levels; shipped default: 16 levels; safe bound against deep use trees).
const MAX_USE_TREE_DEPTH: usize = 16;
/// Explicit thread stack budget for `syn::parse_file`, AST normalization, and `syn::File` drop
/// (units: bytes; shipped default: 4_194_304 bytes = 4 MiB; isolates recursive `syn` parser frames
/// from arbitrary caller thread stack sizes such as 128 KiB workers).
const KERNEL_SYN_PARSE_STACK_BYTES: usize = 4 * 1024 * 1024;

/// Outcome of a pre-checked bounded file read before retaining source bytes in memory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BoundedSourceRead {
    Missing,
    Ok(String),
    TooLarge(u64),
    InvalidUtf8,
}

/// Reserved primitive/prelude identifiers whose local shadowing or non-canonical rebinding inside
/// a port-defining module would invalidate spelling-based type/bound agreement with `rustc`.
fn is_reserved_contract_name(name: &str) -> bool {
    matches!(
        name,
        "u8" | "i64" | "Send" | "Sync" | "Debug" | "Sized" | "core" | "std" | "fmt" | "marker"
    )
}

struct PendingFile {
    mod_path: Vec<String>,
    file_path: String,
    child_dir: String,
    src: String,
}

struct ExternalModDecl {
    child_mod_path: Vec<String>,
    child_name: String,
    current_child_dir: String,
    explicit_path: Option<String>,
    origin_file: String,
}

struct ParsedFileSummary {
    modules: Vec<(Vec<String>, KernelModuleApi)>,
    external_mods: Vec<ExternalModDecl>,
    new_modules_discovered: usize,
}

/// Extracts the normalized unconditional Rust API surface of `shared-kernel-domain` starting at
/// `root_file` using `shared-syntax-infrastructure` (`syn`).
///
/// Each file is parsed, normalized to plain data, and its `syn::File` AST is dropped inside a
/// short-lived scoped worker thread with an explicit `KERNEL_SYN_PARSE_STACK_BYTES` stack budget,
/// keeping the caller thread's stack frame tiny even under 128 KiB worker stacks.
pub fn extract_canonical_kernel_api<F>(
    mut read_bounded: F,
    root_file: &str,
) -> Result<std::result::Result<KernelCrateApi, String>>
where
    F: FnMut(&str, usize) -> Result<BoundedSourceRead>,
{
    let mut total_bytes = 0usize;
    let root_src = match read_bounded(root_file, MAX_KERNEL_FILE_BYTES)? {
        BoundedSourceRead::Missing => {
            return Ok(Err(format!("crate root file '{root_file}' does not exist")));
        }
        BoundedSourceRead::TooLarge(len) => {
            return Ok(Err(format!(
                "{root_file}: source file size {len} exceeds limit of {MAX_KERNEL_FILE_BYTES} bytes"
            )));
        }
        BoundedSourceRead::InvalidUtf8 => {
            return Ok(Err(format!("{root_file}: source file is not valid UTF-8")));
        }
        BoundedSourceRead::Ok(src) => src,
    };
    total_bytes = total_bytes.saturating_add(root_src.len());
    if total_bytes > MAX_KERNEL_TOTAL_BYTES {
        return Ok(Err(format!(
            "kernel crate source exceeds cumulative inspection limit of {MAX_KERNEL_TOTAL_BYTES} bytes"
        )));
    }

    let mut queue: VecDeque<PendingFile> = VecDeque::new();
    let mut discovered_modules = 1usize;
    queue.push_back(PendingFile {
        mod_path: Vec::new(),
        file_path: root_file.to_string(),
        child_dir: parent_dir_of(root_file).to_string(),
        src: root_src,
    });

    let mut modules: BTreeMap<Vec<String>, KernelModuleApi> = BTreeMap::new();
    let mut visited_files: BTreeSet<String> = BTreeSet::new();
    visited_files.insert(root_file.to_string());

    while let Some(pending) = queue.pop_front() {
        if let Err(err) = check_source_bounds(&pending.src) {
            return Ok(Err(format!("{}: {err}", pending.file_path)));
        }
        let remaining_modules = MAX_KERNEL_MODULES.saturating_sub(discovered_modules);
        let summary = match parse_file_on_budgeted_stack(
            &pending.file_path,
            pending.mod_path,
            pending.child_dir,
            &pending.src,
            remaining_modules,
        ) {
            Ok(summary) => summary,
            Err(err) => return Ok(Err(err)),
        };
        drop(pending.src);

        discovered_modules = discovered_modules.saturating_add(summary.new_modules_discovered);
        for (mod_path, mod_api) in summary.modules {
            if modules.contains_key(&mod_path) {
                return Ok(Err(format!(
                    "{}: duplicate module path '{}'",
                    pending.file_path,
                    mod_path.join("::")
                )));
            }
            modules.insert(mod_path, mod_api);
        }

        for ext in summary.external_mods {
            let remaining_budget = MAX_KERNEL_TOTAL_BYTES.saturating_sub(total_bytes);
            let per_file_limit = MAX_KERNEL_FILE_BYTES.min(remaining_budget);
            match load_child_module_file(
                &mut read_bounded,
                &visited_files,
                &ext.current_child_dir,
                &ext.child_name,
                ext.explicit_path.as_deref(),
                per_file_limit,
            )? {
                Ok(Some(loaded)) => {
                    total_bytes = total_bytes.saturating_add(loaded.src.len());
                    if total_bytes > MAX_KERNEL_TOTAL_BYTES {
                        return Ok(Err(format!(
                            "kernel crate source exceeds cumulative inspection limit of {MAX_KERNEL_TOTAL_BYTES} bytes"
                        )));
                    }
                    if !visited_files.insert(loaded.file_path.clone()) {
                        return Ok(Err(format!(
                            "{}: duplicate module source file '{}' referenced by multiple modules (outside the supported verification subset)",
                            ext.origin_file, loaded.file_path
                        )));
                    }
                    queue.push_back(PendingFile {
                        mod_path: ext.child_mod_path,
                        file_path: loaded.file_path,
                        child_dir: loaded.next_child_dir,
                        src: loaded.src,
                    });
                }
                Ok(None) => {}
                Err(err) => return Ok(Err(format!("{}: {err}", ext.origin_file))),
            }
        }
    }

    Ok(Ok(KernelCrateApi { modules }))
}

fn parse_file_on_budgeted_stack(
    file_path: &str,
    root_mod_path: Vec<String>,
    root_child_dir: String,
    src: &str,
    remaining_module_budget: usize,
) -> std::result::Result<ParsedFileSummary, String> {
    std::thread::scope(|scope| {
        let handle = std::thread::Builder::new()
            .name("hachi-kernel-syn".into())
            .stack_size(KERNEL_SYN_PARSE_STACK_BYTES)
            .spawn_scoped(scope, move || {
                parse_and_normalize_file(
                    file_path,
                    root_mod_path,
                    root_child_dir,
                    src,
                    remaining_module_budget,
                )
            })
            .map_err(|err| format!("{file_path}: failed to spawn parser worker thread: {err}"))?;
        handle
            .join()
            .map_err(|_| format!("{file_path}: Rust syntax parser worker panicked"))?
    })
}

fn parse_and_normalize_file(
    file_path: &str,
    root_mod_path: Vec<String>,
    root_child_dir: String,
    src: &str,
    remaining_module_budget: usize,
) -> std::result::Result<ParsedFileSummary, String> {
    let parsed_file =
        syn::parse_file(src).map_err(|err| format!("{file_path}: Rust parse error: {err}"))?;
    if let Some(attr) = find_unsupported_attr(&parsed_file.attrs, false, false) {
        return Err(format!(
            "{file_path}: unsupported crate/module inner attribute '{attr}'"
        ));
    }

    let mut work: VecDeque<(Vec<String>, String, Vec<Item>)> = VecDeque::new();
    work.push_back((root_mod_path, root_child_dir, parsed_file.items));

    let mut modules: Vec<(Vec<String>, KernelModuleApi)> = Vec::new();
    let mut external_mods: Vec<ExternalModDecl> = Vec::new();
    let mut new_modules_discovered = 0usize;

    while let Some((mod_path, current_child_dir, items)) = work.pop_front() {
        let mut mod_api = KernelModuleApi::default();

        for item in items {
            match item {
                Item::Mod(m) => {
                    let child_name = m.ident.unraw().to_string();
                    let is_pub = is_unrestricted_pub(&m.vis);
                    if is_reserved_contract_name(&child_name) {
                        mod_api.shadowed_reserved_names.insert(child_name.clone());
                    }
                    if !is_pub {
                        mod_api.private_names.insert(child_name.clone());
                    }
                    if find_unsupported_attr(&m.attrs, false, true).is_some() {
                        continue;
                    }
                    if mod_api
                        .submodules
                        .insert(child_name.clone(), is_pub)
                        .is_some()
                    {
                        return Err(format!(
                            "{file_path}: duplicate module declaration '{child_name}'"
                        ));
                    }
                    let explicit_path = extract_literal_path_attr(&m.attrs)
                        .map_err(|err| format!("{file_path}: {err}"))?;

                    new_modules_discovered += 1;
                    if new_modules_discovered > remaining_module_budget {
                        return Err(format!(
                            "kernel crate exceeds inspection cap of {MAX_KERNEL_MODULES} modules"
                        ));
                    }

                    let mut child_mod_path = mod_path.clone();
                    child_mod_path.push(child_name.clone());

                    if let Some((_, inline_items)) = m.content {
                        let next_child_dir = if let Some(explicit) = explicit_path.as_deref() {
                            match normalize_joined_rel_path(&current_child_dir, explicit) {
                                Some(joined)
                                    if joined == CANONICAL_KERNEL_DIR
                                        || joined
                                            .starts_with(&format!("{CANONICAL_KERNEL_DIR}/")) =>
                                {
                                    joined
                                }
                                _ => {
                                    return Err(format!(
                                        "{file_path}: inline mod #[path = \"{explicit}\"] escapes '{CANONICAL_KERNEL_DIR}'"
                                    ));
                                }
                            }
                        } else {
                            format!("{current_child_dir}/{child_name}")
                        };
                        work.push_back((child_mod_path, next_child_dir, inline_items));
                    } else {
                        external_mods.push(ExternalModDecl {
                            child_mod_path,
                            child_name,
                            current_child_dir: current_child_dir.clone(),
                            explicit_path,
                            origin_file: file_path.to_string(),
                        });
                    }
                }
                Item::Use(u) => {
                    if find_unsupported_attr(&u.attrs, false, false).is_some() {
                        continue;
                    }
                    let mut edges = Vec::new();
                    flatten_use_tree(
                        &u.tree,
                        u.leading_colon.is_some(),
                        &mut Vec::new(),
                        0,
                        &mut edges,
                    )
                    .map_err(|err| format!("{file_path}: {err}"))?;
                    let is_pub = is_unrestricted_pub(&u.vis);
                    for edge in &edges {
                        if let KernelUseTarget::Named { orig, exported_as } = &edge.target {
                            if !is_pub {
                                mod_api.private_names.insert(exported_as.clone());
                            }
                            if is_reserved_contract_name(exported_as)
                                && !is_canonical_std_reserved_import(edge, orig, exported_as)
                            {
                                mod_api.shadowed_reserved_names.insert(exported_as.clone());
                            }
                        }
                    }
                    if is_pub {
                        mod_api.pub_uses.extend(edges);
                    } else {
                        mod_api.local_uses.extend(edges);
                    }
                }
                Item::Trait(t) => {
                    let name = t.ident.unraw().to_string();
                    if is_reserved_contract_name(&name) {
                        mod_api.shadowed_reserved_names.insert(name.clone());
                    }
                    if !is_unrestricted_pub(&t.vis) {
                        mod_api.private_names.insert(name.clone());
                    }
                    let trait_api = extract_trait_api(&t);
                    mod_api.traits.insert(name, trait_api);
                }
                Item::Struct(s) => {
                    let name = s.ident.unraw().to_string();
                    if is_reserved_contract_name(&name) {
                        mod_api.shadowed_reserved_names.insert(name.clone());
                    }
                    if !is_unrestricted_pub(&s.vis) {
                        mod_api.private_names.insert(name.clone());
                    }
                    let has_generics = !s.generics.params.is_empty()
                        || s.generics
                            .where_clause
                            .as_ref()
                            .is_some_and(|w| !w.predicates.is_empty());
                    let unsupported_attr = find_unsupported_attr(&s.attrs, true, false);
                    mod_api.structs.insert(
                        name,
                        KernelStructApi {
                            public: is_unrestricted_pub(&s.vis),
                            has_generics,
                            unsupported_attr,
                        },
                    );
                }
                Item::Impl(imp) => {
                    if let Some((trait_path, _)) = &imp.trait_ {
                        if is_blanket_for_type_param(&imp)
                            && let Some(norm) = normalize_simple_path(trait_path)
                        {
                            mod_api.blanket_trait_impls.push(norm);
                        }
                        continue;
                    }
                    if let Some(inherent) = extract_inherent_impl(&imp) {
                        mod_api.inherent_impls.push(inherent);
                    }
                }
                Item::Enum(e) => {
                    record_other_item(&mut mod_api, e.ident.unraw().to_string(), &e.vis, "enum");
                }
                Item::Type(ty) => {
                    record_other_item(
                        &mut mod_api,
                        ty.ident.unraw().to_string(),
                        &ty.vis,
                        "type alias",
                    );
                }
                Item::Fn(f) => {
                    record_other_item(&mut mod_api, f.sig.ident.unraw().to_string(), &f.vis, "fn");
                }
                Item::Const(c) => {
                    record_other_item(&mut mod_api, c.ident.unraw().to_string(), &c.vis, "const");
                }
                Item::Static(s) => {
                    record_other_item(&mut mod_api, s.ident.unraw().to_string(), &s.vis, "static");
                }
                Item::Union(u) => {
                    record_other_item(&mut mod_api, u.ident.unraw().to_string(), &u.vis, "union");
                }
                _ => {}
            }
        }

        modules.push((mod_path, mod_api));
    }

    Ok(ParsedFileSummary {
        modules,
        external_mods,
        new_modules_discovered,
    })
}

fn record_other_item(mod_api: &mut KernelModuleApi, name: String, vis: &Visibility, kind: &str) {
    if is_reserved_contract_name(&name) {
        mod_api.shadowed_reserved_names.insert(name.clone());
    }
    if is_unrestricted_pub(vis) {
        mod_api.other_items.insert(name, kind.into());
    } else {
        mod_api.private_names.insert(name);
    }
}

fn is_canonical_std_reserved_import(edge: &KernelUseEdge, orig: &str, exported_as: &str) -> bool {
    if orig != exported_as || edge.leading_crate || edge.leading_self || edge.super_count > 0 {
        return false;
    }
    let segs: Vec<&str> = edge.path_segments.iter().map(String::as_str).collect();
    matches!(
        (segs.as_slice(), orig),
        (["core" | "std", "marker"], "Send" | "Sync" | "Sized")
            | (["core" | "std", "fmt"], "Debug")
            | (["core" | "std"], "fmt" | "marker")
    )
}

fn is_blanket_for_type_param(imp: &syn::ItemImpl) -> bool {
    let type_params: BTreeSet<String> = imp
        .generics
        .params
        .iter()
        .filter_map(|p| match p {
            GenericParam::Type(tp) => Some(tp.ident.unraw().to_string()),
            _ => None,
        })
        .collect();
    if type_params.is_empty() {
        return false;
    }
    let mut ty = imp.self_ty.as_ref();
    loop {
        match ty {
            Type::Paren(p) => ty = p.elem.as_ref(),
            Type::Group(g) => ty = g.elem.as_ref(),
            _ => break,
        }
    }
    match ty {
        Type::Path(tp)
            if tp.qself.is_none()
                && tp.path.leading_colon.is_none()
                && tp.path.segments.len() == 1
                && matches!(tp.path.segments[0].arguments, PathArguments::None) =>
        {
            type_params.contains(&tp.path.segments[0].ident.unraw().to_string())
        }
        _ => false,
    }
}

fn parent_dir_of(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir,
        None => CANONICAL_KERNEL_DIR,
    }
}

fn is_unrestricted_pub(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

fn attr_path_string(attr: &Attribute) -> String {
    attr.path()
        .segments
        .iter()
        .map(|s| s.ident.unraw().to_string())
        .collect::<Vec<_>>()
        .join("::")
}

/// Fail-closed attribute check: allows only non-conditional, non-rewriting built-in attributes.
/// Rejects `#[cfg(...)]`, `#[cfg_attr(...)]`, and any unknown/proc-macro attribute such as `#[async_trait]`.
fn find_unsupported_attr(
    attrs: &[Attribute],
    allow_derive_repr: bool,
    allow_path: bool,
) -> Option<String> {
    for attr in attrs {
        let name = attr_path_string(attr);
        let allowed = match name.as_str() {
            "doc" | "allow" | "warn" | "deny" | "forbid" | "expect" | "must_use" | "inline"
            | "cold" | "deprecated" | "track_caller" => true,
            "derive" | "repr" => allow_derive_repr,
            "path" => allow_path,
            _ => false,
        };
        if !allowed {
            return Some(format!("#[{name}]"));
        }
    }
    None
}

fn extract_literal_path_attr(attrs: &[Attribute]) -> std::result::Result<Option<String>, String> {
    let mut found: Option<String> = None;
    for attr in attrs {
        if attr_path_string(attr) == "path" {
            match &attr.meta {
                Meta::NameValue(nv) => {
                    if let Expr::Lit(lit) = &nv.value
                        && let Lit::Str(s) = &lit.lit
                    {
                        found = Some(s.value());
                    } else {
                        return Err("#[path = ...] must carry a string literal".into());
                    }
                }
                _ => return Err("malformed #[path] attribute".into()),
            }
        }
    }
    Ok(found)
}

fn extract_trait_api(t: &syn::ItemTrait) -> KernelTraitApi {
    let unsupported_attr = find_unsupported_attr(&t.attrs, false, false);
    let mut has_generics = !t.generics.params.is_empty();
    let mut supertraits = Vec::new();
    let mut has_unsupported_supertrait: Option<String> = None;

    for bound in &t.supertraits {
        classify_trait_bound(bound, &mut supertraits, &mut has_unsupported_supertrait);
    }

    if let Some(wc) = &t.generics.where_clause {
        for pred in &wc.predicates {
            match pred {
                WherePredicate::Type(pt)
                    if pt.lifetimes.is_none()
                        && matches!(normalize_type(&pt.bounded_ty), KernelType::SelfType) =>
                {
                    for bound in &pt.bounds {
                        classify_trait_bound(
                            bound,
                            &mut supertraits,
                            &mut has_unsupported_supertrait,
                        );
                    }
                }
                _ => has_generics = true,
            }
        }
    }

    let mut items = Vec::with_capacity(t.items.len());
    for item in &t.items {
        match item {
            TraitItem::Fn(f) => {
                let mut sig = extract_fn_sig(&f.sig, true, f.default.is_some());
                if sig.unsupported_attr.is_none() {
                    sig.unsupported_attr = find_unsupported_attr(&f.attrs, false, false);
                }
                items.push(KernelTraitItem::Fn(sig));
            }
            TraitItem::Type(ty) => {
                items.push(KernelTraitItem::AssocType {
                    name: ty.ident.unraw().to_string(),
                    has_default: ty.default.is_some(),
                    unsupported_attr: find_unsupported_attr(&ty.attrs, false, false),
                });
            }
            TraitItem::Const(c) => {
                items.push(KernelTraitItem::AssocConst {
                    name: c.ident.unraw().to_string(),
                    has_default: c.default.is_some(),
                    unsupported_attr: find_unsupported_attr(&c.attrs, false, false),
                });
            }
            TraitItem::Macro(m) => {
                let path = m
                    .mac
                    .path
                    .segments
                    .iter()
                    .map(|s| s.ident.unraw().to_string())
                    .collect::<Vec<_>>()
                    .join("::");
                items.push(KernelTraitItem::Unsupported(format!(
                    "macro invocation '{path}!'"
                )));
            }
            _ => {
                items.push(KernelTraitItem::Unsupported(
                    "unsupported trait item".to_string(),
                ));
            }
        }
    }

    KernelTraitApi {
        public: is_unrestricted_pub(&t.vis),
        is_unsafe: t.unsafety.is_some(),
        is_auto: t.modifiers.require_empty().is_err(),
        has_generics,
        supertraits,
        has_unsupported_supertrait,
        items,
        unsupported_attr,
    }
}

fn classify_trait_bound(
    bound: &TypeParamBound,
    supertraits: &mut Vec<String>,
    unsupported: &mut Option<String>,
) {
    match bound {
        TypeParamBound::Lifetime(lt) => {
            let name = format!("'{}", lt.ident.unraw());
            if name == "'static" {
                supertraits.push(name);
            } else if unsupported.is_none() {
                *unsupported = Some(name);
            }
        }
        TypeParamBound::Trait(tb) => {
            if tb.lifetimes.is_some() || tb.maybe.is_some() || tb.modifiers.require_empty().is_err()
            {
                if unsupported.is_none() {
                    *unsupported = Some("modified or higher-ranked trait bound".into());
                }
                return;
            }
            let Some(path) = normalize_simple_path(&tb.path) else {
                if unsupported.is_none() {
                    *unsupported = Some("generic trait supertrait bound".into());
                }
                return;
            };
            let joined = path.segments.join("::");
            let allowed = matches!(
                joined.as_str(),
                "Send"
                    | "Sync"
                    | "Debug"
                    | "fmt::Debug"
                    | "core::fmt::Debug"
                    | "std::fmt::Debug"
                    | "core::marker::Send"
                    | "std::marker::Send"
                    | "core::marker::Sync"
                    | "std::marker::Sync"
            );
            if allowed {
                supertraits.push(joined);
            } else if unsupported.is_none() {
                *unsupported = Some(joined);
            }
        }
        _ => {
            if unsupported.is_none() {
                *unsupported = Some("unsupported supertrait bound".into());
            }
        }
    }
}

fn extract_inherent_impl(imp: &syn::ItemImpl) -> Option<KernelInherentImpl> {
    let Type::Path(tp) = imp.self_ty.as_ref() else {
        return None;
    };
    if tp.qself.is_some() {
        return None;
    }
    let target_path = normalize_simple_path(&tp.path)?;
    let has_generics = has_any_generics(&imp.generics);
    let unsupported_attr = find_unsupported_attr(&imp.attrs, false, false);
    let mut methods = Vec::new();
    for item in &imp.items {
        if let ImplItem::Fn(f) = item {
            let mut sig = extract_fn_sig(&f.sig, is_unrestricted_pub(&f.vis), true);
            if sig.unsupported_attr.is_none() {
                sig.unsupported_attr = find_unsupported_attr(&f.attrs, false, false);
            }
            methods.push(sig);
        }
    }
    Some(KernelInherentImpl {
        target_path,
        is_unsafe: imp.unsafety.is_some(),
        has_generics,
        unsupported_attr,
        methods,
    })
}

fn has_any_generics(generics: &Generics) -> bool {
    generics.params.iter().any(|p| {
        matches!(
            p,
            GenericParam::Type(_) | GenericParam::Const(_) | GenericParam::Lifetime(_)
        )
    }) || generics
        .where_clause
        .as_ref()
        .is_some_and(|w| !w.predicates.is_empty())
}

fn has_type_or_const_generics(generics: &Generics) -> bool {
    generics
        .params
        .iter()
        .any(|p| matches!(p, GenericParam::Type(_) | GenericParam::Const(_)))
}

fn has_where_self_sized(generics: &Generics) -> bool {
    let Some(wc) = &generics.where_clause else {
        return false;
    };
    wc.predicates.iter().any(|pred| {
        let WherePredicate::Type(pt) = pred else {
            return false;
        };
        if pt.lifetimes.is_some() || !matches!(normalize_type(&pt.bounded_ty), KernelType::SelfType)
        {
            return false;
        }
        pt.bounds.iter().any(|b| {
            let TypeParamBound::Trait(tb) = b else {
                return false;
            };
            if tb.lifetimes.is_some() || tb.maybe.is_some() || tb.modifiers.require_empty().is_err()
            {
                return false;
            }
            normalize_simple_path(&tb.path).is_some_and(|p| {
                matches!(
                    p.segments.join("::").as_str(),
                    "Sized" | "core::marker::Sized" | "std::marker::Sized"
                )
            })
        })
    })
}

struct NonDynSafeTypeFinder(bool);

impl<'ast> Visit<'ast> for NonDynSafeTypeFinder {
    fn visit_ident(&mut self, ident: &'ast syn::Ident) {
        if ident == "Self" {
            self.0 = true;
        }
    }

    fn visit_type_impl_trait(&mut self, _node: &'ast syn::TypeImplTrait) {
        self.0 = true;
    }
}

fn type_breaks_dyn_safety(ty: &Type) -> bool {
    let mut finder = NonDynSafeTypeFinder(false);
    finder.visit_type(ty);
    finder.0
}

fn generics_mention_self(generics: &Generics) -> bool {
    let mut finder = NonDynSafeTypeFinder(false);
    finder.visit_generics(generics);
    finder.0
}

fn extract_fn_sig(sig: &Signature, public: bool, has_body: bool) -> KernelFnSig {
    let mut receiver = KernelReceiver::None;
    let mut param_types = Vec::new();
    let mut arg_unsupported_attr: Option<String> = None;
    let where_self_sized = has_where_self_sized(&sig.generics);
    let mut mentions_self = !where_self_sized && generics_mention_self(&sig.generics);

    for (idx, arg) in sig.inputs.iter().enumerate() {
        match arg {
            FnArg::Receiver(r) => {
                if arg_unsupported_attr.is_none() {
                    arg_unsupported_attr = find_unsupported_attr(&r.attrs, false, false);
                }
                if idx != 0 {
                    receiver = KernelReceiver::Arbitrary;
                } else {
                    receiver = match &r.kind {
                        syn::ReceiverKind::Value => KernelReceiver::ValSelf,
                        syn::ReceiverKind::Reference(_, None, None) => KernelReceiver::RefSelf,
                        syn::ReceiverKind::Reference(_, Some(_), None) => {
                            KernelReceiver::RefSelfWithLifetime
                        }
                        syn::ReceiverKind::Reference(_, _, Some(_)) => KernelReceiver::MutRefSelf,
                        _ => KernelReceiver::Arbitrary,
                    };
                }
            }
            FnArg::Typed(pt) => {
                if arg_unsupported_attr.is_none() {
                    arg_unsupported_attr = find_unsupported_attr(&pt.attrs, false, false);
                }
                if type_breaks_dyn_safety(&pt.ty) {
                    mentions_self = true;
                }
                param_types.push(normalize_type(&pt.ty));
            }
        }
    }

    let return_type = match &sig.output {
        ReturnType::Default => KernelType::Unit,
        ReturnType::Type(_, ty) => {
            if type_breaks_dyn_safety(ty) {
                mentions_self = true;
            }
            normalize_type(ty)
        }
    };

    KernelFnSig {
        name: sig.ident.unraw().to_string(),
        public,
        is_async: sig.asyncness.is_some(),
        is_unsafe: !matches!(sig.safety, syn::Safety::Default),
        is_const: sig.constness.is_some(),
        has_abi: sig.abi.is_some(),
        is_variadic: sig.variadic.is_some(),
        has_generics: has_any_generics(&sig.generics),
        has_type_or_const_generics: has_type_or_const_generics(&sig.generics),
        has_where_self_sized: where_self_sized,
        mentions_self_type: mentions_self,
        receiver,
        param_types,
        return_type,
        has_body,
        unsupported_attr: arg_unsupported_attr,
    }
}

fn normalize_type(ty: &Type) -> KernelType {
    match ty {
        Type::Group(g) => normalize_type(&g.elem),
        Type::Paren(p) => normalize_type(&p.elem),
        Type::Tuple(t) if t.elems.is_empty() => KernelType::Unit,
        Type::Array(arr) => {
            let elem_is_u8 = matches!(
                arr.elem.as_ref(),
                Type::Path(tp) if tp.qself.is_none()
                    && tp.path.leading_colon.is_none()
                    && tp.path.segments.len() == 1
                    && tp.path.segments[0].ident.unraw() == "u8"
                    && matches!(tp.path.segments[0].arguments, PathArguments::None)
            );
            let len_is_16 = matches!(
                &arr.len,
                Expr::Lit(lit) if matches!(&lit.lit, Lit::Int(int) if int.base10_parse::<usize>().ok() == Some(16))
            );
            if elem_is_u8 && len_is_16 {
                KernelType::ByteArray16
            } else {
                KernelType::Unsupported("array type".into())
            }
        }
        Type::Path(tp) if tp.qself.is_none() => {
            let Some(path) = normalize_simple_path(&tp.path) else {
                return KernelType::Unsupported("generic or complex path type".into());
            };
            if !path.leading_colon && path.segments.len() == 1 {
                match path.segments[0].as_str() {
                    "i64" => return KernelType::I64,
                    "Self" => return KernelType::SelfType,
                    _ => {}
                }
            }
            KernelType::NamedPath(path)
        }
        _ => KernelType::Unsupported("non-path type".into()),
    }
}

fn normalize_simple_path(path: &syn::Path) -> Option<KernelPath> {
    let mut segments = Vec::with_capacity(path.segments.len());
    for seg in &path.segments {
        if !matches!(seg.arguments, PathArguments::None) {
            return None;
        }
        segments.push(seg.ident.unraw().to_string());
    }
    Some(KernelPath {
        leading_colon: path.leading_colon.is_some(),
        segments,
    })
}

fn flatten_use_tree(
    tree: &UseTree,
    leading_colon: bool,
    prefix: &mut Vec<String>,
    depth: usize,
    out: &mut Vec<KernelUseEdge>,
) -> std::result::Result<(), String> {
    if depth > MAX_USE_TREE_DEPTH {
        return Err(format!(
            "Rust use tree exceeds maximum nesting depth ({MAX_USE_TREE_DEPTH})"
        ));
    }
    match tree {
        UseTree::Path(p) => {
            prefix.push(p.ident.unraw().to_string());
            let res = flatten_use_tree(&p.tree, leading_colon, prefix, depth + 1, out);
            prefix.pop();
            res
        }
        UseTree::Group(g) => {
            for item in &g.items {
                flatten_use_tree(item, leading_colon, prefix, depth + 1, out)?;
            }
            Ok(())
        }
        UseTree::Glob(_) => {
            out.push(build_use_edge(leading_colon, prefix, KernelUseTarget::Glob));
            Ok(())
        }
        UseTree::Name(n) => {
            let name = n.ident.unraw().to_string();
            if name == "self" {
                if let Some((last, parent)) = prefix.split_last() {
                    out.push(build_use_edge(
                        leading_colon,
                        parent,
                        KernelUseTarget::Named {
                            orig: last.clone(),
                            exported_as: last.clone(),
                        },
                    ));
                }
            } else {
                out.push(build_use_edge(
                    leading_colon,
                    prefix,
                    KernelUseTarget::Named {
                        orig: name.clone(),
                        exported_as: name,
                    },
                ));
            }
            Ok(())
        }
        UseTree::Rename(r) => {
            let orig = r.ident.unraw().to_string();
            let alias = r.rename.unraw().to_string();
            if orig == "self" {
                if let Some((last, parent)) = prefix.split_last() {
                    out.push(build_use_edge(
                        leading_colon,
                        parent,
                        KernelUseTarget::Named {
                            orig: last.clone(),
                            exported_as: alias,
                        },
                    ));
                }
            } else {
                out.push(build_use_edge(
                    leading_colon,
                    prefix,
                    KernelUseTarget::Named {
                        orig,
                        exported_as: alias,
                    },
                ));
            }
            Ok(())
        }
    }
}

fn build_use_edge(
    leading_colon: bool,
    raw_prefix: &[String],
    target: KernelUseTarget,
) -> KernelUseEdge {
    let mut idx = 0usize;
    let mut leading_crate = false;
    let mut leading_self = false;
    let mut super_count = 0usize;

    if !leading_colon {
        if raw_prefix.get(idx).map(String::as_str) == Some("crate") {
            leading_crate = true;
            idx += 1;
        } else if raw_prefix.get(idx).map(String::as_str) == Some("self") {
            leading_self = true;
            idx += 1;
        } else {
            while raw_prefix.get(idx).map(String::as_str) == Some("super") {
                super_count += 1;
                idx += 1;
            }
        }
    }

    KernelUseEdge {
        leading_colon,
        leading_crate,
        super_count,
        leading_self,
        path_segments: raw_prefix[idx..].to_vec(),
        target,
    }
}

struct LoadedChildModule {
    file_path: String,
    next_child_dir: String,
    src: String,
}

fn load_child_module_file<F>(
    read_bounded: &mut F,
    visited_files: &BTreeSet<String>,
    current_child_dir: &str,
    child_name: &str,
    explicit_path: Option<&str>,
    max_bytes: usize,
) -> Result<std::result::Result<Option<LoadedChildModule>, String>>
where
    F: FnMut(&str, usize) -> Result<BoundedSourceRead>,
{
    let mut candidates: Vec<(String, String)> = Vec::new();
    if let Some(explicit) = explicit_path {
        let Some(joined) = normalize_joined_rel_path(current_child_dir, explicit) else {
            return Ok(Err(format!("invalid #[path = \"{explicit}\"]")));
        };
        if !joined.starts_with(&format!("{CANONICAL_KERNEL_DIR}/")) {
            return Ok(Err(format!(
                "#[path = \"{explicit}\"] escapes '{CANONICAL_KERNEL_DIR}'"
            )));
        }
        let next_dir = parent_dir_of(&joined).to_string();
        candidates.push((joined, next_dir));
    } else {
        let next_dir = format!("{current_child_dir}/{child_name}");
        candidates.push((
            format!("{current_child_dir}/{child_name}.rs"),
            next_dir.clone(),
        ));
        candidates.push((format!("{current_child_dir}/{child_name}/mod.rs"), next_dir));
    }

    for (candidate, next_dir) in candidates {
        // Refuse duplicate module file references (e.g. two `#[path = "time.rs"]` modules)
        // BEFORE reading the same source file twice!
        if visited_files.contains(&candidate) {
            return Ok(Err(format!(
                "duplicate module source file '{candidate}' referenced by multiple modules (outside the supported verification subset)"
            )));
        }
        match read_bounded(&candidate, max_bytes)? {
            BoundedSourceRead::Missing => continue,
            BoundedSourceRead::TooLarge(len) => {
                return Ok(Err(format!(
                    "module '{candidate}' size {len} exceeds remaining inspection budget ({max_bytes} bytes)"
                )));
            }
            BoundedSourceRead::InvalidUtf8 => {
                return Ok(Err(format!("module '{candidate}' is not valid UTF-8")));
            }
            BoundedSourceRead::Ok(content) => {
                return Ok(Ok(Some(LoadedChildModule {
                    file_path: candidate,
                    next_child_dir: next_dir,
                    src: content,
                })));
            }
        }
    }
    Ok(Ok(None))
}

/// Iterative O(N) byte-length and delimiter-nesting pre-check executed BEFORE `syn::parse_file`
/// so deeply nested adversarial inputs fail closed cleanly within 128 KiB thread stacks.
fn check_source_bounds(src: &str) -> std::result::Result<(), String> {
    if src.len() > MAX_KERNEL_FILE_BYTES {
        return Err(format!(
            "source file size {} exceeds limit of {MAX_KERNEL_FILE_BYTES} bytes",
            src.len()
        ));
    }
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut delim_kinds = [0u8; MAX_DELIMITER_DEPTH];
    let mut angle_at_depth = [0usize; MAX_DELIMITER_DEPTH + 1];
    let mut total_angle_depth = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            let mut cdepth = 1usize;
            while i + 1 < bytes.len() && cdepth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    cdepth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    cdepth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if cdepth > 0 {
                return Err("unterminated block comment".into());
            }
            continue;
        }
        if let Some(end) = try_skip_raw_string(bytes, i) {
            i = end;
            continue;
        }
        if (b == b'b' || b == b'c') && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            i = skip_quoted(bytes, i + 1, b'"')?;
            continue;
        }
        if b == b'"' {
            i = skip_quoted(bytes, i, b'"')?;
            continue;
        }
        if b == b'b' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
            i = skip_quoted(bytes, i + 1, b'\'')?;
            continue;
        }
        if b == b'\''
            && let Some(end) = try_skip_char_literal(src, i)
        {
            i = end;
            continue;
        }
        // Skip two-char arrow/comparison tokens so they do not perturb angle-bracket nesting.
        // For `<<`: only skip as an unambiguous arithmetic left-shift when followed (after optional
        // ASCII spaces) by a digit `0..=9` (a Rust qualified type `<Type as Trait>` can never start
        // with a digit, so `Result<<u8 as Word>::Out, ...>` still counts both `<` brackets).
        if i + 1 < bytes.len()
            && matches!(
                (b, bytes[i + 1]),
                (b'-', b'>') | (b'=', b'>') | (b'<', b'=') | (b'>', b'=')
            )
        {
            i += 2;
            continue;
        }
        if b == b'<' && i + 1 < bytes.len() && bytes[i + 1] == b'<' {
            let mut look = i + 2;
            while look < bytes.len() && matches!(bytes[look], b' ' | b'\t') {
                look += 1;
            }
            if look < bytes.len() && bytes[look].is_ascii_digit() {
                i += 2;
                continue;
            }
        }

        match b {
            b'(' | b'[' | b'{' => {
                if depth >= MAX_DELIMITER_DEPTH {
                    return Err(format!(
                        "Rust source exceeds maximum delimiter nesting depth ({MAX_DELIMITER_DEPTH})"
                    ));
                }
                delim_kinds[depth] = b;
                depth += 1;
                angle_at_depth[depth] = 0;
            }
            b')' | b']' | b'}' => {
                if depth > 0 {
                    total_angle_depth = total_angle_depth.saturating_sub(angle_at_depth[depth]);
                    angle_at_depth[depth] = 0;
                    depth -= 1;
                }
            }
            b';' => {
                // Only statement terminators at top level or directly inside `{ ... }` reset the
                // current frame's angle counter; `;` inside `[u8; 1]` or `(...)` MUST preserve
                // outer generic angle nesting!
                if depth == 0 || delim_kinds[depth - 1] == b'{' {
                    total_angle_depth = total_angle_depth.saturating_sub(angle_at_depth[depth]);
                    angle_at_depth[depth] = 0;
                }
            }
            b'<' => {
                angle_at_depth[depth] += 1;
                total_angle_depth += 1;
                if total_angle_depth > MAX_ANGLE_DEPTH {
                    return Err(format!(
                        "Rust source exceeds maximum generic angle nesting depth ({MAX_ANGLE_DEPTH})"
                    ));
                }
            }
            b'>' if angle_at_depth[depth] > 0 => {
                angle_at_depth[depth] -= 1;
                total_angle_depth = total_angle_depth.saturating_sub(1);
            }
            _ => {}
        }
        i += 1;
    }
    Ok(())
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

fn skip_quoted(bytes: &[u8], open: usize, quote: u8) -> std::result::Result<usize, String> {
    let mut i = open + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            return Ok(i + 1);
        }
        i += 1;
    }
    Err("unterminated literal".into())
}

fn try_skip_char_literal(src: &str, open: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let next = open + 1;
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

#[cfg(test)]
mod tests {
    use super::*;
    use blocks_application::kernel::{RequiredKernelPort, verify_kernel_api};

    #[test]
    fn small_stack_thread_enforces_pre_retention_bounds_and_succeeds_full_syn_parse_traverse_drop()
    {
        let handle = std::thread::Builder::new()
            .name("small-stack-syn-full".into())
            .stack_size(128 * 1024)
            .spawn(|| {
                // 1. Rejection bounds: depth 65/256, single file > 512 KiB, module count > 64,
                //    and cumulative total bytes > 2 MiB rejected BEFORE retaining child sources.
                let over_limit = format!(
                    "{}{}",
                    "{".repeat(MAX_DELIMITER_DEPTH + 1),
                    "}".repeat(MAX_DELIMITER_DEPTH + 1)
                );
                assert!(
                    check_source_bounds(&over_limit)
                        .unwrap_err()
                        .contains("delimiter nesting depth")
                );

                let deep = format!("fn f() {}{}", "{".repeat(256), "}".repeat(256));
                let res = extract_canonical_kernel_api(
                    |p, _| {
                        Ok(if p == "contracts/crates/shared/kernel/domain/src/lib.rs" {
                            BoundedSourceRead::Ok(deep.clone())
                        } else {
                            BoundedSourceRead::Missing
                        })
                    },
                    "contracts/crates/shared/kernel/domain/src/lib.rs",
                )
                .unwrap();
                assert!(res.unwrap_err().contains("delimiter nesting depth"));

                // Module cap checked BEFORE calling read_bounded on ANY excess child file.
                let many_mods: String = (0..=MAX_KERNEL_MODULES)
                    .map(|idx| format!("mod m{idx};\n"))
                    .collect();
                let mut reads = 0usize;
                let mod_cap_res = extract_canonical_kernel_api(
                    |p, _| {
                        reads += 1;
                        Ok(if p == "contracts/crates/shared/kernel/domain/src/lib.rs" {
                            BoundedSourceRead::Ok(many_mods.clone())
                        } else {
                            BoundedSourceRead::Ok(String::new())
                        })
                    },
                    "contracts/crates/shared/kernel/domain/src/lib.rs",
                )
                .unwrap();
                assert!(mod_cap_res.unwrap_err().contains("exceeds inspection cap"));
                assert_eq!(reads, 1, "must refuse > 64 modules before reading children");

                // Cumulative total-bytes cap (> 2 MiB) enforced BEFORE reading/retaining excess file.
                let mut total_reads = 0usize;
                let five_mods = "mod a;\nmod b;\nmod c;\nmod d;\nmod e;\n";
                let filler_500k = format!("// {}\n", "x".repeat(500 * 1024));
                let total_cap_res = extract_canonical_kernel_api(
                    |p, max_bytes| {
                        total_reads += 1;
                        if p == "contracts/crates/shared/kernel/domain/src/lib.rs" {
                            return Ok(BoundedSourceRead::Ok(five_mods.to_string()));
                        }
                        if filler_500k.len() > max_bytes {
                            return Ok(BoundedSourceRead::TooLarge(filler_500k.len() as u64));
                        }
                        Ok(BoundedSourceRead::Ok(filler_500k.clone()))
                    },
                    "contracts/crates/shared/kernel/domain/src/lib.rs",
                )
                .unwrap();
                assert!(
                    total_cap_res
                        .unwrap_err()
                        .contains("exceeds remaining inspection budget")
                );
                assert_eq!(
                    total_reads, 6,
                    "5th 500 KiB child must be rejected by pre-read budget check before retaining bytes"
                );

                // Deep generic angle nesting (> MAX_ANGLE_DEPTH) rejected BEFORE syn::parse_file,
                // INCLUDING when `[u8; 1]` contains `;` inside nested brackets!
                let deep_angles = format!(
                    "type T = {}u8{};",
                    "Option<".repeat(MAX_ANGLE_DEPTH + 1),
                    ">".repeat(MAX_ANGLE_DEPTH + 1)
                );
                assert!(
                    check_source_bounds(&deep_angles)
                        .unwrap_err()
                        .contains("generic angle nesting depth")
                );
                let deep_result_arrays = format!(
                    "type T = {}u8{};",
                    "Result<[u8; 1], ".repeat(MAX_ANGLE_DEPTH + 1),
                    ">".repeat(MAX_ANGLE_DEPTH + 1)
                );
                assert!(
                    check_source_bounds(&deep_result_arrays)
                        .unwrap_err()
                        .contains("generic angle nesting depth")
                );

                let deep_qualified_angles = format!(
                    "type T = {}u8{};",
                    "Result<<u8 as Word>::Out, ".repeat(MAX_ANGLE_DEPTH + 1),
                    ">".repeat(MAX_ANGLE_DEPTH + 1)
                );
                assert!(
                    check_source_bounds(&deep_qualified_angles)
                        .unwrap_err()
                        .contains("generic angle nesting depth")
                );

                // Clear arithmetic shifts `1u64 << 0 | ... | 1u64 << 24` must NOT trip angle depth!
                let shift_mask: String = (0..=24)
                    .map(|bit| format!("(1u64 << {bit})"))
                    .collect::<Vec<_>>()
                    .join(" | ");
                let shift_const = format!("pub const MASK: u64 = {shift_mask};");
                assert!(check_source_bounds(&shift_const).is_ok());

                // Duplicate `#[path = "time.rs"]` modules rejected BEFORE reading the file twice!
                let mut dup_reads = 0usize;
                let dup_res = extract_canonical_kernel_api(
                    |p, _| {
                        dup_reads += 1;
                        Ok(match p {
                            "contracts/crates/shared/kernel/domain/src/lib.rs" => {
                                BoundedSourceRead::Ok(
                                    "#[path = \"time.rs\"] mod primary;\n#[path = \"time.rs\"] mod alternate;\n"
                                        .to_string(),
                                )
                            }
                            "contracts/crates/shared/kernel/domain/src/time.rs" => {
                                BoundedSourceRead::Ok("pub struct Timestamp(i64);".to_string())
                            }
                            _ => BoundedSourceRead::Missing,
                        })
                    },
                    "contracts/crates/shared/kernel/domain/src/lib.rs",
                )
                .unwrap();
                assert!(
                    dup_res
                        .unwrap_err()
                        .contains("duplicate module source file")
                );
                assert_eq!(
                    dup_reads, 2,
                    "duplicate #[path] must fail BEFORE reading time.rs a second time"
                );

                // 2. Successful full `syn` parsing (including exact MAX_DELIMITER_DEPTH nested
                //    blocks and MAX_ANGLE_DEPTH nested generics), nested-module + nested-use
                //    traversal, exact verification, AND drop called from a 128 KiB caller stack!
                let at_limit_blocks = format!(
                    "fn deep_valid() {{ {} {} }}",
                    "{".repeat(MAX_DELIMITER_DEPTH - 1),
                    "}".repeat(MAX_DELIMITER_DEPTH - 1)
                );
                let at_limit_angles = format!(
                    "type AtLimitAngles = {}u8{};",
                    "Option<".repeat(MAX_ANGLE_DEPTH),
                    ">".repeat(MAX_ANGLE_DEPTH)
                );
                let lib_src = format!(
                    r#"
{at_limit_blocks}
{at_limit_angles}
mod outer {{
    pub mod time {{
        pub struct Timestamp(i64);
        impl Timestamp {{
            pub const fn from_unix_millis(m: i64) -> Self {{ Self(m) }}
            pub const fn as_unix_millis(&self) -> i64 {{ self.0 }}
        }}
        pub trait Clock: Send + Sync {{
            fn now(&self) -> Timestamp;
            fn default_millis(&self) -> i64 {{ self.now().as_unix_millis() }}
            fn observe<T>(&self, _v: T) where Self: Sized {{}}
        }}
    }}
    pub mod ports;
}}
pub use crate::outer::{{time::{{Clock, Timestamp}}, ports::IdFactory}};
"#
                );
                let mut files: BTreeMap<&str, String> = BTreeMap::new();
                files.insert("contracts/crates/shared/kernel/domain/src/lib.rs", lib_src);
                files.insert(
                    "contracts/crates/shared/kernel/domain/src/outer/ports.rs",
                    r#"
pub trait IdFactory: Send + Sync {
    fn new_id(&self) -> [u8; 16];
    fn helper<T>(&self, _v: T) where Self: Sized {}
    fn nested_type_shape(&self) -> Option<Result<([u8; 4], (i64, u32)), ()>> { None }
}
"#
                    .to_string(),
                );
                let api = extract_canonical_kernel_api(
                    |p, max_bytes| {
                        Ok(match files.get(p) {
                            Some(src) if src.len() > max_bytes => {
                                BoundedSourceRead::TooLarge(src.len() as u64)
                            }
                            Some(src) => BoundedSourceRead::Ok(src.clone()),
                            None => BoundedSourceRead::Missing,
                        })
                    },
                    "contracts/crates/shared/kernel/domain/src/lib.rs",
                )
                .unwrap()
                .expect("accepted nested modules at MAX_DELIMITER_DEPTH must parse cleanly on 128 KiB caller stack");

                assert!(verify_kernel_api(&api, RequiredKernelPort::Clock, "rust-clock").is_ok());
                assert!(
                    verify_kernel_api(&api, RequiredKernelPort::IdFactory, "rust-identity").is_ok()
                );
                drop(api);
            })
            .expect("spawn small-stack thread");
        handle
            .join()
            .expect("small-stack full parse/traverse/verify/drop test passed");
    }
}
