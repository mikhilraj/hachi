//! Adapt the stack and app inventory to the checks that consume decision rows.
use crate::context::Context;
use configuration_domain::product::decision_id;
pub use configuration_domain::product::{DECISIONS_FILES, Rows};

/// Preserve source lines while blanking fenced and indented examples.
pub fn markdown_lines(text: &str) -> Vec<&str> {
    let mut closing = None;
    text.lines()
        .map(|line| {
            let body = line.trim_start_matches(' ');
            if line.len() - body.len() >= 4 || body.starts_with('\t') {
                return "";
            }
            if let Some((ch, width)) = closing {
                let tail = body.trim_end_matches([' ', '\t']);
                if tail.len() >= width && tail.trim_start_matches(ch).is_empty() {
                    closing = None;
                }
                return "";
            }
            if let Some(ch @ ('`' | '~')) = body.chars().next() {
                let width = body.len() - body.trim_start_matches(ch).len();
                if width >= 3 {
                    closing = Some((ch, width));
                    return "";
                }
            }
            line
        })
        .collect()
}

/// Split only unescaped pipes. Empty end cells are significant inside an outer pair of pipes.
pub fn split_row(line: &str) -> Vec<String> {
    let text = line.trim();
    let text = text.strip_prefix('|').unwrap_or(text);
    let text = if text.ends_with("\\|") {
        text
    } else {
        text.strip_suffix('|').unwrap_or(text)
    };
    let mut cells = Vec::new();
    let mut start = 0;
    for (at, _) in text.match_indices('|') {
        if !text[..at].ends_with('\\') {
            cells.push(text[start..at].trim().to_owned());
            start = at + 1;
        }
    }
    cells.push(text[start..].trim().to_owned());
    cells
}

fn separator(cell: &str) -> bool {
    let cell = cell.strip_prefix(':').unwrap_or(cell);
    let cell = cell.strip_suffix(':').unwrap_or(cell);
    !cell.is_empty() && cell.bytes().all(|b| b == b'-')
}

pub fn ledger_rows<'a>(ctx: &Context<'a>, relative: &str) -> Option<Rows<'a>> {
    parse_rows(ctx, relative, &mut Vec::new())
}

fn parse_rows<'a>(ctx: &Context<'a>, relative: &str, errors: &mut Vec<String>) -> Option<Rows<'a>> {
    let product = relative.starts_with("product/");
    if product && !ctx.app_files.contains(relative) {
        return None;
    }
    if ctx.binary.contains(relative)
        || ctx.lossy.contains(relative)
        || ctx.escaping_links.contains(relative)
    {
        return None;
    }
    let text = *ctx.files.get(relative)?;
    let mut rows = Rows::new();
    let mut previous = 0;
    let mut in_table = false;
    let mut has_table = false;
    for (index, line) in markdown_lines(text).into_iter().enumerate() {
        let number = index + 1;
        let cells = split_row(line);
        let id = &cells[0];
        if cells.len() < 2
            && !(in_table
                && line
                    .match_indices('|')
                    .any(|(i, _)| !line[..i].ends_with('\\')))
        {
            in_table = false;
        } else if cells.len() >= 2
            && previous == cells.len()
            && cells.iter().all(|cell| separator(cell))
        {
            in_table = true;
            has_table = true;
        } else if (in_table || !product || number == 1) && decision_id(id) {
            in_table = true;
            rows.entry(id.clone()).or_default().push((number, line));
        } else if in_table && product {
            errors.push(format!(
                "{relative}:{number}: invalid decision id {} (expected P-n or a moved L-n)",
                crate::data::quote(id)
            ));
        }
        previous = cells.len();
    }
    if product && !has_table {
        errors.push(format!("{relative}: missing Markdown decision table"));
    }
    Some(rows)
}

use configuration_application::{product::validate_ledger, targets::count};
use configuration_domain::report::Report;
use shared_text_infrastructure::regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

pub fn ledger(ctx: &Context<'_>) -> Report {
    static FILLS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bfills?\s+([LS]-\d+)\b").unwrap());
    let mut result = Report::new("ledger");
    let rows = DECISIONS_FILES.map(|path| parse_rows(ctx, path, &mut result.failures));
    for (path, rows) in DECISIONS_FILES.iter().zip(&rows) {
        if rows.is_none() {
            result
                .failures
                .push(format!("{path}: missing or not readable as UTF-8 text"));
        }
    }
    let [stack, product] = rows.map(Option::unwrap_or_default);
    let mut fills = Vec::new();
    for (id, entries) in product.iter().filter(|(id, _)| id.starts_with("P-")) {
        for (_, line) in entries {
            for capture in FILLS.captures_iter(line) {
                fills.push((id.clone(), capture[1].to_owned()));
            }
        }
    }
    validate_ledger(
        &ctx.targets,
        &stack,
        &product,
        &ctx.citation_files,
        &ctx.app_files,
        &fills,
        &mut result,
    );
    result
}

pub fn overrides(ctx: &Context<'_>) -> Report {
    use crate::rules::{collect_rule_id, collect_rule_ids, product_compliance_row_ids};
    use configuration_domain::product::SUBFOLDERS;
    let mut result = Report::new("overrides");
    let mut seen = BTreeSet::new();
    let mut files = 0;
    let errors = &mut result.failures;
    for &path in ctx.files.keys() {
        let Some(relative) = path.strip_prefix("product/overrides/") else {
            continue;
        };
        files += 1;
        let Some((target, under)) = relative.split_once('/') else {
            errors.push(format!("{path}: not overrides/<target>/<path under the target> (product/overrides/<target>/<path> is the shape)"));
            continue;
        };
        if !ctx.targets.iter().any(|t| t == target) {
            errors.push(format!(
                "{path}: override for '{target}', which is not an active registered target"
            ));
            continue;
        }
        seen.insert(target);
        let suffix = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|s| !s.is_empty());
        if suffix != Some("toml") {
            errors.push(format!(
                "{path}: an override is a .toml rule file, not a {}",
                suffix.map_or_else(|| "file".to_owned(), |s| format!(".{s}"))
            ));
            continue;
        }
        if !under.split_once('/').is_some_and(|(folder, _)| {
            let root = format!("{target}/{folder}");
            SUBFOLDERS.contains(&folder)
                && ctx.stack_dirs.contains(root.as_str())
                && !ctx.links.contains(root.as_str())
        }) {
            errors.push(format!(
                "{path}: does not mirror a valid stack path shape under {target}/ (one of {})",
                SUBFOLDERS.join(", ")
            ));
            continue;
        }
        let Some(doc) = ctx.toml.get(path) else {
            errors.push(format!("{path}: does not parse as a TOML file"));
            continue;
        };
        let Some(id) = collect_rule_id(path, doc, errors) else {
            errors.push(format!(
                "{path}: no [metadata] rule_id (every override carries one)"
            ));
            continue;
        };
        if let Some(paths) = collect_rule_ids(ctx, target).0.get(&id)
            && paths.len() > 1
        {
            errors.push(format!(
                "{path}: rule_id \"{id}\" is not unique within {target}: {}",
                paths.join(", ")
            ));
        }
        if !product_compliance_row_ids(ctx, target).contains(&id) {
            errors.push(format!(
                "{path}: rule_id \"{id}\" has no row in product/compliance/{target}.md"
            ));
        }
    }
    result.summary = if !errors.is_empty() {
        format!(
            "{} in {}",
            count(errors.len(), "override problem"),
            count(files, "override file")
        )
    } else if files == 0 {
        "no product overrides".to_owned()
    } else {
        format!(
            "{} over {}: every path mirrors a stack shape, every rule_id is unique, every compliance row is present",
            count(files, "override"),
            count(seen.len(), "target")
        )
    };
    result
}
mod confirmations;
pub use confirmations::confirm_markers;
pub(crate) mod fill;
pub use fill::{fill_markers, onboarding_steps};
mod references;
pub use references::data_refs;
mod inventories;
