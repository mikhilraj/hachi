//! Goose module imports, portable operations, C bindings and build sidecars.
mod lexer;
use boundaries_domain::{
    Finding, goose,
    native::{self, Unit},
};
use lexer::Token;
use std::collections::{BTreeMap, BTreeSet};

pub fn is_input(path: &str) -> bool {
    matches!(
        path.split_once('/'),
        Some(("goose-sdk" | "goose-runtime" | "goose-backend", _))
    ) && (path.ends_with(".goose") || path.ends_with(".build"))
        && !path.contains("/build/")
        && !path.contains("/out/")
}

fn library(path: &str) -> &str {
    let file = path.rsplit(['=', '/']).next().unwrap_or(path);
    let base = file.strip_prefix("lib").unwrap_or(file);
    let mut segments = base.split('.');
    let name = segments.next().unwrap_or(base);
    if segments.all(|part| {
        matches!(part, "dylib" | "so" | "dll") || part.bytes().all(|b| b.is_ascii_digit())
    }) {
        name
    } else {
        base
    }
}

fn sidecar(tokens: &[Token<'_>], mut check: impl FnMut(usize, &str)) {
    let mut links = false;
    for token in tokens {
        if token.code == ";" {
            links = false;
        }
        let key = token
            .code
            .rsplit_once('_')
            .filter(|(_, os)| matches!(*os, "linux" | "macos" | "windows"))
            .map_or(token.code, |p| p.0);
        if matches!(key, "c_libs" | "dylibs") {
            links = true;
        }
        if links && let Some(value) = token.literal.as_deref() {
            check(token.line, library(value));
        }
    }
}

// A root-level leaf can shadow a standard library module, for example a
// local os.goose with pure functions. It cannot introduce another import,
// host operation or native dependency into the importing layer.
fn local_leaf(target: &str, import: &str, source: &str, files: &BTreeMap<&str, &str>) -> bool {
    !import.contains('.')
        && !files.contains_key(format!("{target}/{import}.build").as_str())
        && !lexer::lex(source).iter().any(|token| {
            matches!(token.code, "import" | "extern")
                || goose::thread(token.code)
                || goose::host(token.code)
        })
}

fn foreign<'a>(
    tokens: &'a [Token<'a>],
    i: usize,
    target: &str,
    unit: Unit<'_>,
    mut report: impl FnMut(usize, String),
) -> usize {
    let mut check = |line, name: &str| {
        if let Some(reason) = goose::owner_problem(target, unit, name) {
            report(line, reason);
        }
    };
    let mut j = i + 1;
    let explicit = tokens.get(j).and_then(|t| t.literal.as_deref());
    if explicit.is_some() {
        j += 1;
    }
    let dynamic = if tokens.get(j).is_some_and(|t| t.code == "{") {
        let lib = library(explicit.unwrap_or(""));
        check(tokens[i].line, lib);
        j += 1;
        Some(lib)
    } else {
        None
    };
    let mut symbol = if dynamic.is_some() { None } else { explicit };
    let mut line = tokens[i].line;
    while let Some(t) = tokens.get(j) {
        match t.code {
            "}" => return j + 1,
            "fn" => {
                if dynamic.is_some() {
                    line = t.line;
                }
                if symbol.is_none() {
                    symbol = tokens.get(j + 1).map(|name| name.code);
                }
            }
            "=" => symbol = tokens.get(j + 1).and_then(|name| name.literal.as_deref()),
            ";" => {
                if let Some(binding) = symbol.take().and_then(|name| goose::binding(target, name))
                    && Some(binding) != dynamic
                {
                    check(line, binding);
                }
                if dynamic.is_none() {
                    return j + 1;
                }
            }
            _ => {}
        }
        j += 1;
    }
    j
}

pub fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<(&'a str, Finding)> {
    check_policy(files, false)
}

pub(crate) fn check_policy<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    current: bool,
) -> Vec<(&'a str, Finding)> {
    let files: BTreeMap<_, _> = files
        .into_iter()
        .filter(|(path, _)| is_input(path))
        .collect();
    let mut out = Vec::new();
    let mut os_targets = BTreeSet::new();
    let mut os_files = BTreeSet::new();
    let mut calls = Vec::new();
    for (&path, &source) in &files {
        let (target, rest) = path.split_once('/').unwrap();
        let unit = Unit::from_path(path);
        let layer = unit.layer;
        if layer.is_empty()
            && rest.contains('/')
            && !rest.starts_with("src/")
            && (!current || goose::support_file(rest))
        {
            continue;
        }
        let pure = goose::pure(target, layer);
        let portable = pure && target != "goose-backend";
        let mut report = |line, message: String| {
            out.push((
                path,
                Finding {
                    line,
                    message: format!("{message} (S-81..S-83)"),
                },
            ))
        };
        if let Some(entry) = rest.strip_suffix(".build") {
            if pure {
                report(
                    1,
                    format!("C-interop .build sidecar forbidden in pure Goose {target} {layer}"),
                );
            } else if !matches!(
                (target, entry),
                ("goose-sdk", "sdk") | ("goose-backend" | "goose-runtime", "main")
            ) {
                sidecar(&lexer::lex(source), |line, lib| {
                    if let Some(reason) = goose::owner_problem(target, unit, lib) {
                        report(line, reason);
                    }
                });
            }
            continue;
        }
        let tokens = lexer::lex(source);
        let mut i = 0;
        while let Some(token) = tokens.get(i) {
            let line = token.line;
            match token.code {
                "import" => {
                    let mut import = String::new();
                    i += 1;
                    while let Some(t) = tokens.get(i) {
                        if t.code == ";" {
                            break;
                        }
                        import.push_str(t.code);
                        i += 1;
                    }
                    if import == "os" && !files.contains_key(format!("{target}/os.goose").as_str())
                    {
                        os_targets.insert(target);
                        os_files.insert(path);
                        if portable {
                            report(
                                line,
                                format!("OS import forbidden in portable {target} {layer}"),
                            );
                        }
                    } else if !layer.is_empty()
                        && goose::composition(target, &import)
                        && files.contains_key(
                            format!("{target}/{}.goose", import.replace('.', "/")).as_str(),
                        )
                    {
                        report(
                            line,
                            format!(
                                "forbidden Goose import of composition root {import} from {layer}"
                            ),
                        );
                    } else if let Some(module) = import.strip_prefix("modules.") {
                        let path = module.replace('.', "/");
                        if let Some(reason) =
                            native::module_problem(target, unit, Unit::from_modules(&path), &import)
                        {
                            report(line, reason);
                        }
                    } else if current && !layer.is_empty() && !import.starts_with('.') {
                        // A leading dot resolves below this file. Other names
                        // may be standard library packages unless tracked here.
                        let local = format!("{target}/{}.goose", import.replace('.', "/"));
                        if let Some(source) = files.get(local.as_str())
                            && !local_leaf(target, &import, source, &files)
                            && let Some(reason) =
                                goose::local_import_problem(target, unit, &local, &import)
                        {
                            report(line, reason);
                        }
                    }
                }
                "extern" if pure => report(
                    line,
                    format!("extern FFI declaration forbidden in pure Goose {target} {layer}"),
                ),
                "extern" => {
                    i = foreign(&tokens, i, target, unit, &mut report);
                    continue;
                }
                "(" if portable
                    && i > 0
                    && (i < 2 || !matches!(tokens[i - 2].code, "fn" | ".")) =>
                {
                    let name = tokens[i - 1].code;
                    if goose::thread(name) {
                        report(
                            line,
                            format!("thread call {name} forbidden in portable {target} {layer}"),
                        );
                    } else if goose::host(name) {
                        calls.push((path, target, line, name));
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    for (path, target, line, name) in calls {
        if os_targets.contains(target) && !os_files.contains(path) {
            out.push((
                path,
                Finding {
                    line,
                    message: format!("host call {name} forbidden in portable Goose (S-81..S-83)"),
                },
            ));
        }
    }
    out.sort_by_key(|(path, f)| (*path, f.line));
    out
}

#[cfg(test)]
mod tests;
