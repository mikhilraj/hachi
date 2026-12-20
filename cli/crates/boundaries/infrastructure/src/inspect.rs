//! Language-specific source readers share the same validated dependency graph.
use std::collections::{BTreeMap, BTreeSet};

use boundaries_application::audit::Report;
use boundaries_domain::registry::{Registry, is_configuration};

use crate::{apple, goose, gradle, native, swift, web, worker};

pub struct Snapshot<'a> {
    pub root: &'a str,
    pub paths: &'a BTreeSet<String>,
    pub missing: &'a BTreeSet<String>,
    pub reserved: &'a BTreeSet<String>,
    pub sources: &'a BTreeMap<String, String>,
    pub links: &'a BTreeMap<String, String>,
}

pub fn is_input(path: &str) -> bool {
    if is_configuration(path) {
        return matches!(
            path,
            ".hachi/contracts.toml" | ".code-generation-config/contracts.toml"
        );
    }
    path.ends_with(".swift")
        || gradle::is_input(path)
        || web::is_input(path)
        || worker::is_input(path)
        || native::is_input(path)
        || goose::is_input(path)
        || apple::is_input(path)
}

pub fn check(snapshot: &Snapshot<'_>, rules: &Registry) -> Report {
    let mut report = Report::inventory(rules, snapshot.paths, snapshot.missing, snapshot.reserved);
    let files = || {
        snapshot
            .sources
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
    };
    for (path, source) in files().filter(|(p, _)| p.ends_with(".swift")) {
        report.record(swift::check(path, source).into_iter().map(|f| (path, f)));
    }
    let allowed = |from: &str, to: &str| rules.allows(from, to);
    let owner = |path: &str| rules.owner(path);
    let present;
    let tracked = if snapshot.missing.is_empty() {
        snapshot.paths
    } else {
        present = snapshot
            .paths
            .difference(snapshot.missing)
            .cloned()
            .collect();
        &present
    };
    report.record(gradle::check_with_edges(files(), allowed));
    report.record(web::check_with_links(files(), allowed, snapshot.links));
    report.record(worker::check(files()));
    report.record(native::check(
        files(),
        tracked,
        snapshot.root,
        owner,
        allowed,
    ));
    report.record(goose::check(files()));
    report.record(apple::check(
        files(),
        tracked,
        snapshot.root,
        owner,
        allowed,
    ));
    report
}
