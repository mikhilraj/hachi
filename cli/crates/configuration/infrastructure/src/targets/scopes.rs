//! Verify file and nested scope verdicts, evidence, and language coverage.
mod blueprint;
mod citations;
pub(crate) mod coverage;
use crate::context::Context;
use crate::data::{Data, doc, find};
use citations::Known;
use configuration_application::targets::count;
use configuration_domain::{
    report::Report,
    targets::{ARBITER, BLUEPRINT, INDEX},
};
use shared_serialization_infrastructure::toml_edit::Item;
use std::collections::{BTreeMap, BTreeSet};

const REQUIRED: &[&str] = &[
    "model-opacity",
    "model-opacity:grep_patterns",
    "security-privacy",
    "redaction",
    "cross-workspace-owners",
    "cross-workspace-owners:banned.any_client",
    "cross-workspace-owners:banned.single_client_path",
    "cross-workspace-owners:banned.model_provider",
];

fn critical(ctx: &Context<'_>, fail: &mut Vec<String>) -> BTreeSet<String> {
    let mut result: BTreeSet<_> = REQUIRED.iter().map(|s| s.to_string()).collect();
    if let Some(values) = doc(ctx, INDEX)
        .dig("scope_convention.safety_critical")
        .strings()
    {
        for entry in REQUIRED {
            if !values.contains(entry) {
                fail.push(format!(
                    "{INDEX} [scope_convention] safety_critical: \"{entry}\" is missing (L-110 (3))"
                ));
            }
        }
        result.extend(values.into_iter().map(str::to_owned));
    } else {
        fail.push(format!(
            "{INDEX}: no [scope_convention] safety_critical list (_cross_target.md section 7.2.1)"
        ));
    }
    result
}

pub(crate) fn inner<'a>(item: &'a Item, trail: &str, out: &mut Vec<(String, String, &'a Item)>) {
    for (key, value) in item.entries() {
        if key == "excludes" || (trail.is_empty() && key == "metadata") {
            continue;
        }
        let here = if trail.is_empty() {
            key.into()
        } else {
            format!("{trail}.{key}")
        };
        let list = value.list();
        let array = list.is_some();
        for (i, table) in list.unwrap_or_else(|| vec![value]).into_iter().enumerate() {
            if !table.is_table_like() {
                continue;
            }
            let location = if array {
                format!("{here}[{i}]")
            } else {
                here.clone()
            };
            if table.get("binds").is_some() || table.field("excludes").is_table_like() {
                let label = if array && let Some(id) = table.field("id").as_str() {
                    format!("{location} ({id})")
                } else {
                    location.clone()
                };
                out.push((location.clone(), label, table));
            }
            inner(table, &location, out);
        }
    }
}

fn pair<'a>(
    fail: &mut Vec<String>,
    label: &str,
    table: &'a Item,
    universe: &[&str],
    known: &Known<'_>,
    critical: Option<&str>,
    file: bool,
) -> Vec<&'a str> {
    let binds = table.field("binds");
    if binds.is_none() {
        fail.push(format!("{label}: no binds (every scope names the targets it binds; _cross_target.md section 7.2.1)"));
        return vec![];
    }
    let Some(binds) = binds.strings() else {
        fail.push(format!("{label}: binds is not a list of registry ids"));
        return vec![];
    };
    let excludes = table.field("excludes");
    if excludes.is_none() {
        fail.push(format!(
            "{label}: no excludes table (write excludes = {{}} when the scope excludes none)"
        ));
    } else if !excludes.is_table_like() {
        fail.push(format!(
            "{label}: excludes is not a table of registry id = reason"
        ));
    }
    let bound: BTreeSet<_> = binds.iter().copied().collect();
    let excluded: BTreeSet<_> = excludes.entries().into_iter().map(|(k, _)| k).collect();
    if bound.contains("all") || excluded.contains("all") {
        fail.push(format!(
            "{label}: \"all\" is not a registry id; name every target (L-110)"
        ));
    }
    for target in &bound {
        if binds.iter().filter(|t| *t == target).count() > 1 {
            fail.push(format!("{label}: binds names {target} twice"));
        }
    }
    for target in bound.intersection(&excluded) {
        fail.push(format!("{label}: {target} is both bound and excluded"));
    }
    let scope = if file {
        "the registry"
    } else {
        "its file's binds"
    };
    for target in bound.union(&excluded) {
        if *target != "all" && !universe.contains(target) {
            fail.push(format!("{label}: names {target}, which is not in {scope}"));
        }
    }
    for target in universe {
        if !bound.contains(target) && !excluded.contains(target) {
            fail.push(format!(
                "{label}: no verdict for {target} (bind it, or exclude it with a cited reason)"
            ));
        }
    }
    if bound.len() < 2 {
        fail.push(format!("{label}: binds {}; a scope binds at least two targets, and a one-target rule lives in that target's folder (_cross_target.md section 1)",count(bound.len(),"target")));
    }
    for (target, reason) in excludes.entries() {
        if let Some(reason) = reason.as_str().filter(|s| !s.trim().is_empty()) {
            known.validate(fail, label, target, reason, critical);
        } else {
            fail.push(format!(
                "{label}: the reason for excluding {target} is empty"
            ));
        }
    }
    binds.into_iter().filter(|t| universe.contains(t)).collect()
}

pub fn scopes(ctx: &Context<'_>) -> Report {
    let mut result = Report::new("scopes");
    let Some(registry) = ctx.registry() else {
        if ctx.generated.contains(ARBITER) {
            result.summary="skipped: the target registry does not parse or has no [targets] (see the registry check)".into();
        } else {
            result.summary = "pending (_cross_target not generated yet)".into();
            result.pending.push("the binds/excludes pairs and the coverage tables are read from _cross_target/ once step 1 generates it".into());
        }
        return result;
    };
    let fail = &mut result.failures;
    let ids: Vec<_> = registry.iter().map(|(k, _)| k).collect();
    let known = Known::new(ctx, &ids, fail);
    let critical = critical(ctx, fail);
    let mut unseen = critical.clone();
    let mut rules = BTreeMap::new();
    let (mut files, mut nested) = (0, 0);
    for (path, data) in ctx.tomls_under("_cross_target/design-rules") {
        let item = data.as_item();
        let metadata = item.field("metadata");
        let Some(id) = metadata.field("rule_id").as_str() else {
            fail.push(format!("{path}: no [metadata] rule_id; every _cross_target design-rules file is a rule with rule_id, binds and [metadata.excludes] (_cross_target.md sections 7.2, 7.2.1)"));
            continue;
        };
        files += 1;
        rules.insert(id, item);
        for (trail, _) in find(item, "applies_to") {
            fail.push(format!("{path}: {trail}: applies_to is the target folders' layer key; a _cross_target rule names its targets in binds and excludes (_cross_target.md section 7.2.1)"));
        }
        unseen.remove(id);
        let safety = critical.contains(id);
        let bound = pair(
            fail,
            &format!("{path} [metadata]"),
            metadata,
            &ids,
            &known,
            safety.then_some(id),
            true,
        );
        let mut tables = Vec::new();
        inner(item, "", &mut tables);
        nested += tables.len();
        for (location, label, table) in tables {
            let scope = format!("{id}:{location}");
            unseen.remove(&scope);
            pair(
                fail,
                &format!("{path} [{label}]"),
                table,
                &bound,
                &known,
                (safety || critical.contains(&scope)).then_some(scope.as_str()),
                false,
            );
        }
    }
    for key in unseen {
        fail.push(format!("{INDEX} [scope_convention] safety_critical: \"{key}\" names no scope (a rule_id, or rule_id:table holding a binds/excludes pair)"));
    }
    let rows = blueprint::check(
        ctx.files.get(BLUEPRINT).copied().unwrap_or(""),
        fail,
        &rules,
        &ids,
    );
    let tables = coverage::check(ctx, fail);
    let opacity = "_cross_target/design-rules/contracts/model-opacity.toml";
    let roots = doc(ctx, opacity).field("scan_roots");
    if !roots.is_none() && !roots.is_table_like() {
        fail.push(format!("{opacity}: scan_roots must be a table"));
    } else if roots.get("today").is_some() {
        fail.push(format!("{opacity} [scan_roots].today: a fixed root list is back; derive the scan roots from [grep_patterns].binds at scan time (S-2/S-7)"));
    }
    let mut summary = format!(
        "{} and {} over {}, {}",
        count(files, "rule file"),
        count(nested, "inner scope"),
        count(ids.len(), "registered target"),
        count(tables, "coverage table")
    );
    if let Some(n) = rows {
        summary.push_str(&format!(", {n} scoped rows checked in the blueprint inner-scope table (the principle-matrix row is checked per principle)"));
    }
    result.summary = if fail.is_empty() {
        format!("{summary}: every scope names every target once, with cited reasons")
    } else {
        format!("{} ({summary})", count(fail.len(), "scope problem"))
    };
    result
}

#[cfg(test)]
mod tests {
    use super::{Context, INDEX, REQUIRED, critical};
    use crate::context::Document;

    #[test]
    fn explicit_empty_safety_list_reports_and_enforces_every_required_scope() {
        let doc = Document::parse("[scope_convention]\nsafety_critical = []".into()).unwrap();
        let mut ctx = Context::default();
        ctx.toml.insert(INDEX, &doc);
        let mut failures = Vec::new();
        let enforced = critical(&ctx, &mut failures);
        assert_eq!(enforced, REQUIRED.iter().map(|s| s.to_string()).collect());
        assert_eq!(failures.len(), 8);
        for scope in REQUIRED {
            assert!(
                failures
                    .iter()
                    .any(|e| e.contains(&format!("\"{scope}\" is missing")))
            );
        }
    }

    #[test]
    fn safety_exclusions_require_the_entire_target_id_and_scope() {
        for (scope, row, valid) in [
            ("redaction", "redaction testing for static-lib", false),
            ("redaction", "redaction testing for c-lib", true),
            ("redaction", "c-lib exempt from redaction-preview", false),
            (
                "rule:scope.host",
                "c-lib exempt from rule:scope.hosts",
                false,
            ),
            ("rule:scope.host", "c-lib exempt from rule:scope.host", true),
        ] {
            let ledger = format!("| L-01 | {row} |");
            let mut ctx = Context::default();
            ctx.files.insert("_blueprints/DECISIONS.md", &ledger);
            let mut failures = Vec::new();
            let known = super::Known::new(&ctx, &["c-lib"], &mut failures);
            known.validate(&mut failures, "example", "c-lib", "L-01", Some(scope));
            assert_eq!(failures.len(), usize::from(!valid), "{row}: {failures:?}");
            if !valid {
                assert!(failures[0].contains("safety-critical"));
            }
        }
    }
}
