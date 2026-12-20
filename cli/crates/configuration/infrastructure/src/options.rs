//! Read option-specific report inputs from the same immutable snapshot as the checks.
use crate::{
    context::Context,
    data::{Data, doc, resolve},
    targets::{COVERAGE_FILES, scope_tables},
};
use configuration_domain::{options::Bindings, targets::REGISTRY};
use shared_serialization_infrastructure::toml_edit::Item;
mod plan;
pub use plan::Plan;

pub(crate) fn uses_other_layers(ctx: &Context<'_>) -> bool {
    COVERAGE_FILES.iter().any(|path| {
        doc(ctx, path)
            .dig("coverage.rule")
            .as_str()
            .and_then(|r| resolve(path, r))
            .is_some_and(|key| !key.starts_with("_cross_target/"))
    })
}

fn display(value: &Item) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.repr())
}

pub fn binds(ctx: &Context<'_>, target: &str) -> Result<Bindings, String> {
    let Some(registry) = ctx.registry() else {
        let state = if ctx.files.contains_key(REGISTRY) || ctx.binary.contains(REGISTRY) {
            "does not parse or has no [targets] table"
        } else {
            "is not generated yet (generation step 1)"
        };
        return Err(format!("the target registry {REGISTRY} {state}"));
    };
    let Some(row) = registry.get(target) else {
        let names = registry
            .iter()
            .map(|(k, _)| k)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "{target} is not a registered target (registered: {names})"
        ));
    };
    let list = |key: &str| row.field(key).strings().unwrap_or_default().join(", ");
    let mut found = Bindings {
        status: display(row.field("status")),
        roots: list("roots"),
        languages: list("languages"),
        builds: list("builds"),
        ..Bindings::default()
    };
    for (path, data) in ctx.tomls_under("_cross_target/design-rules") {
        let metadata = data.as_item().field("metadata");
        let Some(id) = metadata.field("rule_id").as_str() else {
            continue;
        };
        let mut scopes = vec![(String::new(), "metadata".to_owned(), metadata)];
        scope_tables(data.as_item(), "", &mut scopes);
        for (_, label, table) in scopes {
            let name = format!("{path} [{label}] ({id})");
            if table
                .field("binds")
                .list()
                .is_some_and(|entries| entries.into_iter().any(|v| v.as_str() == Some(target)))
            {
                found.bound.push(name);
            } else if let Some(reason) = table.field("excludes").get(target) {
                found.excluded.push(format!("{name}: {}", display(reason)));
            }
        }
    }
    for &path in COVERAGE_FILES {
        let data = doc(ctx, path);
        let coverage = data.field("coverage");
        if !coverage.is_table_like() {
            continue;
        }
        let rule = match coverage.field("rule") {
            Item::None => data,
            reference => {
                let Some(key) = reference.as_str().and_then(|s| resolve(path, s)) else {
                    continue;
                };
                doc(ctx, &key)
            }
        };
        if rule
            .dig("metadata.binds")
            .strings()
            .is_some_and(|ids| ids.contains(&target))
        {
            let languages = if found.languages.is_empty() {
                "no language"
            } else {
                &found.languages
            };
            found.owed.push(format!(
                "{path} [{}]: {languages}",
                display(coverage.field("table"))
            ));
        }
    }
    Ok(found)
}
