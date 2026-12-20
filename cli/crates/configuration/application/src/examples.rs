//! Check independent products concurrently. Only failures contribute to
//! check 18. Report order is always inventory order, including on one core.
use crate::{Report, targets::count};
use std::thread;

pub fn collect(
    names: &[&str],
    report: &mut Report,
    check: impl Fn(&str) -> Vec<Report> + Sync,
) -> usize {
    // Extra workers each construct an app view of the same parsed stack.
    let width = thread::available_parallelism().map_or(1, |n| n.get().min(4));
    collect_with_width(names, report, check, width)
}

fn collect_with_width(
    names: &[&str],
    report: &mut Report,
    check: impl Fn(&str) -> Vec<Report> + Sync,
    width: usize,
) -> usize {
    let mut checks = 0;
    let mut record = |name: &str, rows: Vec<Report>| {
        let before = report.failures.len();
        checks += rows.len();
        for row in rows {
            report.failures.extend(
                row.failures
                    .into_iter()
                    .map(|issue| format!("{name}: {}: {issue}", row.name)),
            );
        }
        let n = report.failures.len() - before;
        report.notes.push(if n == 0 {
            format!("{name}: every check passes as an app root")
        } else {
            format!("{name}: {}", count(n, "problem"))
        });
    };
    for group in names.chunks(width) {
        let Some((&first, rest)) = group.split_first() else {
            continue;
        };
        thread::scope(|scope| {
            let workers = rest
                .iter()
                .map(|name| thread::Builder::new().spawn_scoped(scope, || check(name)))
                .collect::<Vec<_>>();
            record(first, check(first));
            for (name, worker) in rest.iter().zip(workers) {
                let rows = match worker {
                    Ok(handle) => handle
                        .join()
                        .unwrap_or_else(|e| std::panic::resume_unwind(e)),
                    Err(_) => check(name),
                };
                record(name, rows);
            }
        });
    }
    checks
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_last_batch_and_multiple_errors_preserve_every_result() {
        let run = |width| {
            let mut report = Report::new("examples");
            let n = collect_with_width(
                &["a", "b", "c", "d", "e"],
                &mut report,
                |name| {
                    let mut row = Report::new("case");
                    if name != "b" {
                        row.failures = vec!["one".into(), "two".into()];
                    }
                    vec![row, Report::new("pass")]
                },
                width,
            );
            assert_eq!(n, 10);
            assert_eq!(report.notes.len(), 5);
            assert_eq!(report.failures.len(), 8);
            assert_eq!(report.failures[2], "c: case: one");
            report
        };
        assert_eq!(run(1), run(4));
    }
}
