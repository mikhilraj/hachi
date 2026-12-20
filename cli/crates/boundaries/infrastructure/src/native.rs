//! C and C++ literal include and link checks. Resolution uses only the caller's
//! current, tracked regular-file inventory, never compiler or CMake execution.
mod cmake;
mod includes;
mod resolve;

use boundaries_domain::{Finding, native};
use resolve::{Headers, normalize};
use std::collections::BTreeSet;

pub fn is_input(path: &str) -> bool {
    selected(path, true)
}

pub(crate) fn selected(path: &str, current: bool) -> bool {
    matches!(
        path.rsplit_once('.'),
        Some((_, "c" | "cc" | "cpp" | "cxx" | "h" | "hpp"))
    ) || (path.starts_with("cpp-") && path.ends_with(".hh"))
        || (current
            && matches!(path.rsplit_once('.'), Some((_, "hh" | "hxx")))
            && path
                .split_once('/')
                .is_some_and(|(target, _)| native::native_target(target)))
        || (path.ends_with("/CMakeLists.txt")
            && path
                .split_once('/')
                .is_some_and(|(target, _)| native::native_target(target)))
}

pub fn local_includes(path: &str, source: &str, tracked: &BTreeSet<String>) -> BTreeSet<usize> {
    let dir = path.rsplit_once('/').map_or("", |p| p.0);
    includes::parse(source)
        .into_iter()
        .filter_map(|inc| {
            if !inc.quoted || inc.header.starts_with('/') {
                return None;
            }
            let local = normalize(dir, &inc.header)?;
            (local.starts_with("ios/swift-sdk/") && tracked.contains(&local)).then_some(inc.line)
        })
        .collect()
}

pub fn check<'a, 'r>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    artifact: bool,
    tracked: &BTreeSet<String>,
    root: &str,
    target_for_path: impl Fn(&str) -> Option<&'r str>,
    edge_allowed: impl Fn(&str, &str) -> bool,
) -> Vec<(&'a str, Finding)> {
    check_policy(
        files,
        artifact,
        tracked,
        root,
        target_for_path,
        edge_allowed,
        false,
    )
}

pub(crate) fn check_policy<'a, 'r>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    artifact: bool,
    tracked: &BTreeSet<String>,
    root: &str,
    target_for_path: impl Fn(&str) -> Option<&'r str>,
    edge_allowed: impl Fn(&str, &str) -> bool,
    current: bool,
) -> Vec<(&'a str, Finding)> {
    let headers = Headers::index(tracked, &target_for_path);
    let mut findings = Vec::new();
    for (path, source) in files
        .into_iter()
        .filter(|(path, _)| selected(path, current))
    {
        let src = target_for_path(path).unwrap_or("");
        if path.ends_with("/CMakeLists.txt") {
            findings.extend(cmake::check(src, source).into_iter().map(|f| (path, f)));
            continue;
        }
        for inc in includes::parse(source) {
            let mut report = |message| {
                findings.push((
                    path,
                    Finding {
                        line: inc.line,
                        message,
                    },
                ))
            };
            let original = inc.header.as_str();
            let mut spelled = original;
            while let Some(after) = spelled.strip_prefix("./") {
                spelled = after.trim_start_matches('/');
            }
            if spelled.is_empty() {
                continue;
            }
            let resolution =
                headers.resolve(path, src, spelled, inc.quoted, root, &target_for_path);
            if native::native_target(src)
                && let Some(reason) =
                    headers.problem(path, src, spelled, resolution.as_deref(), current)
            {
                report(reason);
            }
            let Some(rel) = resolution else {
                if artifact && (original.starts_with('/') || original.split('/').any(|s| s == ".."))
                {
                    report(format!(
                        "include '{original}' resolves outside the repository root (forbidden in mode = \"artifact\", S-69)"
                    ));
                }
                continue;
            };
            let dest = target_for_path(&rel).unwrap_or("");
            if src == "c-lib" && dest == src {
                if let Some(reason) = native::c_lib_problem(path, &rel, current) {
                    report(reason);
                }
            } else if let Some(reason) =
                native::include_problem(src, dest, original, edge_allowed(src, dest))
            {
                report(reason);
            }
        }
    }
    findings
}

#[cfg(test)]
mod tests;
