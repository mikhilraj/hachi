//! Configuration checks on decisions and app files, independent of the
//! source inventory and TOML representation.
mod ledger;
pub use ledger::validate_ledger;
use std::{cmp::Reverse, collections::BTreeMap};

pub fn ranked(counts: &BTreeMap<&str, usize>, limit: usize) -> String {
    let mut rows = counts.iter().collect::<Vec<_>>();
    if limit > 0 {
        rows.sort_by_key(|(id, n)| (Reverse(**n), **id));
        rows.truncate(limit);
    }
    rows.into_iter()
        .map(|(id, n)| format!("{id} {n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

use configuration_domain::product::{ONBOARDING, Step};
use std::collections::BTreeSet;

pub fn check_order(steps: &[Step<'_>], known: &BTreeSet<&str>, problems: &mut Vec<String>) {
    for pair in steps.windows(2) {
        let prev = pair[0].step;
        let next = pair[1].step;
        if next <= prev {
            problems.push(format!("{ONBOARDING}: step {next} follows step {prev}; the [[steps]] rows are in fill order"));
        }
    }
    let numbers = steps.iter().map(|s| s.step).collect::<BTreeSet<_>>();
    for row in steps {
        let n = row.step;
        for earlier in &row.after {
            if !numbers.contains(earlier) {
                problems.push(format!("{ONBOARDING}: step {n} names after = {earlier}, which is not a step in the plan"));
            } else if *earlier >= n {
                problems.push(format!(
                    "{ONBOARDING}: step {n} names after = {earlier}, which is not an earlier step"
                ));
            }
        }
        for target in &row.needs_targets {
            if !known.is_empty() && !known.contains(target) {
                problems.push(format!(
                    "{ONBOARDING}: step {n} needs '{target}', not a registry id"
                ));
            }
        }
    }
}
