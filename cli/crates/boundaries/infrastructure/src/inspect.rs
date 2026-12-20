//! Language-specific source readers share the same validated dependency graph.
use std::collections::{BTreeMap, BTreeSet};

use boundaries_application::audit::Report;
use boundaries_domain::registry::{Registry, is_configuration};

use crate::{abi, apple, cargo, goose, gradle, native, swift, web, worker};
use shared_architecture_domain::{contracts::ContractMode, paths::CONTRACTS_LOCK};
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
    let pin = sources
        .get_key_value(CONTRACTS)
        .or_else(|| sources.get_key_value(LEGACY));
    let mode = pin
        .map(|(path, source)| {
            let table = source
                .parse::<Table>()
                .map_err(|e| format!("{path}: cannot parse contract mode: {e}"))?;
            ContractMode::declared(table.get("mode").map(|mode| mode.as_str()))
                .map_err(|message| format!("{path}: {message}"))
        })
        .transpose()?;
    ContractMode::resolve(mode, paths.contains(CONTRACTS_LOCK))
        .map(|mode| mode == ContractMode::Artifact)
        .map_err(String::from)
}

pub fn is_input(path: &str) -> bool {
    selected(path, true)
}

pub(crate) fn selected(path: &str, current: bool) -> bool {
    if current
        && (path == gradle::CATALOG || boundaries_domain::android::source_project(path).is_some())
    {
        return true;
    }
    if is_configuration(path) {
        return cargo::is_input(path) || matches!(path, CONTRACTS | LEGACY);
    }
    path.ends_with(".swift")
        || cargo::is_input(path)
        || (current && boundaries_domain::cargo::source_package(path).is_some())
        || abi::is_input(path)
        || gradle::is_input(path)
        || web::is_input(path)
        || worker::is_input(path)
        || native::selected(path, current)
        || goose::is_input(path)
        || apple::is_input(path)
}

pub fn check(snapshot: &Snapshot<'_>, rules: &Registry) -> Report {
    let allowed = |from: &str, to: &str| rules.allows(from, to);
    let current = rules.module_policy == boundaries_domain::registry::ModulePolicy::DddV1;
    let mut report = Report::inventory(rules, snapshot.paths, snapshot.missing, snapshot.reserved);
    let files = || {
        snapshot
            .sources
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
    };
    if current {
        for (path, source) in files().filter(|(p, _)| p.ends_with(".kt")) {
            report.record(
                gradle::kotlin::check(path, source, &allowed)
                    .into_iter()
                    .map(|f| (path, f)),
            );
        }
    }
    for (path, source) in files().filter(|(p, _)| p.ends_with(".swift")) {
        report.record(
            swift::check_policy(path, source, current)
                .into_iter()
                .map(|f| (path, f)),
        );
    }
    for (path, source) in files().filter(|(p, _)| abi::is_input(p)) {
        report.record(abi::check(path, source).into_iter().map(|f| (path, f)));
    }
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
    report.record(gradle::check_policy(files(), allowed, rules.module_policy));
    report.record(web::check_policy(files(), allowed, snapshot.links, current));
    report.record(worker::check_policy(files(), current));
    let artifact = artifact_mode(tracked, snapshot.sources).unwrap_or_else(|error| {
        report.violations.push(error);
        true
    });
    report.record(cargo::check(snapshot, tracked, rules, artifact));
    report.record(native::check_policy(
        files(),
        artifact,
        tracked,
        snapshot.root,
        owner,
        allowed,
        current,
    ));
    report.record(goose::check_policy(files(), current));
    report.record(apple::check_policy(
        files(),
        tracked,
        snapshot.root,
        owner,
        allowed,
        current,
    ));
    report
}
