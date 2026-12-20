use crate::data::Data;
use crate::product::split_row;
use configuration_domain::targets::{ARBITER, BLUEPRINT};
use shared_serialization_infrastructure::toml_edit::Item;
use shared_text_infrastructure::regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

static ALL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^all\s+[a-z]+").unwrap());
static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([a-z0-9_-]+)`").unwrap());
static GROUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"((?:`[a-z0-9_-]+`(?:,\s*)?)+):").unwrap());

fn ids(text: &str) -> BTreeSet<&str> {
    ID.captures_iter(text)
        .map(|c| c.get(1).unwrap().as_str())
        .collect()
}

fn names(values: BTreeSet<&str>) -> String {
    if values.is_empty() {
        "none".into()
    } else {
        values.into_iter().collect::<Vec<_>>().join(", ")
    }
}

pub(super) fn check(
    text: &str,
    fail: &mut Vec<String>,
    rules: &BTreeMap<&str, &Item>,
    registry: &[&str],
) -> Option<usize> {
    let (mut found, mut inside, mut checked) = (false, false, 0);
    for line in text.lines() {
        if !line.trim_start().starts_with('|') {
            inside = false;
            continue;
        }
        let cells = split_row(line);
        if cells.len() < 4 {
            continue;
        }
        let heading = |i: usize| cells[i].trim_matches(['`', '*', ' ']).to_ascii_lowercase();
        if heading(0) == "file" && heading(1) == "table" {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        let Some(id) = cells[0]
            .strip_prefix('`')
            .and_then(|s| s.strip_suffix('`'))
            .filter(|s| !s.is_empty() && !s.contains('`'))
        else {
            continue;
        };
        let Some(table) = cells[1]
            .strip_prefix("`[")
            .and_then(|s| s.strip_suffix("]`"))
            .filter(|s| !s.is_empty() && !s.contains(']'))
        else {
            continue;
        };
        found = true;
        if cells[2].contains("each `[[principles]]` row") {
            continue;
        }
        let bound = if ALL.is_match(&cells[2]) {
            registry.iter().copied().collect()
        } else {
            ids(&cells[2])
        };
        if bound.is_empty() {
            continue;
        }
        let Some(rule) = rules.get(id) else {
            fail.push(format!("{BLUEPRINT}: the inner-scope table names `{id}`, which is no rule_id under {ARBITER}/design-rules/"));
            continue;
        };
        let scope = rule.dig(table);
        if !scope.is_table_like() {
            fail.push(format!("{BLUEPRINT}: the inner-scope table row `{id}` names `[{table}]`, which the rule does not define"));
            continue;
        }
        let excluded: BTreeSet<_> = GROUP
            .find_iter(&cells[3])
            .flat_map(|m| ids(m.as_str()))
            .collect();
        let expected = scope
            .field("binds")
            .strings()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let except = scope
            .field("excludes")
            .entries()
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        for (verb, actual, rule) in [("binds", bound, expected), ("excludes", excluded, except)] {
            if actual != rule {
                fail.push(format!("{BLUEPRINT}: the inner-scope row `{id} [{table}]` {verb} {}, but the rule {verb} {} (MF-4)",names(actual),names(rule)));
            }
        }
        checked += 1;
    }
    if !found {
        fail.push(format!("{BLUEPRINT}: no inner-scope table (File | Table | binds | excludes) in section 7.2; the scope record must stay in step with the rules (MF-4)"));
    }
    found.then_some(checked)
}
