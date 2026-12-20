//! Parse tracked Cargo manifests as data, including nested inline and dotted
//! tables. Invoking cargo metadata here would evaluate the consumer's config.
mod manifest;
mod sanctions;
use crate::inspect::Snapshot;
use boundaries_domain::{
    Finding,
    cargo::Sanctions,
    registry::{ModulePolicy, Registry},
};
use std::collections::{BTreeMap, BTreeSet};

pub fn is_input(path: &str) -> bool {
    ((path.ends_with("/Cargo.toml") || path == "Cargo.toml")
        && !path.starts_with("sdk/fuzz/")
        && !boundaries_domain::registry::is_configuration(path))
        || sanctions::is_input(path)
}

pub fn check<'a>(
    snapshot: &'a Snapshot<'a>,
    present: &'a BTreeSet<String>,
    rules: &Registry,
    artifact: bool,
) -> Vec<(&'a str, Finding)> {
    let mut findings = Vec::new();
    for path in present {
        if matches!(path.split_once('/'),Some(("backend"|"sdk",tail)) if tail.starts_with("crates/shared/kernel/"))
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
        if !is_input(path) {
            continue;
        }
        if sanctions::is_input(path) {
            let current = rules.module_policy == ModulePolicy::DddV1;
            if current && !sanctions::canonical(path) {
                continue;
            }
            if let Err(message) = sanctions::add(source, &mut sanctioned, current) {
                findings.push((path.as_str(), Finding { line: 0, message }));
            }
            continue;
        }
        match manifest::read(source, path, snapshot.root, snapshot.links) {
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
