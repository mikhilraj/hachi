//! Render the ordered configuration reports with stable command-line exit codes.
use configuration_application::{
    REGISTRY, Report,
    options::{Bindings, Sections, Todo},
    targets::count,
};
use std::fmt::Write;

pub fn bindings(target: &str, result: Result<Bindings, String>) -> (u8, String, String) {
    let bindings = match result {
        Ok(value) => value,
        Err(message) => {
            return (
                2,
                String::new(),
                format!("check_config.py --binds: {message}\n"),
            );
        }
    };
    let mut text = format!(
        "check_config.py --binds {target} (registry: {REGISTRY})\nstatus {}; roots {}; languages {}; builds {}\n",
        bindings.status, bindings.roots, bindings.languages, bindings.builds
    );
    for (title, items) in [
        ("bound by", bindings.bound),
        ("excluded from", bindings.excluded),
        (
            "coverage cells owed (a cell per row, or a table, for each language)",
            bindings.owed,
        ),
    ] {
        writeln!(text, "\n{title} ({}):", items.len()).unwrap();
        for item in items {
            writeln!(text, "        {item}").unwrap();
        }
    }
    (0, text, String::new())
}

fn write_steps(text: &mut String, steps: &[(i64, String)], entries: &Sections) {
    for (number, title) in steps {
        if let Some(tasks) = entries.get(number) {
            writeln!(text, "step {number}  {title}").unwrap();
            for line in tasks {
                writeln!(text, "  {line}").unwrap();
            }
        }
    }
}

pub fn todo(result: Result<Todo, Vec<String>>, reports: &[Report]) -> (u8, String, String) {
    let Todo {
        root,
        steps,
        work,
        templates,
    } = match result {
        Ok(value) => value,
        Err(errors) => {
            return (
                2,
                String::new(),
                errors
                    .into_iter()
                    .map(|e| format!("check_config.py --todo: {e}\n"))
                    .collect(),
            );
        }
    };
    let mut text = format!("check_config.py --todo: fill order, app root {root}\n");
    write_steps(&mut text, &steps, &work.tasks);
    let items = work.tasks.values().map(Vec::len).sum::<usize>();
    let ran = count(work.steps_run, "step");
    if items == 0 {
        writeln!(text, "fill order: nothing left in {ran}").unwrap();
    }
    if !work.errors.is_empty() || !work.other.is_empty() {
        text.push_str("\ncheck failures:\n");
        write_steps(&mut text, &steps, &work.errors);
        if !work.other.is_empty() {
            text.push_str("other checks:\n");
            for line in &work.other {
                writeln!(text, "  {line}").unwrap();
            }
        }
    }
    let failed = reports
        .iter()
        .filter(|r| !r.passed())
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>();
    let summary = format!(
        "{} of {} checks passed",
        reports.len() - failed.len(),
        reports.len()
    );
    let status = if items > 0 || !failed.is_empty() {
        let left = if items == 0 {
            "no fill left".to_owned()
        } else {
            format!(
                "{} left in {}",
                count(items, "item"),
                count(work.tasks.len(), "step")
            )
        };
        let suffix = if failed.is_empty() {
            String::new()
        } else {
            format!(" (failed: {})", failed.join(", "))
        };
        writeln!(text, "todo: {left}; {summary}{suffix}").unwrap();
        1
    } else {
        writeln!(
            text,
            "todo: nothing left ({ran}, {}; {summary})",
            count(templates, "template file")
        )
        .unwrap();
        0
    };
    (status, text, String::new())
}
