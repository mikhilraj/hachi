//! Keep the ordered 19-check transcript stable for callers and readable in a terminal.
use configuration_application::{Report, SUBFOLDERS, inventory::Inventory, targets::count};
use std::fmt::Write;
use std::path::Path;

pub fn roots(config: &Path, app: &Path, todo: bool) -> String {
    let name = if todo {
        "check_config.py --todo"
    } else {
        "check_config.py"
    };
    format!(
        "{name}: config root {}\n{name}: app root {}\n",
        config.display(),
        app.display()
    )
}

pub fn inventory(out: &mut String, data: Inventory) {
    let source = if data.registry {
        "registry"
    } else {
        "built-in list"
    };
    let generated = data
        .generated
        .iter()
        .map(|t| t.name.as_str())
        .collect::<Vec<_>>();
    writeln!(
        out,
        "targets ({source}): generated: {}",
        if generated.is_empty() {
            "none".to_owned()
        } else {
            generated.join(", ")
        }
    )
    .unwrap();
    if !data.waiting.is_empty() {
        writeln!(
            out,
            "targets: not generated yet: {}",
            data.waiting.join(", ")
        )
        .unwrap();
    }
    if !data.later.is_empty() {
        writeln!(
            out,
            "targets: registered for later: {}",
            data.later.join(", ")
        )
        .unwrap();
    }
    for target in data.generated {
        let total = target.counts.iter().sum::<usize>() + target.other;
        let mut parts = SUBFOLDERS
            .into_iter()
            .zip(target.counts)
            .map(|(s, n)| format!("{s} {n}"))
            .collect::<Vec<_>>();
        if target.other != 0 {
            parts.push(format!("other {}", target.other));
        }
        writeln!(
            out,
            "inventory: {} {} ({})",
            target.name,
            count(total, "file"),
            parts.join(", ")
        )
        .unwrap();
    }
    out.push('\n');
}

fn list(out: &mut String, prefix: &str, rows: &[String], all: bool) {
    let limit = if all { rows.len() } else { rows.len().min(20) };
    for row in &rows[..limit] {
        writeln!(out, "        {prefix}{row}").unwrap();
    }
    if limit != rows.len() {
        writeln!(
            out,
            "        ... {} more (run with --all to list every one)",
            rows.len() - limit
        )
        .unwrap();
    }
}

pub fn results(out: &mut String, reports: &[Report], all: bool) -> u8 {
    let mut failed = Vec::new();
    for row in reports {
        let label = if row.passed() {
            "PASS"
        } else {
            failed.push(row.name.as_str());
            "FAIL"
        };
        writeln!(out, "{label}  {:<15}  {}", row.name, row.summary).unwrap();
        list(out, "- ", &row.failures, all);
        list(out, "finding: ", &row.findings, all);
        list(out, "pending: ", &row.pending, all);
        list(out, "note: ", &row.notes, true);
    }
    if failed.is_empty() {
        writeln!(out, "\nresult: PASS ({} checks passed)", reports.len()).unwrap();
        0
    } else {
        writeln!(
            out,
            "\nresult: FAIL ({} of {} checks failed: {})",
            failed.len(),
            reports.len(),
            failed.join(", ")
        )
        .unwrap();
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_category_has_its_own_limit_and_notes_are_always_complete() {
        let reports = [Report {
            name: "sample".into(),
            failures: vec!["error".into(); 21],
            findings: vec!["finding".into(); 22],
            pending: vec!["pending".into(); 23],
            notes: vec!["note".into(); 24],
            ..Report::default()
        }];
        for all in [false, true] {
            let mut out = String::new();
            assert_eq!(results(&mut out, &reports, all), 1);
            assert_eq!(out.matches("... ").count(), if all { 0 } else { 3 });
            assert_eq!(out.matches("note: note").count(), 24);
            assert_eq!(
                out.matches("finding: finding").count(),
                if all { 22 } else { 20 }
            );
            assert!(out.ends_with("result: FAIL (1 of 1 checks failed: sample)\n"));
        }
    }
}
