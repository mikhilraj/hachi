//! Language-specific source readers share the same validated dependency graph.
use std::collections::{BTreeMap, BTreeSet};

use boundaries_application::audit::Report;
use boundaries_domain::registry::Registry;

use crate::{gradle, swift, web};

pub struct Snapshot<'a> {
    pub paths: &'a BTreeSet<String>,
    pub missing: &'a BTreeSet<String>,
    pub reserved: &'a BTreeSet<String>,
    pub sources: &'a BTreeMap<String, String>,
    pub links: &'a BTreeMap<String, String>,
}

pub fn is_input(path: &str) -> bool {
    path.ends_with(".swift") || gradle::is_input(path) || web::is_input(path)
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
    report.record(gradle::check_with_edges(files(), allowed));
    report.record(web::check_with_links(files(), allowed, snapshot.links));
    report
}
