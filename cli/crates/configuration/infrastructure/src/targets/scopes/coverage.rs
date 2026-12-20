use crate::context::Context;
use crate::data::{Data, doc, registry, resolve};
use shared_serialization_infrastructure::toml_edit::Item;

const PROJECTION: &str = "_cross_target/design-rules/contracts/shared-vocabularies.toml";
pub(crate) const FILES: &[&str] = &[
    "_cross_target/comment-structures/_element_map.toml",
    "_cross_target/comment-structures/_rendering.toml",
    "_cross_target/design-rules/naming/naming-translation.toml",
    PROJECTION,
];

fn languages<'a>(ctx: &Context<'a>, path: &str, reference: &Item) -> Option<Vec<&'a str>> {
    let rule = if reference.is_none() {
        doc(ctx, path)
    } else {
        doc(ctx, &resolve(path, reference.as_str()?)?)
    };
    let mut languages = Vec::new();
    for target in rule.dig("metadata.binds").strings()? {
        for lang in registry(ctx)
            .field(target)
            .field("languages")
            .strings()
            .unwrap_or_default()
        {
            if !languages.contains(&lang) {
                languages.push(lang);
            }
        }
    }
    Some(languages)
}

pub(super) fn check(ctx: &Context<'_>, fail: &mut Vec<String>) -> usize {
    let mut total = 0;
    for &path in FILES {
        let data = doc(ctx, path);
        let coverage = data.field("coverage");
        if !coverage.is_table_like() {
            fail.push(format!("{path}: no [coverage] table (missing, unparsable, or without one; _cross_target.md section 7.2.1)"));
            continue;
        }
        total += 1;
        let reference = coverage.field("rule");
        let Some(languages) = languages(ctx, path, reference) else {
            let key = reference
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| reference.repr());
            fail.push(format!(
                "{path}: [coverage] rule \"{key}\" names no _cross_target design rule with binds"
            ));
            continue;
        };
        let name = coverage.field("table");
        let Some((name, table)) = name
            .as_str()
            .map(|s| (s, data.dig(s)))
            .filter(|(_, t)| t.is_table_like())
        else {
            fail.push(format!(
                "{path}: [coverage] table {} names no table of this file",
                name.repr()
            ));
            continue;
        };
        let form = coverage.field("form");
        match form.as_str() {
            Some("keyed") => {
                for lang in &languages {
                    if !table.field(lang).is_table_like() {
                        fail.push(format!("{path}: [{name}] has no [{name}.{lang}] table, for a language of a target its rule binds"));
                    }
                }
            }
            Some("rows") => {
                let mut present = false;
                for (key, row) in table
                    .entries()
                    .into_iter()
                    .filter(|(_, v)| v.is_table_like())
                {
                    present = true;
                    for &lang in &languages {
                        if row.get(lang).is_none() {
                            fail.push(format!("{path}: [{name}.{key}] has no {lang} cell (a language of a target its rule binds; none is a value)"));
                        }
                    }
                }
                if !present {
                    fail.push(format!("{path}: [{name}] holds no rows"));
                }
            }
            _ => {
                fail.push(format!(
                    "{path}: [coverage] form is {}, not one of rows, keyed",
                    form.repr()
                ));
                continue;
            }
        }
        if path == PROJECTION || coverage.get("projections").is_some() {
            let views = coverage.field("projections");
            if !views.is_table_like() {
                fail.push(format!("{path}: [coverage] has no projections table naming the generator or mirror test of each non-Rust column (P13)"));
                continue;
            }
            for lang in languages {
                if lang != "rust"
                    && views
                        .field(lang)
                        .as_str()
                        .is_none_or(|s| s.trim().is_empty())
                {
                    fail.push(format!("{path}: [coverage.projections] has no {lang} entry: name the generator or mirror test that keeps the {lang} column in step (P13)"));
                }
            }
        }
    }
    total
}
