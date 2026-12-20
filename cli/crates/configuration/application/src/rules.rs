//! Uniqueness is scoped to one target, with the arbiter's IDs reserved
//! across the selected product. Overrides belong to their owning target.
use crate::targets::count;
use configuration_domain::{report::Report, targets::ARBITER};
use std::collections::BTreeMap;

pub type RuleIndex = BTreeMap<String, Vec<String>>;

pub fn unique(selected: &[(&str, RuleIndex, Vec<String>)], arbiter: bool) -> Report {
    let mut report = Report::new("rule-ids");
    let mut total = 0;
    for (target, index, errors) in selected {
        total += index.len();
        report.failures.extend(errors.iter().cloned());
        for (id, paths) in index {
            if paths.len() > 1 {
                report.failures.push(format!(
                    "{target}: rule_id \"{id}\" is declared {} times: {}",
                    paths.len(),
                    paths.join(", ")
                ));
            }
        }
    }
    if let Some((_, reserved, _)) = selected.iter().find(|(t, _, _)| *t == ARBITER) {
        for (target, index, _) in selected.iter().filter(|(t, _, _)| *t != ARBITER) {
            for (id, paths) in index {
                if reserved.contains_key(id) {
                    report.failures.push(format!("{target}: rule_id \"{id}\" reuses a _cross_target rule_id ({}); a target cites the arbiter's rule by path and names its own file differently (rust-backend D29)",paths[0]));
                }
            }
        }
    }
    let scope = format!(
        "{} in {}",
        count(total, "rule_id"),
        count(selected.len(), "folder")
    );
    let cross = if arbiter {
        "no target reuses a _cross_target rule_id"
    } else {
        "reuse of _cross_target rule_ids pending (_cross_target not generated yet)"
    };
    report.summary = if report.passed() {
        format!("{scope}, unique per folder; {cross}")
    } else {
        format!(
            "{} ({scope})",
            count(report.failures.len(), "rule_id problem")
        )
    };
    report
}
