pub(crate) static FILL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\[\s*fill\s*\]").unwrap());
use super::{BTreeSet, Context, LazyLock, Regex, Report, count};
use crate::data::{Data, doc, quote};
use configuration_application::product::check_order;
use configuration_domain::product::{ONBOARDING, Step, plan_path, template};
use std::collections::BTreeMap;

pub fn onboarding_steps<'a>(ctx: &Context<'a>, problems: &mut Vec<String>) -> Vec<Step<'a>> {
    let data = doc(ctx, ONBOARDING);
    if data.is_none() {
        let reason = if ctx.files.contains_key(ONBOARDING)
            || ctx.citation_files.contains_key(ONBOARDING)
            || ctx.binary.contains(ONBOARDING)
        {
            "does not parse as TOML"
        } else {
            "missing (the bootstrap plan)"
        };
        problems.push(format!("{ONBOARDING}: {reason}"));
        return vec![];
    }
    let Some(rows) = data.field("steps").list().filter(|rows| !rows.is_empty()) else {
        problems.push(format!("{ONBOARDING}: no [[steps]] rows"));
        return vec![];
    };
    let mut valid = Vec::new();
    let mut numbers = BTreeMap::new();
    let mut files = BTreeMap::new();
    for (offset, row) in rows.into_iter().enumerate() {
        let index = offset + 1;
        let label = format!("{ONBOARDING} [[steps]] row {index}");
        if !row.is_table_like() {
            problems.push(format!("{label}: is not a table"));
            continue;
        }
        let number = match row.field("step").as_integer() {
            Some(n) if n > 0 => {
                if let Some(previous) = numbers.get(&n) {
                    problems.push(format!("{label}: step {n} is already row {previous}"));
                    None
                } else {
                    numbers.insert(n, index);
                    Some(n)
                }
            }
            _ => {
                problems.push(format!("{label}: step is not a positive integer"));
                None
            }
        };
        let [title, why] = ["title", "why"].map(|key| {
            row.field(key)
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    problems.push(format!("{label}: {key} is not a non-empty string"));
                    ""
                })
        });
        let listed = row
            .field("files")
            .list()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| {
                problems.push(format!(
                    "{label}: files is not a non-empty list of template paths"
                ));
                Vec::new()
            });
        let mut checked = Vec::new();
        for item in listed {
            let Some(path) = item.as_str().filter(|p| !p.trim().is_empty()) else {
                problems.push(format!(
                    "{label}: file entry {} is not a non-empty string",
                    item.repr()
                ));
                continue;
            };
            if let Err(error) = plan_path(path, &quote(path)) {
                problems.push(format!("{label}: {error}"));
                continue;
            }
            if let Some(step) = files.get(path) {
                problems.push(format!("{label}: {path} is already listed in step {step}"));
                continue;
            }
            files.insert(path, number.unwrap_or(index as i64));
            checked.push(path);
        }
        let needs_targets = row
            .field("needs_targets")
            .strings()
            .unwrap_or_else(|| {
                problems.push(format!(
                    "{label}: needs_targets is not a list of registry ids"
                ));
                Vec::new()
            })
            .into_iter()
            .map(str::trim)
            .collect();
        let after = row
            .field("after")
            .list()
            .and_then(|items| {
                items
                    .into_iter()
                    .map(|item| item.as_integer())
                    .collect::<Option<Vec<_>>>()
            })
            .unwrap_or_else(|| {
                problems.push(format!(
                    "{label}: after is not a list of earlier step numbers"
                ));
                Vec::new()
            });
        if let Some(step) = number {
            valid.push(Step {
                step,
                title,
                why,
                files: checked,
                needs_targets,
                after,
            });
        }
    }
    let mut known = ctx
        .targets
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if let Some(registry) = ctx.registry() {
        known.extend(registry.iter().map(|(key, _)| key));
    }
    check_order(&valid, &known, problems);
    valid.sort_by_key(|s| s.step);
    valid
}

pub(crate) fn linked(path: &str, links: &BTreeSet<&str>) -> bool {
    links.contains(path)
        || path
            .match_indices('/')
            .any(|(i, _)| links.contains(&path[..i]))
}

pub(crate) fn template_files<'a>(ctx: &Context<'a>) -> Vec<&'a str> {
    let mut expected = ctx
        .citation_files
        .keys()
        .copied()
        .chain(ctx.binary.iter().copied())
        .filter(|p| !linked(p, &ctx.links))
        .filter_map(|p| p.strip_prefix("templates/"))
        .filter(|p| template(p))
        .collect::<Vec<_>>();
    // The inventory enumerates files in each directory before its children.
    expected.sort_by_key(|path| path.rsplit_once('/').unwrap_or(("", path)));
    expected.dedup();
    expected
}
pub fn fill_markers(ctx: &Context<'_>) -> Report {
    let mut result = Report::new("fill-markers");
    let errors = &mut result.failures;
    let steps = onboarding_steps(ctx, errors);
    let listed = steps
        .iter()
        .flat_map(|s| s.files.iter().copied())
        .collect::<BTreeSet<_>>();
    let expected = template_files(ctx);
    for path in &expected {
        if !listed.contains(path) {
            errors.push(format!("templates/{path}: not listed in {ONBOARDING}"));
        }
    }
    for path in &listed {
        let name = format!("templates/{path}");
        if linked(&name, &ctx.escaping_links) {
            errors.push(format!("{ONBOARDING}: {path} leaves templates/"));
        } else if ctx.links.contains(name.as_str())
            || !ctx.citation_files.contains_key(name.as_str())
                && !ctx.binary.contains(name.as_str())
        {
            errors.push(format!(
                "{ONBOARDING}: {path} is listed but does not exist under templates/"
            ));
        }
    }
    for (path, error) in &ctx.app_errors {
        errors.push(format!("{path}: {error}"));
    }
    for path in &listed {
        if !ctx.app_errors.contains_key(path) && linked(path, &ctx.escaping_links) {
            errors.push(format!(
                "{path}: its real path leaves the app root, so check 17 never reads it"
            ));
        }
    }
    let (mut markers, mut files, mut scanned) = (0, 0, 0);
    for &path in &ctx.app_files {
        if linked(path, &ctx.escaping_links) {
            errors.push(format!(
                "{path}: its real path leaves the app root, so check 17 never reads it"
            ));
            continue;
        }
        let Some(text) = ctx
            .citation_files
            .get(path)
            .or_else(|| ctx.files.get(path))
            .filter(|_| !ctx.binary.contains(path) && !ctx.lossy.contains(path))
        else {
            errors.push(format!(
                "{path}: is not UTF-8 text, so check 17 cannot scan it for [fill]"
            ));
            continue;
        };
        scanned += 1;
        let before = markers;
        for (index, line) in text.lines().enumerate() {
            if FILL.is_match(line) {
                markers += 1;
                errors.push(format!(
                    "{path}:{}: [fill] left: {}",
                    index + 1,
                    line.trim().chars().take(120).collect::<String>()
                ));
            }
        }
        files += usize::from(markers > before);
    }
    result.summary = if errors.is_empty() {
        format!(
            "{} cover {}; no [fill] in {}",
            count(steps.len(), "step"),
            count(expected.len(), "template file"),
            count(scanned, "app file")
        )
    } else {
        format!(
            "{}: {}, {} in {}",
            count(errors.len(), "fill-marker problem"),
            count(steps.len(), "step"),
            count(markers, "[fill] marker"),
            count(files, "app file")
        )
    };
    result
        .notes
        .push("scanned config/ and product/ below the app root; stack/ is not scanned".into());
    result
}
