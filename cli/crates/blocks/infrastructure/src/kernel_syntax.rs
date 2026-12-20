//! Bounded `shared-syntax-infrastructure` (`syn`) Rust AST extractor for canonical
//! `contracts/crates/shared/kernel/domain` port inspection.
//!
//! Never executes macros, build scripts, or consumer project code. Enforces explicit file count,
//! byte size, iterative pre-parse delimiter nesting, and use-tree nesting limits before invoking
//! `syn::parse_file` so adversarial or deeply nested inputs fail closed within small thread stacks.

use blocks_application::kernel::{CANONICAL_KERNEL_DIR, normalize_joined_rel_path};
use blocks_application::ports::{
    KernelCrateApi, KernelFnSig, KernelInherentImpl, KernelModuleApi, KernelPath, KernelReceiver,
    KernelStructApi, KernelTraitApi, KernelTraitItem, KernelType, KernelUseEdge, KernelUseTarget,
};
use shared_kernel_domain::error::Result;
use shared_syntax_infrastructure::syn::{
    self, Attribute, Expr, FnArg, GenericParam, Generics, ImplItem, Item, Lit, Meta, PathArguments,
    ReturnType, Signature, TraitItem, Type, TypeParamBound, UseTree, Visibility, WherePredicate,
    ext::IdentExt,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Maximum Rust modules (files + inline `mod { ... }`) inspected in `shared-kernel-domain`
/// (units: modules; shipped default: 64 modules; safe bound keeping AST inspection bounded).
const MAX_KERNEL_MODULES: usize = 64;
/// Maximum byte length of any single inspected kernel Rust source file
/// (units: bytes; shipped default: 524_288 bytes = 512 KiB; safe bound against unbounded reads).
const MAX_KERNEL_FILE_BYTES: usize = 512 * 1024;
/// Maximum nested `()`, `[]`, `{}` delimiter depth accepted before invoking `syn::parse_file`
/// (units: nesting levels; shipped default: 64 levels; safe bound keeping parsing within 128 KiB stacks).
const MAX_DELIMITER_DEPTH: usize = 64;
/// Maximum recursion depth when flattening nested `use a::{b::{c}};` trees
/// (units: nesting levels; shipped default: 16 levels; safe bound against deep use trees).
const MAX_USE_TREE_DEPTH: usize = 16;

/// Extracts the normalized unconditional Rust API surface of `shared-kernel-domain` starting at
/// `root_file` using `shared-syntax-infrastructure` (`syn`).
pub fn extract_canonical_kernel_api<F>(
    mut read_file: F,
    root_file: &str,
) -> Result<std::result::Result<KernelCrateApi, String>>
where
    F: FnMut(&str) -> Result<Option<String>>,
{
    let Some(root_src) = read_file(root_file)? else {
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
            items: Vec<Item>,
        },
    }

    let mut queue: VecDeque<QueueEntry> = VecDeque::new();
    queue.push_back(QueueEntry::File {
        mod_path: Vec::new(),
        file_path: root_file.to_string(),
        src: root_src,
    });

    let mut modules: BTreeMap<Vec<String>, KernelModuleApi> = BTreeMap::new();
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

        let (mod_path, current_file, items) = match entry {
            QueueEntry::File {
                mod_path,
                file_path,
                src,
            } => {
                if let Err(err) = check_source_bounds(&src) {
                    return Ok(Err(format!("{file_path}: {err}")));
                }
                let parsed_file = match syn::parse_file(&src) {
                    Ok(f) => f,
                    Err(err) => return Ok(Err(format!("{file_path}: Rust parse error: {err}"))),
                };
                // Reject file-level conditional `#![cfg(...)]` or macro attributes fail-closed.
                if let Some(attr) = find_unsupported_attr(&parsed_file.attrs, false, false) {
                    return Ok(Err(format!(
                        "{file_path}: unsupported crate/module inner attribute '{attr}'"
                    )));
                }
                (mod_path, file_path, parsed_file.items)
            }
            QueueEntry::Inline {
                mod_path,
                base_file_path,
                items,
            } => (mod_path, base_file_path, items),
        };

        let mut mod_api = KernelModuleApi::default();

        for item in items {
            match item {
                Item::Mod(m) => {
                    let allow_path = m.content.is_none();
                    if find_unsupported_attr(&m.attrs, false, allow_path).is_some() {
                        // Conditional (`#[cfg(...)]`, `#[cfg_attr(...)]`) or macro-rewritten
                        // modules are NOT unconditional exports and are skipped fail-closed.
                        continue;
                    }
                    let child_name = m.ident.unraw().to_string();
                    let mut child_mod_path = mod_path.clone();
                    child_mod_path.push(child_name.clone());

                    if let Some((_, inline_items)) = m.content {
                        queue.push_back(QueueEntry::Inline {
                            mod_path: child_mod_path,
                            base_file_path: current_file.clone(),
                            items: inline_items,
                        });
                    } else {
                        let explicit_path = match extract_literal_path_attr(&m.attrs) {
                            Ok(p) => p,
                            Err(err) => return Ok(Err(format!("{current_file}: {err}"))),
                        };
                        if let Some((resolved_file, child_src)) = load_child_module_file(
                            &mut read_file,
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
                }
                Item::Use(u) => {
                    if find_unsupported_attr(&u.attrs, false, false).is_some() {
                        // Conditional or macro-rewritten `use` / `pub use` is never treated as an
                        // unconditional export or type binding.
                        continue;
                    }
                    let mut edges = Vec::new();
                    if let Err(err) = flatten_use_tree(
                        &u.tree,
                        u.leading_colon.is_some(),
                        &mut Vec::new(),
                        0,
                        &mut edges,
                    ) {
                        return Ok(Err(format!("{current_file}: {err}")));
                    }
                    if is_unrestricted_pub(&u.vis) {
                        mod_api.pub_uses.extend(edges);
                    } else {
                        mod_api.local_uses.extend(edges);
                    }
                }
                Item::Trait(t) => {
                    let name = t.ident.unraw().to_string();
                    let trait_api = extract_trait_api(&t);
                    mod_api.traits.insert(name, trait_api);
                }
                Item::Struct(s) => {
                    let name = s.ident.unraw().to_string();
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
                    if imp.trait_.is_some() {
                        continue;
                    }
                    if let Some(inherent) = extract_inherent_impl(&imp) {
                        mod_api.inherent_impls.push(inherent);
                    }
                }
                Item::Enum(e) if is_unrestricted_pub(&e.vis) => {
                    mod_api
                        .other_items
                        .insert(e.ident.unraw().to_string(), "enum".into());
                }
                Item::Type(ty) if is_unrestricted_pub(&ty.vis) => {
                    mod_api
                        .other_items
                        .insert(ty.ident.unraw().to_string(), "type alias".into());
                }
                Item::Fn(f) if is_unrestricted_pub(&f.vis) => {
                    mod_api
                        .other_items
                        .insert(f.sig.ident.unraw().to_string(), "fn".into());
                }
                Item::Const(c) if is_unrestricted_pub(&c.vis) => {
                    mod_api
                        .other_items
                        .insert(c.ident.unraw().to_string(), "const".into());
                }
                Item::Static(s) if is_unrestricted_pub(&s.vis) => {
                    mod_api
                        .other_items
                        .insert(s.ident.unraw().to_string(), "static".into());
                }
                Item::Union(u) if is_unrestricted_pub(&u.vis) => {
                    mod_api
                        .other_items
                        .insert(u.ident.unraw().to_string(), "union".into());
                }
                _ => {}
            }
        }

        modules.insert(mod_path, mod_api);
    }

    Ok(Ok(KernelCrateApi { modules }))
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

fn extract_fn_sig(sig: &Signature, public: bool, has_body: bool) -> KernelFnSig {
    let mut receiver = KernelReceiver::None;
    let mut param_types = Vec::new();
    let mut arg_unsupported_attr: Option<String> = None;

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
                param_types.push(normalize_type(&pt.ty));
            }
        }
    }

    let return_type = match &sig.output {
        ReturnType::Default => KernelType::Unit,
        ReturnType::Type(_, ty) => normalize_type(ty),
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
            if name != "self" {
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

fn load_child_module_file<F>(
    read_file: &mut F,
    current_file: &str,
    child_name: &str,
    explicit_path: Option<&str>,
) -> Result<Option<(String, String)>>
where
    F: FnMut(&str) -> Result<Option<String>>,
{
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
        if let Some(content) = read_file(&candidate)? {
            return Ok(Some((candidate, content)));
        }
    }
    Ok(None)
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

    while i < bytes.len() {
        let b = bytes[i];
        // Line comment
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Nested block comment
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
        // Raw string literal
        if let Some(end) = try_skip_raw_string(bytes, i) {
            i = end;
            continue;
        }
        // Byte/C string or normal string
        if (b == b'b' || b == b'c') && i + 1 < bytes.len() && bytes[i + 1] == b'"' {
            i = skip_quoted(bytes, i + 1, b'"')?;
            continue;
        }
        if b == b'"' {
            i = skip_quoted(bytes, i, b'"')?;
            continue;
        }
        // Byte char literal or char literal (leaving lifetimes `'a` untouched)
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

        match b {
            b'(' | b'[' | b'{' => {
                depth += 1;
                if depth > MAX_DELIMITER_DEPTH {
                    return Err(format!(
                        "Rust source exceeds maximum delimiter nesting depth ({MAX_DELIMITER_DEPTH})"
                    ));
                }
            }
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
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

    #[test]
    fn pre_parse_bounds_enforce_depth_and_size_caps_on_small_thread_stack() {
        let handle = std::thread::Builder::new()
            .name("small-stack-syn-bounds".into())
            .stack_size(128 * 1024)
            .spawn(|| {
                let at_limit = format!(
                    "{}{}",
                    "{".repeat(MAX_DELIMITER_DEPTH),
                    "}".repeat(MAX_DELIMITER_DEPTH)
                );
                assert!(check_source_bounds(&at_limit).is_ok());

                let over_limit = format!(
                    "{}{}",
                    "{".repeat(MAX_DELIMITER_DEPTH + 1),
                    "}".repeat(MAX_DELIMITER_DEPTH + 1)
                );
                let err = check_source_bounds(&over_limit).unwrap_err();
                assert!(err.contains("delimiter nesting depth"), "{err}");

                let deep = format!("fn f() {}{}", "{".repeat(256), "}".repeat(256));
                let res = extract_canonical_kernel_api(
                    |p| {
                        Ok((p == "contracts/crates/shared/kernel/domain/src/lib.rs")
                            .then(|| deep.clone()))
                    },
                    "contracts/crates/shared/kernel/domain/src/lib.rs",
                )
                .unwrap();
                assert!(res.unwrap_err().contains("delimiter nesting depth"));

                let oversized = " ".repeat(MAX_KERNEL_FILE_BYTES + 1);
                assert!(
                    check_source_bounds(&oversized)
                        .unwrap_err()
                        .contains("exceeds limit")
                );
            })
            .expect("spawn small-stack thread");
        handle.join().expect("small-stack syn bounds test passed");
    }
}
