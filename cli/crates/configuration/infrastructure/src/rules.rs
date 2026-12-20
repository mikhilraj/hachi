//! Source-preserving rule metadata, Markdown compliance rows and provider words.
use crate::{
    context::{Context, Document},
    data::{self, Data, doc, quote},
    product::{markdown_lines, split_row},
};
use configuration_domain::report::Report;
use shared_text_infrastructure::regex::{RegexBuilder, escape};
use std::collections::{BTreeMap, BTreeSet};
mod compliance;
mod names;
pub use compliance::compliance_rows;
pub use names::literal_names;

pub fn rule_ids(ctx: &Context<'_>) -> Report {
    let active = data::active(ctx);
    let selected = ctx
        .generated_targets()
        .filter(|target| crate::references::enabled(&active, target))
        .map(|t| {
            let (ids, errors) = collect_rule_ids(ctx, t);
            (t, ids, errors)
        })
        .collect::<Vec<_>>();
    let mut report = configuration_application::rules::unique(
        &selected,
        ctx.generated
            .contains(configuration_domain::targets::ARBITER),
    );
    crate::references::add_skipped(ctx, &active, &mut report);
    report
}

pub fn collect_rule_id(path: &str, doc: &Document, problems: &mut Vec<String>) -> Option<String> {
    let item = doc.get("metadata")?.get("rule_id")?;
    if let Some(id) = item.as_str().filter(|id| !id.trim().is_empty()) {
        Some(id.to_owned())
    } else {
        problems.push(format!(
            "{path}: [metadata] rule_id is not a non-empty string"
        ));
        None
    }
}

pub fn collect_rule_ids(
    ctx: &Context<'_>,
    target: &str,
) -> (BTreeMap<String, Vec<String>>, Vec<String>) {
    let mut ids = BTreeMap::<String, Vec<String>>::new();
    let mut problems = Vec::new();
    for base in [
        format!("{target}/design-rules"),
        format!("product/overrides/{target}"),
    ] {
        for (path, doc) in ctx.tomls_under(&base) {
            if let Some(id) = collect_rule_id(path, doc, &mut problems) {
                ids.entry(id).or_default().push(path.to_owned());
            }
        }
    }
    (ids, problems)
}

/// Read only body rows under a Rule ID header and matching separator.
/// Code samples and escaped pipes never start tables.
fn rows(text: &str) -> impl Iterator<Item = (usize, String, String)> + '_ {
    let mut header = None;
    let mut body = false;
    markdown_lines(text)
        .into_iter()
        .enumerate()
        .filter_map(move |(index, line)| {
            if !line
                .match_indices('|')
                .any(|(i, _)| !line[..i].ends_with('\\'))
            {
                header = None;
                body = false;
                return None;
            }
            let cells = split_row(line);
            let first = cells.first()?;
            if first
                .trim_matches(['*', ' ', '`'])
                .eq_ignore_ascii_case("rule id")
            {
                header = Some(cells.len());
                body = false;
                return None;
            }
            if let Some(n) = header.take() {
                body = n == cells.len()
                    && cells.iter().all(|c| {
                        let s = c.strip_prefix(':').unwrap_or(c);
                        let s = s.strip_suffix(':').unwrap_or(s);
                        !s.is_empty() && s.bytes().all(|b| b == b'-')
                    });
                return None;
            }
            if !body {
                return None;
            }
            let id = first.replace(['*', '`'], "");
            let id = id.trim();
            let id = if id.ends_with(')') {
                id.split_once('(').map_or(id, |p| p.0.trim())
            } else {
                id
            };
            Some((index + 1, id.to_owned(), cells[1..].join(" | ")))
        })
}

pub fn product_compliance_row_ids(ctx: &Context<'_>, target: &str) -> BTreeSet<String> {
    let path = format!("product/compliance/{target}.md");
    if !ctx.app_files.contains(path.as_str()) {
        return BTreeSet::new();
    }
    ctx.files
        .get(path.as_str())
        .into_iter()
        .flat_map(|text| rows(text))
        .map(|(_, id, _)| id)
        .collect()
}

pub(super) fn fill_marked(ctx: &Context<'_>, path: &str, key: &str) -> bool {
    ctx.app_files.contains(path)
        && ctx.files.get(path).is_some_and(|text| {
            text.lines()
                .any(|line| line.contains(key) && line.to_ascii_lowercase().contains("[fill]"))
        })
}

pub fn provider_words(ctx: &Context<'_>, result: &mut Report) -> (Vec<String>, String, bool) {
    const FILE: &str = "product/contracts/providers.toml";
    let source = format!("{FILE} [grep_patterns]");
    let mut words = Vec::new();
    if let Some(list) = doc(ctx, FILE).dig("grep_patterns.provider_words").list() {
        let mut values = Vec::new();
        data::strings(
            doc(ctx, "product/features/feature-scope.toml").field("features"),
            "",
            &mut values,
        );
        for item in list {
            if !item
                .as_str()
                .is_some_and(|s| !s.is_empty() && s.trim() == s)
            {
                result.failures.push(format!(
                    "{source}: invalid provider_words entry {}",
                    item.repr()
                ));
            }
            let Some(word) = item
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.to_ascii_lowercase().contains("[fill]"))
            else {
                continue;
            };
            words.push(word.to_owned());
            let Ok(pattern) =
                RegexBuilder::new(&format!(r"(?:^|[^\w]){}(?:$|[^\w])", escape(word)))
                    .case_insensitive(true)
                    .build()
            else {
                result
                    .failures
                    .push(format!("{source}: provider word too long to match"));
                continue;
            };
            if !values
                .iter()
                .any(|(_, s)| s.as_str().is_some_and(|s| pattern.is_match(s)))
            {
                result.failures.push(format!(
                    "{source}: provider word {} is unused by any feature",
                    quote(word)
                ));
            }
        }
    }
    let filled = words.is_empty() && fill_marked(ctx, FILE, "provider_words");
    (words, source, filled)
}

#[cfg(test)]
mod tests {
    #[test]
    fn aligned_compliance_table_and_indented_example() {
        let table = "Rule ID | File\n:--|--:\nunknown | bad.toml";
        assert_eq!(
            super::rows(table).collect::<Vec<_>>(),
            [(3, "unknown".into(), "bad.toml".into())]
        );
        let code = table
            .lines()
            .map(|line| format!("    {line}\n"))
            .collect::<String>();
        assert!(super::rows(&code).next().is_none());
    }
}
