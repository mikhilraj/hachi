//! Aggregate reference counts without binding the checks to a TOML parser.
use crate::targets::count;
use configuration_domain::{references::State, report::Report};
use std::fmt::Write;

#[derive(Default)]
pub struct Totals {
    pub entries: usize,
    pub resolved: usize,
    pub optional: usize,
}

impl Totals {
    pub fn record(&mut self, state: State<'_>, optional: bool, label: &str, report: &mut Report) {
        if state == State::Found {
            self.resolved += 1;
            return;
        }
        if optional {
            self.optional += 1;
            return;
        }
        let issues = if matches!(state, State::Pending(_)) {
            &mut report.pending
        } else {
            &mut report.failures
        };
        issues.push(format!("{label} {}", state.problem()));
    }

    pub fn finish(self, report: &mut Report, empty: &str, entry: &str) {
        if self.entries == 0 {
            report.summary = empty.into();
            return;
        }
        let label = if self.entries != 1 && entry.ends_with("entry") {
            format!("{} {}ies", self.entries, entry.trim_end_matches('y'))
        } else {
            count(self.entries, entry)
        };
        let extra = if report.name == "comment-refs" {
            " to folders"
        } else {
            ""
        };
        report.summary = format!("{label}: {} resolve{extra}", self.resolved);
        if self.optional > 0 {
            let _ = write!(
                report.summary,
                ", {} optional product override(s)",
                self.optional
            );
            report.notes.push(format!(
                "{} citation(s) name product/overrides/ files, which a product may omit",
                self.optional
            ));
        }
        if !report.pending.is_empty() {
            let _ = write!(report.summary, ", {} pending", report.pending.len());
        }
        if !report.failures.is_empty() {
            let _ = write!(report.summary, ", {} fail", report.failures.len());
        }
    }
}
