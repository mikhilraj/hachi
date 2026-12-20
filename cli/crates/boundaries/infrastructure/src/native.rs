//! C and C++ literal include and link checks. Resolution uses only the caller's
//! current, tracked regular-file inventory, never compiler or CMake execution.
mod cmake;
mod includes;
mod resolve;

use boundaries_domain::{Finding, native};
use resolve::{Headers, normalize};
use shared_serialization_infrastructure::toml::Table;
use std::collections::{BTreeMap, BTreeSet};

const CONTRACTS: &str = ".hachi/contracts.toml";
const LEGACY: &str = ".code-generation-config/contracts.toml";

pub fn is_input(path: &str) -> bool {
    matches!(path, CONTRACTS | LEGACY)
        || matches!(
            path.rsplit_once('.'),
            Some((_, "c" | "cc" | "cpp" | "cxx" | "h" | "hpp"))
        )
        || (path.starts_with("cpp-") && path.ends_with(".hh"))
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
    tracked: &BTreeSet<String>,
    root: &str,
    target_for_path: impl Fn(&str) -> Option<&'r str>,
    edge_allowed: impl Fn(&str, &str) -> bool,
) -> Vec<(&'a str, Finding)> {
    let files: BTreeMap<_, _> = files
        .into_iter()
        .filter(|(path, _)| is_input(path))
        .collect();
    let artifact = tracked.contains("contracts.lock.json")
        || files
            .get(CONTRACTS)
            .or_else(|| files.get(LEGACY))
            .and_then(|s| s.parse::<Table>().ok())
            .is_some_and(|doc| doc.get("mode").and_then(|m| m.as_str()) == Some("artifact"));
    let headers = Headers::index(tracked, &target_for_path);
    let mut findings = Vec::new();
    for (path, source) in files {
        if matches!(path, CONTRACTS | LEGACY) {
            continue;
        }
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
                && let Some(reason) = headers.problem(path, src, spelled, resolution.as_deref())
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
                if let Some(reason) = native::c_lib_problem(path, &rel) {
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
