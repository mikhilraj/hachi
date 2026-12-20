//! Parse tracked Cargo manifests as data, including nested inline and dotted
//! tables. Invoking cargo metadata here would evaluate the consumer's config.
mod manifest;
mod sanctions;
use crate::inspect::Snapshot;
use boundaries_domain::{
    Finding,
    cargo::{Sanctions, source_package, target_source_problem},
    registry::{ModulePolicy, Registry},
};
use shared_architecture_domain::paths::SDK_HOST;
use std::collections::{BTreeMap, BTreeSet};

pub fn is_input(path: &str) -> bool {
    ((path.ends_with("/Cargo.toml") || path == "Cargo.toml")
        && !path.starts_with("sdk/fuzz/")
        && !boundaries_domain::registry::is_configuration(path))
        || sanctions::is_input(path)
}

fn source_references(
    snapshot: &Snapshot<'_>,
    dir: &str,
    path: &str,
    source: &str,
    mut report: impl FnMut(Finding),
) {
    let paths = match shared_syntax_infrastructure::rust::source_paths(path.as_ref(), source) {
        Ok(paths) => paths,
        Err(e) => {
            report(Finding {
                line: e.span().start().line,
                message: format!("cannot parse Rust source references: {e}"),
            });
            return;
        }
    };
    let base = path.rsplit_once('/').unwrap().0;
    for (line, raw) in paths {
        let dest = crate::paths::project(snapshot.root, base, &raw, snapshot.links);
        if let Some(reason) = target_source_problem(dir, &raw, dest.as_deref()) {
            report(Finding {
                line,
                message: format!("Rust source {reason}"),
            });
        }
    }
}

pub fn check<'a>(
    snapshot: &'a Snapshot<'a>,
    present: &'a BTreeSet<String>,
    rules: &Registry,
    artifact: bool,
) -> Vec<(&'a str, Finding)> {
    let mut findings = Vec::new();
    let current = rules.module_policy == ModulePolicy::DddV1;
    for path in present {
        if path
            .split_once("/crates/shared/kernel/")
            .is_some_and(|(root, _)| {
                matches!(root, "backend" | "sdk") || current && root == SDK_HOST
            })
        {
            findings.push((
                path.as_str(),
                Finding {
                    line: 0,
                    message:
                        "shared kernel belongs only in contracts/crates/shared/kernel/domain (S-65)"
                            .into(),
                },
            ));
        }
    }
    let mut manifests = BTreeMap::new();
    let mut sanctioned = Sanctions::new();
    for (path, source) in snapshot.sources {
        if current && let Some(dir) = source_package(path) {
            source_references(snapshot, dir, path, source, |issue| {
                findings.push((path.as_str(), issue))
            });
            continue;
        }
        if !is_input(path) {
            continue;
        }
        if sanctions::is_input(path) {
            if current && !sanctions::canonical(path) {
                continue;
            }
            if let Err(message) = sanctions::add(source, &mut sanctioned, current) {
                findings.push((path.as_str(), Finding { line: 0, message }));
            }
            continue;
        }
        match manifest::read(
            source,
            path,
            snapshot.root,
            snapshot.links,
            current,
            |issue| findings.push((path.as_str(), issue)),
        ) {
            Ok(m) => {
                manifests.insert(path.as_str(), m);
            }
            Err(reason) => findings.push((path.as_str(), reason)),
        }
    }
    findings.extend(boundaries_application::cargo::evaluate(
        &manifests,
        rules,
        artifact,
        &sanctioned,
    ));
    findings
}
