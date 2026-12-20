//! Literal Rust source references. Keep includes relative to the file and
//! module paths relative to their containing module. Never expand a macro.
use std::path::{Path, PathBuf};
use syn::{
    Expr, ItemMod, Lit, LitStr, Meta, Token, ext::IdentExt, parse::ParseStream,
    punctuated::Punctuated, visit::Visit,
};

fn named(path: &syn::Path, name: &str) -> bool {
    path.get_ident().is_some_and(|id| id.unraw() == name)
}

fn module_paths(meta: &Meta, depth: usize, paths: &mut Vec<(usize, String)>) -> syn::Result<()> {
    match meta {
        Meta::NameValue(pair) if named(&pair.path, "path") => {
            if let Expr::Lit(value) = &pair.value
                && let Lit::Str(path) = &value.lit
            {
                paths.push((path.span().start().line, path.value()));
            }
        }
        Meta::List(list) if named(&list.path, "cfg_attr") => {
            if depth >= 64 {
                return Err(syn::Error::new(
                    list.path.segments[0].ident.span(),
                    "cfg_attr nesting exceeds 64",
                ));
            }
            // Read all platforms. The predicate may itself be a literal or a
            // nested expression. Its internal commas belong to token groups.
            list.parse_args_with(|input: ParseStream| {
                while !input.is_empty() && !input.peek(Token![,]) {
                    input.parse::<proc_macro2::TokenTree>()?;
                }
                if !input.is_empty() {
                    input.parse::<Token![,]>()?;
                    for attr in Punctuated::<Meta, Token![,]>::parse_terminated(input)? {
                        module_paths(&attr, depth + 1, paths)?;
                    }
                }
                Ok(())
            })?;
        }
        _ => {}
    }
    Ok(())
}

struct Sources<'a> {
    file: &'a Path,
    paths: Vec<(usize, String)>,
    base: Option<PathBuf>,
    error: Option<syn::Error>,
}

impl Visit<'_> for Sources<'_> {
    fn visit_item_mod(&mut self, module: &ItemMod) {
        let mut paths = Vec::new();
        for attr in &module.attrs {
            if let Err(e) = module_paths(&attr.meta, 0, &mut paths) {
                self.error = Some(e);
                return;
            }
        }
        let Some((_, items)) = &module.content else {
            if let Some(base) = &self.base {
                for (line, path) in paths {
                    let dest = base.join(path);
                    self.paths.push((line, dest.to_string_lossy().into_owned()));
                }
            }
            return;
        };
        // An inline module changes the base for its children. A conditional
        // override has no single base. Still read file-relative include! calls.
        let child = self.base.as_ref().and_then(|base| {
            if paths.is_empty() {
                // In foo.rs a conventional child starts at foo/<child>.
                // Entry points and mod.rs already own the parent directory.
                let mut child = base.clone();
                if base.as_os_str().is_empty()
                    && let Some(stem) = self.file.file_stem()
                    && !matches!(stem.to_str(), Some("lib" | "main" | "build" | "mod"))
                    && !self
                        .file
                        .parent()
                        .is_some_and(|dir| dir.ends_with("src/bin"))
                {
                    child.push(stem);
                }
                child.push(module.ident.unraw().to_string());
                Some(child)
            } else if paths.len() == 1 && module.attrs.iter().any(|a| named(a.path(), "path")) {
                Some(base.join(&paths[0].1))
            } else {
                None
            }
        });
        let previous = std::mem::replace(&mut self.base, child);
        for item in items {
            self.visit_item(item);
        }
        self.base = previous;
    }

    fn visit_macro(&mut self, call: &syn::Macro) {
        let segments = &call.path.segments;
        let builtin = named(&call.path, "include")
            || segments.len() == 2
                && (segments[0].ident.unraw() == "std" || segments[0].ident.unraw() == "core")
                && segments[1].ident.unraw() == "include";
        if builtin
            && let Ok(args) =
                call.parse_body_with(Punctuated::<LitStr, Token![,]>::parse_terminated)
            && args.len() == 1
        {
            self.paths
                .push((args[0].span().start().line, args[0].value()));
        }
    }
}

/// A negative result also lets a repository reader drop the source buffer
/// when no other checks need its contents.
pub fn may_reference_source(source: &str) -> bool {
    // Avoid parsing unrelated Rust, including include_str! and include_bytes!.
    // A comment can occur between the name and its punctuation.
    let candidate = |name: &str, mark: char| {
        source
            .split(name)
            .skip(1)
            .any(|tail| tail.trim_start().starts_with([mark, '/']))
    };
    candidate("include", '!')
        || source.contains('#') && source.contains("mod") && candidate("path", '=')
}

pub fn source_paths(file: &Path, source: &str) -> syn::Result<Vec<(usize, String)>> {
    if !may_reference_source(source) {
        return Ok(Vec::new());
    }
    let mut reader = Sources {
        file,
        paths: Vec::new(),
        base: Some(PathBuf::new()),
        error: None,
    };
    match syn::parse_file(source) {
        Ok(tree) => reader.visit_file(&tree),
        // A file included in an expression position can be one expression.
        Err(error) => {
            let expression = syn::parse_str::<Expr>(source).map_err(|_| error)?;
            reader.visit_expr(&expression);
        }
    }
    if let Some(error) = reader.error {
        return Err(error);
    }
    Ok(reader.paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_expressions_and_conditional_modules_keep_source_locations() {
        assert_eq!(
            source_paths(Path::new("expr.rs"), r#"Some(include!("value.rs"))"#).unwrap(),
            [(1, "value.rs".into())]
        );
        let source = r#"
            std::include!("defaults.rs");
            #[cfg_attr(unix, cfg_attr(feature = "local", path = "driver.rs"))]
            mod platform;
            #[path = "platform.rs"] mod device;
        "#;
        assert_eq!(
            source_paths(Path::new("lib.rs"), source).unwrap(),
            [
                (2, "defaults.rs".into()),
                (3, "driver.rs".into()),
                (5, "platform.rs".into())
            ]
        );
    }

    #[test]
    fn inline_paths_use_the_module_tree_while_includes_use_the_containing_file() {
        let source = r#"
            mod r#type {
                #[path="driver.rs"] mod device;
                include!("defaults.rs");
            }
        "#;
        for (file, expected) in [
            ("src/lib.rs", "type/driver.rs"),
            ("tools/mod.rs", "type/driver.rs"),
            ("src/bin/tools.rs", "type/driver.rs"),
            ("src/tools.rs", "tools/type/driver.rs"),
        ] {
            let paths = source_paths(Path::new(file), source).unwrap();
            assert_eq!(paths[0].0, 3);
            assert_eq!(Path::new(&paths[0].1), Path::new(expected));
            assert_eq!(paths[1], (4, "defaults.rs".into()));
        }
    }

    #[test]
    fn conditional_attribute_limits_report_the_module() {
        for depth in [64, 65] {
            let start = "cfg_attr(any(unix, windows), ".repeat(depth);
            let end = ")".repeat(depth);
            let source = format!(r#"#[{start}path="driver.rs"{end}] mod device;"#);
            let result = source_paths(Path::new("lib.rs"), &source);
            if depth == 64 {
                assert_eq!(result.unwrap(), [(1, "driver.rs".into())]);
            } else {
                assert!(result.unwrap_err().to_string().contains("nesting"));
            }
        }
    }
}
