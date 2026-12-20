use super::ranked;
use crate::targets::count;
use configuration_domain::{
    product::{DECISIONS_FILES, Rows, citations, example_app},
    report::Report,
};
use std::collections::{BTreeMap, BTreeSet};

pub fn validate_ledger(
    targets: &[String],
    stack: &Rows<'_>,
    product: &Rows<'_>,
    files: &BTreeMap<&str, &str>,
    app_files: &BTreeSet<&str>,
    fills: &[(String, String)],
    result: &mut Report,
) {
    let [stack_path, product_path] = DECISIONS_FILES;
    let errors = &mut result.failures;
    for (path, rows) in [(stack_path, stack), (product_path, product)] {
        for (id, entries) in rows {
            if entries.len() > 1 {
                let lines = entries
                    .iter()
                    .map(|(line, _)| line.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                errors.push(format!(
                    "{path}: {id} is a row {} times (lines {lines})",
                    entries.len()
                ));
            }
        }
    }
    for id in stack.keys().filter(|id| product.contains_key(*id)) {
        errors.push(format!(
            "{id} is a row in both ledgers ({stack_path} and {product_path})"
        ));
    }
    for id in stack.keys().filter(|id| id.starts_with("P-")) {
        errors.push(format!(
            "{stack_path}: product id {id} is in the stack ledger"
        ));
    }
    for id in product.keys().filter(|id| id.starts_with("S-")) {
        errors.push(format!(
            "{product_path}: stack id {id} is in the product ledger"
        ));
    }
    for (id, target) in fills {
        if !stack.contains_key(target) {
            errors.push(format!("{product_path}: {id} says fills {target}, but {target} is not a stack row in {stack_path}"));
        }
    }
    let mut product_unknown = BTreeMap::<_, usize>::new();
    let mut product_hits = BTreeMap::new();
    let mut unknown = BTreeMap::new();
    let mut by_target = targets
        .iter()
        .map(|t| (t.as_str(), [0usize; 3]))
        .collect::<BTreeMap<_, _>>();
    let mut other = [0usize; 3];
    for (&path, &text) in files {
        let top = path.split('/').next().unwrap_or_default();
        if app_files.contains(path) {
            if top == "product" && !path.starts_with("product/_blueprints/") {
                for id in citations(text)
                    .filter(|id| !stack.contains_key(*id) && !product.contains_key(*id))
                {
                    *product_unknown.entry(id).or_default() += 1;
                }
            }
            continue;
        }
        if matches!(top, "product" | "config" | "cli" | "skills") || example_app(path) {
            continue;
        }
        let entry = by_target.get_mut(top).unwrap_or(&mut other);
        let mut found = false;
        for id in citations(text).filter(|id| !stack.contains_key(*id)) {
            found = true;
            if product.contains_key(id) {
                entry[0] += 1;
                *product_hits.entry(id).or_default() += 1;
            } else {
                entry[1] += 1;
                *unknown.entry(id).or_default() += 1;
            }
        }
        entry[2] += usize::from(found);
    }
    for (id, n) in product_unknown {
        errors.push(format!(
            "product/: {n} citation(s) name {id}, which is a row of neither ledger"
        ));
    }
    let hits = product_hits.values().sum::<usize>();
    let misses = unknown.values().sum::<usize>();
    if hits > 0 {
        errors.push(format!("{hits} citation(s) under the stack name a product-ledger row (a stack file cites only stack rows): {}",ranked(&product_hits,0)));
    }
    if misses > 0 {
        errors.push(format!(
            "{misses} citation(s) under the stack name a row of neither ledger: {}",
            ranked(&unknown, 0)
        ));
    }
    let report = if hits + misses > 0 {
        "stack files may cite only stack rows"
    } else {
        "every citation under the stack names a stack row"
    };
    let l = product.keys().filter(|id| id.starts_with("L-")).count();
    let p = product.keys().filter(|id| id.starts_with("P-")).count();
    let (ns, np) = (stack.len(), product.len());
    result.summary = if errors.is_empty() {
        format!(
            "{ns} stack rows, {np} product rows ({l} moved L-ids, {p} P-ids); each L-id in one ledger, ids unique, fills valid; {report}"
        )
    } else {
        format!("{}; {report}", count(errors.len(), "ledger problem"))
    };
    result.notes.push(format!(
        "{stack_path}: {ns} rows; {product_path}: {np} rows ({l} moved L-ids, {p} P-ids)"
    ));
    let mut totals = |target: &str, [hits, missing, files]: [usize; 3]| {
        result.notes.push(format!(
            "{target}: {hits} product-row citation(s), {missing} unknown id(s), {files} file(s)"
        ))
    };
    for target in targets {
        totals(target, by_target[target.as_str()]);
    }
    if other[2] > 0 {
        totals("other stack files (_blueprints, scripts)", other);
    }
    if !fills.is_empty() {
        result.notes.push(format!(
            "{} P-row(s) name the stack row they fill",
            fills.len()
        ));
    }
    if hits > 0 {
        result.notes.push(format!(
            "top cited product rows: {}",
            ranked(&product_hits, 10)
        ));
    }
    if misses > 0 {
        result.notes.push(format!(
            "unknown ids (not a row of either ledger): {}",
            ranked(&unknown, 10)
        ));
    }
}
