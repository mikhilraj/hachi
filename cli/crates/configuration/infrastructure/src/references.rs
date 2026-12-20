//! Validate typed document references against one app's logical file index.
use crate::{
    context::{Context, Document},
    data::{self, Data, find, resolve},
};
use configuration_application::{
    references::Totals,
    targets::{count, inactive_note},
};
use configuration_domain::{
    references::{State, anchor, comment_template, rule_owner},
    report::Report,
    targets::ARBITER,
};
use shared_serialization_infrastructure::toml_edit::Item;
use std::collections::{BTreeMap, BTreeSet};

pub fn toml_parse(ctx: &Context<'_>) -> Report {
    let mut result = Report::new("toml-parse");
    let mut counts = BTreeMap::<_, usize>::new();
    for path in ctx.files.keys().filter(|p| p.ends_with(".toml")) {
        *counts.entry(path.split('/').next().unwrap()).or_default() += 1;
    }
    result.failures.extend(
        ctx.toml_errors
            .iter()
            .map(|(path, message)| format!("{path}: {message}")),
    );
    let total = count(counts.values().sum(), "TOML file");
    result.summary = if result.passed() {
        let parts = counts
            .iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "{total} parse ({})",
            if parts.is_empty() {
                "none found"
            } else {
                &parts
            }
        )
    } else {
        format!("{} of {total} fail to parse", result.failures.len())
    };
    result
}

pub(crate) fn enabled(active: &Option<BTreeSet<&str>>, target: &str) -> bool {
    target == ARBITER || active.as_ref().is_none_or(|a| a.contains(target))
}

pub(crate) fn add_skipped(ctx: &Context<'_>, active: &Option<BTreeSet<&str>>, result: &mut Report) {
    if let Some(note) = inactive_note(active, &ctx.generated, &ctx.targets) {
        result.notes.push(note);
    }
}

pub(crate) fn state<'a>(ctx: &Context<'_>, path: Option<&'a str>, dir: bool) -> State<'a> {
    let Some(path) = path else {
        return State::Outside;
    };
    let present = if dir {
        path.is_empty() || ctx.dirs.contains(path)
    } else {
        ctx.citation_files.contains_key(path) || ctx.app_files.contains(path)
    };
    if present {
        return State::Found;
    }
    if ctx.links.contains(path) {
        return State::Missing;
    }
    if let Some(target) = ctx.target_of(path)
        && !ctx.generated.contains(target)
    {
        return State::Pending(target);
    }
    State::Missing
}

fn target_docs<'a>(ctx: &'a Context<'_>) -> impl Iterator<Item = (&'a str, &'a str, &'a Document)> {
    ctx.toml.iter().filter_map(|(&path, &doc)| {
        let owner = rule_owner(path)?;
        ctx.targets
            .iter()
            .any(|t| t == owner)
            .then_some((owner, path, doc))
    })
}

fn value_type(v: &Item) -> &'static str {
    if v.is_table_like() {
        "dict"
    } else if v.is_array() || v.is_array_of_tables() {
        "list"
    } else if v.is_integer() {
        "int"
    } else if v.is_float() {
        "float"
    } else if v.is_bool() {
        "bool"
    } else {
        "datetime"
    }
}

fn definitions(ctx: &Context<'_>, report: &mut Report) {
    const DEFINITION: &str = "_cross_target/design-rules/comments/cross-language-comments.toml";
    let mut copies = 0;
    for target in ctx.generated_targets() {
        for (path, doc) in ctx
            .tomls_under(target)
            .filter(|(p, _)| p.ends_with("/none-vs-na.toml"))
        {
            copies += 1;
            let read = doc.as_item().dig("cross_cutting.must_read");
            if !read
                .list()
                .unwrap_or_else(|| vec![read])
                .iter()
                .filter_map(|v| v.as_str())
                .any(|entry| resolve(path, entry).as_deref() == Some(DEFINITION))
            {
                report.failures.push(format!(
                    "{path}: does not cite {DEFINITION}, the one None-versus-N/A definition (X-22)"
                ));
            }
            let mut extra = doc
                .iter()
                .map(|(k, _)| k)
                .filter(|k| !matches!(*k, "cross_cutting" | "local_notes" | "example"))
                .collect::<Vec<_>>();
            extra.sort();
            if !extra.is_empty() {
                report.failures.push(format!("{path}: restates the shared None-versus-N/A rule in {}; the copy keeps only [cross_cutting] must_read, [local_notes] and [example] (X-22)",extra.join(", ")));
            }
            if doc.as_item().field("local_notes").entries().is_empty() {
                report
                    .failures
                    .push(format!("{path}: [local_notes] is missing or empty"));
            }
        }
    }
    if copies > 0 {
        report.notes.push(format!(
            "{copies} none-vs-na copies cite the one definition and keep only [local_notes]"
        ));
    }
}

pub fn citations(ctx: &Context<'_>) -> Report {
    let mut report = Report::new("citations");
    let active = data::active(ctx);
    let mut totals = Totals::default();
    for (_, path, doc) in target_docs(ctx).filter(|(t, _, _)| enabled(&active, t)) {
        for key in ["inherit_from", "must_read"] {
            for (field, value) in find(doc.as_item(), key) {
                for v in value.list().unwrap_or_else(|| vec![value]) {
                    totals.entries += 1;
                    let Some(entry) = v.as_str() else {
                        report.failures.push(format!(
                            "{path}: {field} holds a {}, not a path string",
                            value_type(v)
                        ));
                        continue;
                    };
                    if !entry.ends_with(".toml") {
                        report.failures.push(format!("{path}: {field} entry \"{entry}\" is not a .toml path (a bare rule_id or half path; _cross_target.md section 7.2 citation form)"));
                        continue;
                    }
                    let resolved = resolve(path, entry);
                    let optional = anchor(entry)
                        .is_some_and(|p| p.starts_with("product/overrides/"))
                        && resolved.is_some();
                    totals.record(
                        state(ctx, resolved.as_deref(), false),
                        optional,
                        &format!("{path}: {field} \"{entry}\""),
                        &mut report,
                    );
                }
            }
        }
    }
    definitions(ctx, &mut report);
    totals.finish(
        &mut report,
        "no inherit_from or must_read entries in the generated folders",
        "inherit_from/must_read entry",
    );
    add_skipped(ctx, &active, &mut report);
    report
}

pub fn comment_refs(ctx: &Context<'_>) -> Report {
    let mut report = Report::new("comment-refs");
    let active = data::active(ctx);
    let mut totals = Totals::default();
    for target in ctx.generated_targets().filter(|t| enabled(&active, t)) {
        let base = format!("{target}/");
        let rules = ctx
            .tomls_under(&format!("{target}/code-structures"))
            .chain(ctx.tomls_under(&format!("product/overrides/{target}/code-structures")));
        for (path, doc) in rules {
            for (field, value) in find(doc.as_item(), "comment_structure_ref") {
                totals.entries += 1;
                let Some(reference) = value.as_str() else {
                    report
                        .failures
                        .push(format!("{path}: {field} is not a string"));
                    continue;
                };
                if reference.trim().is_empty() {
                    report
                        .failures
                        .push(format!("{path}: {field} names no folder"));
                    continue;
                }
                let mut tried = resolve(&base, reference).into_iter().collect::<Vec<_>>();
                if let Some(short) =
                    comment_template(path, reference).and_then(|s| resolve(&base, &s))
                {
                    tried.push(short);
                }
                let label = format!("{path}: {field} \"{reference}\"");
                let states = tried
                    .iter()
                    .map(|p| state(ctx, Some(p), true))
                    .collect::<Vec<_>>();
                if states.contains(&State::Found) {
                    totals.resolved += 1;
                } else if tried
                    .iter()
                    .any(|p| ctx.citation_files.contains_key(p.as_str()))
                {
                    report
                        .failures
                        .push(format!("{label} names a file, not a folder"));
                } else if states.iter().any(|s| matches!(s, State::Pending(_))) {
                    report
                        .pending
                        .push(format!("{label} points into a folder not generated yet"));
                } else {
                    let names = tried
                        .iter()
                        .map(|name| format!("{name}/"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    report.failures.push(format!(
                        "{label} does not resolve to a folder (tried {})",
                        if names.is_empty() {
                            "nothing inside the config root"
                        } else {
                            &names
                        }
                    ));
                }
            }
        }
    }
    totals.finish(
        &mut report,
        "no comment_structure_ref in the generated code-structures",
        "comment_structure_ref value",
    );
    add_skipped(ctx, &active, &mut report);
    report
}

pub fn includes(ctx: &Context<'_>) -> Report {
    let mut report = Report::new("includes");
    let mut totals = Totals::default();
    for (_, path, doc) in target_docs(ctx) {
        for (field, sections) in find(doc.as_item(), "sections") {
            for (index, row) in sections.list().unwrap_or_default().iter().enumerate() {
                if row.field("type").as_str() != Some("include") {
                    continue;
                }
                totals.entries += 1;
                let label = format!("{path}: {field}[{index}]");
                let Some(value) = row.field("path").as_str().filter(|p| !p.trim().is_empty())
                else {
                    report
                        .failures
                        .push(format!("{label}: include entry has no path"));
                    continue;
                };
                let resolved = resolve(path, value);
                totals.record(
                    state(ctx, resolved.as_deref(), false),
                    false,
                    &format!("{label} \"{value}\""),
                    &mut report,
                );
            }
        }
    }
    totals.finish(
        &mut report,
        "no [[sections]] include entries declared in the generated folders",
        "include entry",
    );
    report
}
