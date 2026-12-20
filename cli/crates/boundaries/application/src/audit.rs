//! Validate the index before collecting language-specific diagnostics.
//! Missing tracked files still take part in ownership checks. Generated,
//! untracked and configuration files cannot add project dependencies.

use boundaries_domain::{
    Finding, modules,
    registry::{ModulePolicy, Registry, is_configuration},
};
use std::collections::BTreeSet;

#[derive(Debug, Default)]
pub struct Report {
    pub violations: Vec<String>,
}

impl Report {
    pub fn inventory(
        registry: &Registry,
        paths: &BTreeSet<String>,
        missing: &BTreeSet<String>,
        present_reserved: &BTreeSet<String>,
    ) -> Self {
        let mut report = Self::default();
        let entries = paths
            .iter()
            .filter(|p| !is_configuration(p))
            .filter_map(|p| p.split('/').next())
            .collect::<BTreeSet<_>>();
        for entry in entries {
            if !registry.top_level.contains(entry) {
                report.violations.push(format!(
                    "tracked root entry '{entry}' is not in repo.toml [tree] root_entries"
                ));
            }
        }
        for entry in registry.reserved.intersection(present_reserved) {
            report.violations.push(format!(
                "reserved folder '{entry}' exists (repo.toml [tree] reserved)"
            ));
        }
        for path in paths.iter().filter(|p| !is_configuration(p)) {
            if missing.contains(path) {
                report
                    .violations
                    .push(format!("cannot read tracked file '{path}'"));
            }
            if let Some(target) = registry.owner(path) {
                if registry.module_policy == ModulePolicy::DddV1
                    && let Some(problem) = modules::placement(target, path)
                {
                    report.violations.push(format!("{path}: {problem}"));
                }
            } else {
                report.violations.push(format!(
                    "tracked file '{path}' is under no registry row root (repo.toml [targets])"
                ));
            }
        }
        report
    }

    pub fn record<'a>(&mut self, findings: impl IntoIterator<Item = (&'a str, Finding)>) {
        self.violations
            .extend(findings.into_iter().map(|(path, finding)| {
                let message = finding.message.replace(['\n', '\r'], " ");
                if finding.line == 0 {
                    format!("{path}: {message}")
                } else {
                    format!("{path}:{}: {message}", finding.line)
                }
            }));
    }
}
