//! Apple cross-workspace source references and SwiftPM manifest checks.
//! Neither SwiftPM nor the project's Python checker runs during inspection.
mod graph;
mod manifest;

use boundaries_domain::Finding;
use shared_text_infrastructure::regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

const SDK: &str = "ios/swift-sdk/Package.swift";
const CHECKER: &str = "ios/swift-sdk/Scripts/check_boundaries.py";

pub fn is_input(path: &str) -> bool {
    (path.starts_with("ios/") || path.starts_with("macos/macos-app/"))
        && matches!(
            path.rsplit_once('.'),
            Some((_, "swift" | "c" | "h" | "toml" | "py" | "sh"))
        )
}

fn forbidden(path: &str, line: &str) -> bool {
    static ROOT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[^A-Za-z0-9_.-])(?:backend/|(?:contracts|sdk)/crates)").unwrap()
    });
    static RELATIVE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\.\./(?:\./|/)*([A-Za-z][A-Za-z0-9_.-]*)").unwrap());
    ROOT.is_match(line)
        || RELATIVE.captures_iter(line).any(|c| match &c[1] {
            "backend" | "contracts" | "sdk" | "workers" | "runtime" | "wasm" | "ts-sdk" | "web"
            | "android" | "graphics" | "desktop" => true,
            "c" => path.starts_with("macos/") || path.starts_with("ios/swift-sdk/"),
            "swift-app" => path.starts_with("macos/") || path.starts_with("ios/watchos-app/"),
            "watchos-app" => path.starts_with("macos/"),
            "swift-sdk" => path.starts_with("ios/watchos-app/"),
            _ => false,
        })
}

fn resolve(root: &str, dir: &str, spec: &str) -> Option<String> {
    let base = if spec.starts_with('/') { "" } else { dir };
    let mut parts = Vec::new();
    for piece in base.split('/').chain(spec.split('/')) {
        match piece {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(piece),
        }
    }
    let result = parts.join("/");
    if spec.starts_with('/') {
        return result
            .strip_prefix(root.trim_matches('/'))?
            .strip_prefix('/')
            .map(str::to_owned);
    }
    Some(result)
}

pub fn check<'a, 'r>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    tracked: &BTreeSet<String>,
    root: &str,
    target_for_path: impl Fn(&str) -> Option<&'r str>,
    edge_allowed: impl Fn(&str, &str) -> bool,
) -> Vec<(&'a str, Finding)> {
    check_policy(files, tracked, root, target_for_path, edge_allowed, false)
}

pub(crate) fn check_policy<'a, 'r>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    tracked: &BTreeSet<String>,
    root: &str,
    target_for_path: impl Fn(&str) -> Option<&'r str>,
    edge_allowed: impl Fn(&str, &str) -> bool,
    current: bool,
) -> Vec<(&'a str, Finding)> {
    let files: BTreeMap<_, _> = files
        .into_iter()
        .filter(|(path, _)| is_input(path))
        .collect();
    let mut findings = Vec::new();
    let mut sdk_graph = None;
    for (&path, &source) in &files {
        let mut reported = BTreeSet::new();
        let mut report = |line, message| findings.push((path, Finding { line, message }));
        if path == SDK && !tracked.contains(CHECKER) {
            report(
                1,
                format!("{SDK} requires a tracked Swift SDK graph checker at {CHECKER}"),
            );
        }
        if path == CHECKER && !tracked.contains(SDK) {
            report(
                1,
                format!(
                    "check_boundaries.py failed static validation: missing {SDK} for the Swift SDK package graph"
                ),
            );
        }
        let local = if path.ends_with(".c") || path.ends_with(".h") {
            crate::native::local_includes(path, source, tracked)
        } else {
            BTreeSet::new()
        };
        let comment = if matches!(path.rsplit('.').next(), Some("swift" | "c" | "h")) {
            "//"
        } else {
            "#"
        };
        let platform = if path.starts_with("ios/") {
            "ios"
        } else {
            "macos"
        };
        for (i, line) in source.trim_start_matches('\u{feff}').lines().enumerate() {
            if !line.trim_start().starts_with(comment)
                && !local.contains(&(i + 1))
                && forbidden(path, line)
            {
                report(
                    i + 1,
                    format!(
                        "an {platform} file reaches another workspace (the swift-sdk edge is artefact-only: [dependency_flow.edges])"
                    ),
                );
                reported.insert(i + 1);
            }
        }
        if let Some(dir) = path.strip_suffix("/Package.swift") {
            let doc = manifest::parse(source);
            let src = target_for_path(path).unwrap_or("");
            for arg in &doc.paths {
                if reported.contains(&arg.line) {
                    continue;
                }
                let Some(resolved) = resolve(root, dir, &arg.name) else {
                    continue;
                };
                if let Some(dst) = target_for_path(&resolved)
                    && src != dst
                    && !(dst == "swift-sdk" && edge_allowed(src, dst))
                {
                    report(
                        arg.line,
                        format!(
                            "SwiftPM path '{}' reaches another workspace ({src} -> {dst})",
                            arg.name
                        ),
                    );
                }
            }
            // A path-only manifest fragment still has source edges, but does
            // not declare a package whose dependency graph can be verified.
            if !doc.declares_package && !doc.unresolved {
                continue;
            }
            let graph = graph::Graph::check(&doc, dir, current, report);
            if path == SDK {
                sdk_graph = Some(graph);
            }
        }
    }
    if let Some(graph) = sdk_graph {
        for (path, source) in files {
            if path.ends_with(".swift") {
                findings.extend(graph.imports(path, source).into_iter().map(|f| (path, f)));
            }
        }
    }
    findings.sort_by_key(|(path, f)| (*path, f.line));
    findings
}

#[cfg(test)]
mod tests;
