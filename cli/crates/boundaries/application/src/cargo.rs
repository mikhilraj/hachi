//! Resolve Cargo's dependency identity before applying the physical layer and
//! workspace policies. No package resolution, filesystem access or builds.
use boundaries_domain::{
    Finding,
    cargo::{self, Dependency, Edge, Kind, Manifest, Sanctions},
    registry::{ModulePolicy, Registry},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Index<'a> {
    workspaces: BTreeMap<&'a str, BTreeMap<&'a str, &'a Dependency>>,
    roots: BTreeMap<String, &'a str>,
    packages: BTreeMap<(&'a str, String), Option<&'a str>>,
    desktop_sdk: BTreeSet<String>,
}

fn base(dir: &str) -> &str {
    dir.split('/').next().unwrap_or(dir)
}

impl<'a> Index<'a> {
    fn build(manifests: &'a BTreeMap<&str, Manifest>) -> Self {
        let mut index = Self::default();
        for (&path, m) in manifests {
            let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
            if let Some(name) = &m.package {
                let key = cargo::normalized(name);
                if cargo::role(dir).is_some() {
                    index.roots.insert(key.clone(), dir);
                }
                index
                    .packages
                    .entry((base(dir), key))
                    .and_modify(|v| *v = None)
                    .or_insert(Some(dir));
            }
            if m.is_workspace {
                let specs = index.workspaces.entry(dir).or_default();
                for dep in m.dependencies.iter().filter(|d| d.kind == Kind::Workspace) {
                    specs.insert(&dep.key, dep);
                    if dir == "desktop"
                        && dep
                            .destination
                            .as_ref()
                            .is_some_and(|p| p == "sdk" || p.starts_with("sdk/"))
                    {
                        index.desktop_sdk.insert(cargo::normalized(&dep.name));
                        index.desktop_sdk.insert(cargo::normalized(&dep.key));
                    }
                }
            }
        }
        index
    }

    fn workspace(&self, dir: &str) -> Option<&str> {
        let mut folder = dir;
        loop {
            if self.workspaces.contains_key(folder) {
                return self.workspaces.get_key_value(folder).map(|(k, _)| *k);
            }
            if folder.is_empty() {
                return None;
            }
            folder = folder.rsplit_once('/').map_or("", |(d, _)| d);
        }
    }

    fn resolve<'d>(&'d self, dir: &'d str, m: &Manifest, dep: &'d Dependency) -> Edge<'d>
    where
        'a: 'd,
    {
        let workspace = m.workspace.as_deref().or_else(|| self.workspace(dir));
        let inherited = workspace
            .filter(|_| dep.inherit && dep.kind != Kind::Workspace)
            .and_then(|w| self.workspaces.get(w))
            .and_then(|specs| {
                specs
                    .get(dep.key.as_str())
                    .or_else(|| specs.get(dep.name.as_str()))
            });
        let effective = inherited.copied().unwrap_or(dep);
        let name = cargo::normalized(&effective.name);
        let desktop_sdk = self.desktop_sdk.contains(&name)
            || self.desktop_sdk.contains(&cargo::normalized(&dep.key));
        let destination = effective
            .destination
            .as_deref()
            .or_else(|| {
                self.packages
                    .get(&(base(dir), name.clone()))
                    .copied()
                    .flatten()
            })
            .or_else(|| self.roots.get(&name).copied());
        Edge {
            directory: dir,
            declaration: dep,
            effective,
            destination,
            desktop_sdk,
        }
    }
}

pub fn evaluate<'a>(
    manifests: &BTreeMap<&'a str, Manifest>,
    rules: &Registry,
    artifact: bool,
    sanctioned: &Sanctions,
) -> Vec<(&'a str, Finding)> {
    let index = Index::build(manifests);
    let mut result = Vec::new();
    let current = rules.module_policy == ModulePolicy::DddV1;
    let mut owners = cargo::Ownership::default();
    let none = Sanctions::new();
    for (&path, m) in manifests {
        let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
        let mut report = |line, message| result.push((path, Finding { line, message }));
        if let Some(message) = cargo::enclosure(dir, m)
            .or_else(|| current.then(|| cargo::workspace_placement(dir)).flatten())
        {
            report(0, message);
        }
        if let Some(owner) = &m.workspace
            && (rules.owner(owner) != rules.owner(dir)
                || !index.workspaces.contains_key(owner.as_str()))
        {
            report(
                0,
                format!(
                    "Cargo [package].workspace '{owner}' must be a tracked workspace in the same target"
                ),
            );
        }
        for dep in &m.dependencies {
            let edge = index.resolve(dir, m, dep);
            if m.native_cli && dep.kind != Kind::Workspace && edge.effective.name == "uniffi" {
                report(dep.line, "the native SDK CLI cannot link UniFFI".into());
            }
            if std::ptr::eq(edge.effective, dep) {
                for message in cargo::path_findings(dir, dep, rules, artifact) {
                    report(dep.line, message);
                }
            }
            let allowed = if current && dep.kind != Kind::Normal {
                &none
            } else {
                sanctioned
            };
            let findings = edge.findings(allowed, rules.module_policy);
            if current
                && findings.is_empty()
                && let Some(message) = owners.check(&edge, allowed)
            {
                report(dep.line, message);
            }
            for message in findings {
                report(dep.line, message);
            }
        }
    }
    result
}
