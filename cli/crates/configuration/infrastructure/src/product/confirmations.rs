use super::{Context, DECISIONS_FILES, LazyLock, Regex, Report, count, ledger_rows, split_row};
use configuration_application::product::ranked;
use configuration_domain::product::{
    confirmation::{cited, visible},
    example_app,
};
use shared_architecture_domain::gates;
use std::collections::BTreeMap;

fn statuses(ctx: &Context<'_>, path: &str) -> BTreeMap<String, String> {
    ledger_rows(ctx, path)
        .unwrap_or_default()
        .into_iter()
        .map(|(id, rows)| {
            let status = split_row(rows[0].1).into_iter().nth(4).unwrap_or_default();
            (id, status)
        })
        .collect()
}

pub fn confirm_markers(ctx: &Context<'_>) -> Report {
    static MARKER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\x5bconfirm\b[^\]]*\]|\(confirm\)|\(confirm,\s*Q\d+\)").unwrap()
    });
    let mut result = Report::new("confirm-markers");
    let [stack, product] = DECISIONS_FILES.map(|path| statuses(ctx, path));
    let mut markers = 0;
    let mut files = 0;
    let mut counts = BTreeMap::<String, usize>::new();
    for (&path, &source) in &ctx.citation_files {
        let in_stack = !ctx.app_files.contains(path);
        if in_stack && example_app(path)
            || !in_stack && !path.starts_with("product/")
            || path.starts_with("_blueprints/")
            || path.starts_with("product/_blueprints/")
            || DECISIONS_FILES.contains(&path)
            || matches!(
                path,
                "STACK.md" | "templates/onboarding.toml" | "scripts/check_config.py"
            )
        {
            continue;
        }
        // A whole-file miss rules out every individual line. A match can
        // span lines, so confirm it using the original line-level rules.
        if !MARKER.is_match(source) {
            continue;
        }
        let before = markers;
        for (index, line) in source.lines().enumerate() {
            if !MARKER.is_match(line) {
                continue;
            }
            let starts = MARKER
                .find_iter(line)
                .map(|m| m.start())
                .collect::<Vec<_>>();
            let view = visible(line, &starts);
            let ranges = MARKER
                .find_iter(&view)
                .map(|m| m.range())
                .collect::<Vec<_>>();
            for (i, range) in ranges.iter().enumerate() {
                markers += 1;
                let ids = cited(&view, &ranges, i);
                let label = format!(
                    "{path}:{}: marker {} cites",
                    index + 1,
                    crate::data::quote(&view[range.clone()])
                );
                if ids.is_empty() {
                    result.failures.push(format!("{label} no ledger row"));
                }
                for id in ids {
                    *counts.entry(id.to_owned()).or_default() += 1;
                    let state = if in_stack {
                        stack.get(id)
                    } else {
                        product.get(id).or_else(|| stack.get(id))
                    };
                    if in_stack
                        && (id.starts_with("P-") || state.is_none() && product.contains_key(id))
                    {
                        result.failures.push(format!("{label} product row {id} in a stack file (a stack file cites only stack rows)"));
                    } else if let Some(state) = state {
                        if !state.eq_ignore_ascii_case("confirm-later") {
                            result.failures.push(format!("{label} {id}, a {state} row"));
                        }
                    } else {
                        result
                            .failures
                            .push(format!("{label} {id}, which is not a row of either ledger"));
                    }
                }
            }
        }
        files += usize::from(markers > before);
    }
    result.summary = if result.failures.is_empty() {
        format!(
            "{} in {}: every marker cites a confirm-later row of its ledger",
            count(markers, "marker"),
            count(files, "file")
        )
    } else {
        format!(
            "{} in {}: every marker must cite a confirm-later row",
            count(result.failures.len(), "marker problem"),
            count(files, "file")
        )
    };
    if !counts.is_empty() {
        result.notes.push(format!(
            "rows cited: {}",
            ranked(&counts.iter().map(|(k, &n)| (k.as_str(), n)).collect(), 12)
        ));
    }
    let legacy_checker = if ctx.citation_files.contains_key(gates::PATH) {
        ""
    } else {
        ", stack/scripts/check_config.py"
    };
    result.notes.push(format!(
        "not scanned: stack/_blueprints/, product/_blueprints/, STACK.md, templates/onboarding.toml{legacy_checker} and the two ledgers"
    ));
    result
}
