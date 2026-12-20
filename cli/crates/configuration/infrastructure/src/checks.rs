//! Checks 1–17 apply to the selected app and each other worked example.
//! Only the parent checks the examples directory and declaration corpus.
use crate::{context::Context, product, references, rules, targets};
use configuration_application::{
    Report,
    inventory::{Inventory, Target},
};

pub fn inventory(ctx: &Context<'_>) -> Inventory {
    let generated = ctx
        .generated_targets()
        .map(|name| {
            let prefix = format!("{name}/");
            let files = ctx
                .files
                .range(prefix.as_str()..)
                .map_while(|(path, _)| path.strip_prefix(&prefix));
            Target::count(name, files)
        })
        .collect();
    Inventory {
        registry: ctx.registry().is_some(),
        generated,
        waiting: ctx
            .targets
            .iter()
            .filter(|t| !ctx.generated.contains(t.as_str()))
            .cloned()
            .collect(),
        later: ctx.later_targets.clone(),
    }
}

pub fn app(ctx: &Context<'_>) -> Vec<Report> {
    vec![
        references::toml_parse(ctx),
        references::citations(ctx),
        references::comment_refs(ctx),
        rules::rule_ids(ctx),
        rules::compliance_rows(ctx),
        rules::literal_names(ctx),
        references::includes(ctx),
        targets::mirrors(ctx),
        targets::registry(ctx),
        targets::scopes(ctx),
        targets::product_words(ctx),
        targets::manifest(ctx),
        product::ledger(ctx),
        product::data_refs(ctx),
        product::overrides(ctx),
        product::confirm_markers(ctx),
        product::fill_markers(ctx),
    ]
}
