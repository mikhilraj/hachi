//! Language-specific source readers share the same validated dependency graph.
use std::collections::{BTreeMap, BTreeSet};

use boundaries_application::audit::Report;
use boundaries_domain::registry::{Registry, is_configuration};

use crate::{abi, apple, cargo, goose, gradle, native, swift, web, worker};
use shared_serialization_infrastructure::toml::Table;

pub struct Snapshot<'a> {
    pub root: &'a str,
    pub paths: &'a BTreeSet<String>,
    pub missing: &'a BTreeSet<String>,
    pub reserved: &'a BTreeSet<String>,
    pub sources: &'a BTreeMap<String, String>,
    pub links: &'a dyn crate::paths::Links,
}

pub(super) const CONTRACTS: &str = ".hachi/contracts.toml";
pub(super) const LEGACY: &str = ".code-generation-config/contracts.toml";

/// A lock is authoritative even if the optional descriptor is absent. Invalid
/// product settings must not silently switch the project to workspace mode.
pub(super) fn artifact_mode(
    paths: &BTreeSet<String>,
    sources: &BTreeMap<String, String>,
) -> Result<bool, String> {
    let lock = paths.contains(shared_architecture_domain::paths::CONTRACTS_LOCK);
    let Some((path, source)) = sources
        .get_key_value(CONTRACTS)
        .or_else(|| sources.get_key_value(LEGACY))
    else {
        return Ok(lock);
    };
    let table = source
        .parse::<Table>()
        .map_err(|e| format!("{path}: cannot parse contract mode: {e}"))?;
    match table.get("mode").map(|mode| mode.as_str()) {
        Some(Some("artifact")) => Ok(true),
        Some(Some("workspace")) | None => Ok(lock),
        _ => Err(format!("{path}: unknown contracts mode")),
    }
}

pub fn is_input(path: &str) -> bool {
    if is_configuration(path) {
        return cargo::is_input(path) || matches!(path, CONTRACTS | LEGACY);
    }
    path.ends_with(".swift")
        || cargo::is_input(path)
        || abi::is_input(path)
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
    for (path, source) in files().filter(|(p, _)| abi::is_input(p)) {
        report.record(abi::check(path, source).into_iter().map(|f| (path, f)));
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
    let artifact = artifact_mode(tracked, snapshot.sources).unwrap_or_else(|error| {
        report.violations.push(error);
        true
    });
    report.record(cargo::check(snapshot, tracked, rules, artifact));
    report.record(native::check(
        files(),
        artifact,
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
