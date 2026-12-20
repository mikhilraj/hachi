//! Static Gradle dependency checks over the caller's tracked file snapshot.
//! No build scripts, configuration callbacks, or project-local tooling run here.
mod declarations;
pub(crate) mod kotlin;
mod lexer;
mod libraries;
mod receiver;
mod settings;

use boundaries_domain::{Finding, android, registry::ModulePolicy};
use std::collections::{BTreeMap, BTreeSet};

const SETTINGS: &str = "android/settings.gradle.kts";
const RUNTIME: &str = "android/sdk/runtime/build.gradle.kts";
pub(crate) const CATALOG: &str = "android/gradle/libs.versions.toml";

fn project_name(path: &str) -> Option<String> {
    let (dir, base) = path.strip_prefix("android/")?.rsplit_once('/')?;
    if !matches!(base, "build.gradle.kts" | "build.gradle")
        || dir == "build-logic"
        || dir.starts_with("build-logic/")
    {
        return None;
    }
    let project = format!(":{}", dir.replace('/', ":"));
    android::target(&project).map(|_| project)
}

pub fn is_input(path: &str) -> bool {
    matches!(path, SETTINGS | "android/settings.gradle") || project_name(path).is_some()
}

pub fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<(&'a str, Finding)> {
    check_with_edges(files, android::default_edge)
}

/// Preserve script-era semantics for callers without a versioned stack.
pub fn check_with_edges<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    edge_allowed: impl Fn(&str, &str) -> bool,
) -> Vec<(&'a str, Finding)> {
    check_policy(files, edge_allowed, ModulePolicy::Legacy)
}

pub(crate) fn check_policy<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    edge_allowed: impl Fn(&str, &str) -> bool,
    policy: ModulePolicy,
) -> Vec<(&'a str, Finding)> {
    let mut inputs: BTreeMap<_, _> = files
        .into_iter()
        .filter(|(path, _)| is_input(path) || (*path == CATALOG && policy == ModulePolicy::DddV1))
        .collect();
    let mut out = Vec::new();
    let document = inputs
        .remove(CATALOG)
        .and_then(|source| libraries::parse(source, &mut out));
    let catalog = document
        .as_ref()
        .map(|doc| libraries::catalog(doc, &mut out))
        .unwrap_or_default();
    let mut includes = BTreeSet::new();
    let mut public = BTreeSet::from([":sdk:runtime".to_string()]);
    let mut projects = Vec::new();
    for (&path, &source) in &inputs {
        if path == "android/settings.gradle" && inputs.contains_key(SETTINGS) {
            continue;
        }
        let tokens = lexer::lex(source, path.ends_with(".kts"));
        let mut report = |line, message| out.push((path, Finding { line, message }));
        for &(line, reason) in &tokens.errors {
            report(line, reason.to_owned());
        }
        if let Some(project) = project_name(path) {
            if let Some(reason) = android::project_problem(&project) {
                report(1, reason);
            }
            let edges = declarations::extract(&tokens, &mut report);
            if policy == ModulePolicy::DddV1 {
                libraries::check(&tokens, &project, &catalog, &mut report);
            }
            projects.push((path, project, edges));
        } else {
            for (line, name) in settings::includes(&tokens) {
                if let Some(reason) = android::project_problem(&name) {
                    report(line, reason);
                }
                includes.insert(name);
            }
        }
    }
    for (path, project, edges) in &projects {
        if project == ":sdk:runtime" && (*path == RUNTIME || !inputs.contains_key(RUNTIME)) {
            for edge in edges {
                if !edge.constraint && android::exported(&edge.project, edge.cfg, &includes) {
                    public.insert(edge.project.clone());
                }
            }
        }
    }
    for (path, project, edges) in projects {
        for edge in edges {
            for message in android::violations_with_policy(
                &project,
                &edge.project,
                edge.cfg,
                &public,
                &edge_allowed,
                policy,
            ) {
                out.push((
                    path,
                    Finding {
                        line: edge.line,
                        message,
                    },
                ));
            }
        }
    }
    out.sort_by_key(|(path, f)| (*path, f.line));
    out
}

#[cfg(test)]
mod tests;
