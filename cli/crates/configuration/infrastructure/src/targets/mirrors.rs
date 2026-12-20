use crate::context::Context;
use crate::data::{active, children, doc, strings};
use configuration_application::targets::{count, first_difference, inactive_note};
use configuration_domain::{report::Report, targets::ARBITER};
use shared_text_infrastructure::regex::Regex;
use std::{collections::BTreeMap, sync::LazyLock};

fn files<'a>(ctx: &Context<'a>, prefix: &str) -> BTreeMap<&'a str, &'a str> {
    let prefix = format!("{prefix}/");
    ctx.files
        .keys()
        .filter_map(|&path| Some((path.strip_prefix(&prefix)?, path)))
        .collect()
}

fn normalized(
    ctx: &Context<'_>,
    path: &str,
    other: &str,
    failures: &mut Vec<String>,
) -> (Vec<String>, bool) {
    let text = ctx.files[path];
    let mut refs = Vec::new();
    strings(doc(ctx, path), "", &mut refs);
    let mut spans: Vec<_> = refs
        .into_iter()
        .filter(|(key, _)| *key == "comment_structure_ref")
        .filter_map(|(_, v)| Some((v.span()?, v.as_str()?)))
        .collect();
    spans.sort_by_key(|(r, _)| r.start);
    let mut code = String::new();
    let mut start = 0;
    let mut valid = true;
    let opposite = format!("comment-structures/{other}/_template/");
    for (span, value) in spans {
        let raw = &text[span.clone()];
        if value.contains(&opposite) {
            valid = false;
            let line = text[..span.start].matches('\n').count()
                + 1
                + usize::from(raw.starts_with("\"\"\"\n") || raw.starts_with("'''\n"));
            let (base, name) = path.split_once("/_template/").unwrap();
            let (label, side) = base.rsplit_once('/').unwrap();
            failures.push(format!("{label}: {side}/_template/{name}:{line} comment_structure_ref names the {other} mirror"));
        }
        code.push_str(&text[start..span.start]);
        code.push_str(
            &raw.replace(
                "comment-structures/modules/_template/",
                "comment-structures/",
            )
            .replace(
                "comment-structures/shared/_template/",
                "comment-structures/",
            ),
        );
        start = span.end;
    }
    code.push_str(&text[start..]);
    (code.lines().map(str::to_owned).collect(), valid)
}

fn goose(lines: &mut [String], target: &str) {
    static IMPORT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([ \t]*import[ \t]+modules\.)\{module\}\.").unwrap());
    let prefix = format!("{target}/modules/");
    for i in 0..lines.len() {
        if i > 0
            && lines[i - 1] == "## Path"
            && lines[i].starts_with(&format!("{prefix}{{module}}/"))
        {
            lines[i].insert_str(prefix.len(), "shared/");
        } else if let Some(m) = IMPORT.captures(&lines[i]) {
            let at = m.get(1).unwrap().end();
            lines[i].insert_str(at, "shared.");
        }
    }
}

fn compare(
    ctx: &Context<'_>,
    result: &mut Report,
    label: &str,
    language: Option<&str>,
) -> (usize, usize) {
    let (left, right) = (
        format!("{label}/modules/_template"),
        format!("{label}/shared/_template"),
    );
    let failures = &mut result.failures;
    if !ctx.dirs.contains(left.as_str()) || !ctx.dirs.contains(right.as_str()) {
        failures.push(format!(
            "{label}: needs both modules/_template/ and shared/_template/"
        ));
        return (0, 0);
    }
    let (modules, shared) = (files(ctx, &left), files(ctx, &right));
    let mut same = 0;
    let mut extra = 0;
    let mut missing = Vec::new();
    for (side, own, other, opposite) in [
        ("modules", &modules, &shared, "shared"),
        ("shared", &shared, &modules, "modules"),
    ] {
        for name in own.keys().filter(|&&n| !other.contains_key(n)) {
            if language.is_none() {
                missing.push((*name, side));
            } else if side == "shared" && name.split('/').next() == Some("dependency_owner") {
                extra += 1;
            } else {
                failures.push(format!(
                    "{label}: {side}/_template/{name} has no {opposite} twin"
                ));
            }
        }
    }
    missing.sort_unstable();
    for (name, side) in missing {
        failures.push(format!("{label}: {side}/_template/{name} has no twin"));
    }
    for (name, left) in modules {
        let Some(&right) = shared.get(name) else {
            continue;
        };
        if language.is_none() {
            if ctx.files[left] == ctx.files[right] {
                same += 1;
            } else {
                failures.push(format!("{label}: {name} differs between the two mirrors"));
            }
            continue;
        }
        if ctx.lossy.contains(left) || ctx.lossy.contains(right) {
            failures.push(format!("{label}: {name} is not UTF-8 text in one mirror"));
            continue;
        }
        let (mut a, valid_a) = normalized(ctx, left, "shared", failures);
        let (b, valid_b) = normalized(ctx, right, "modules", failures);
        if language == Some("goose") {
            goose(&mut a, label.split('/').next().unwrap());
        }
        if a != b {
            failures.push(format!("{label}: {name} differs between the mirrors beyond mirror-specific references (first at line {})",first_difference(&a,&b)));
        } else if valid_a && valid_b {
            same += 1;
        }
    }
    (same, extra)
}

pub fn mirrors(ctx: &Context<'_>) -> Report {
    let mut result = Report::new("mirrors");
    let active = active(ctx);
    let mut parts = Vec::new();
    for target in &ctx.mirror_targets {
        if !ctx.generated.contains(target)
            || (target != ARBITER
                && active
                    .as_ref()
                    .is_some_and(|set| !set.contains(target.as_str())))
        {
            continue;
        }
        let folder = format!("{target}/code-structures");
        let langs = children(ctx, &folder);
        if langs.is_empty() {
            result.failures.push(format!(
                "{target}: no code-structures/{{lang}}/ folder to compare"
            ));
        }
        for lang in langs {
            let (same, extra) = compare(ctx, &mut result, &format!("{folder}/{lang}"), Some(lang));
            parts.push(format!(
                "{target} code-structures/{lang}: {} (+{extra} in dependency_owner/)",
                count(same, "matching twin")
            ));
        }
        let (same, _) = compare(
            ctx,
            &mut result,
            &format!("{target}/comment-structures"),
            None,
        );
        parts.push(format!(
            "{target} comment-structures: {}",
            count(same, "identical twin")
        ));
    }
    let skipped: Vec<_> = ctx
        .generated_targets()
        .filter(|t| *t != ARBITER && !ctx.mirror_targets.iter().any(|m| m == t))
        .collect();
    if !skipped.is_empty() {
        let why = if ctx.registry().is_some() {
            "registry mirror = false"
        } else {
            "their blueprint section 7.6"
        };
        result
            .notes
            .push(format!("no mirror kept ({why}): {}", skipped.join(", ")));
    }
    result.summary = if !result.failures.is_empty() {
        format!(
            "{} ({})",
            count(result.failures.len(), "mirror difference"),
            parts.join("; ")
        )
    } else if parts.is_empty() {
        "no generated target keeps a mirror yet".into()
    } else {
        parts.join("; ")
    };
    if let Some(note) = inactive_note(&active, &ctx.generated, &ctx.mirror_targets) {
        result.notes.push(note);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{Context, normalized};
    use crate::context::Document;

    #[test]
    fn dotted_inline_and_quoted_mirror_keys_preserve_ownership_and_other_values() {
        let path = "rust-backend/code-structures/rust/shared/_template/a.toml";
        for shape in [
            "meta.comment_structure_ref = 'REF'",
            "meta = { comment_structure_ref = 'REF' }",
            "'comment_structure_ref' = 'REF'",
            "\"comment_structure_ref\" = 'REF'",
            "row = { notes = 'OTHER', comment_structure_ref = 'REF', more = 'OTHER' }",
        ] {
            for side in ["shared", "modules"] {
                let value = format!("comment-structures/{side}/_template/domain/");
                let shape = shape.replace("OTHER", &value);
                let source = shape.replace("REF", &value);
                let doc = Document::parse(source.clone()).unwrap();
                let mut ctx = Context::default();
                ctx.files.insert(path, &source);
                ctx.toml.insert(path, &doc);
                let mut failures = Vec::new();
                let (lines, valid) = normalized(&ctx, path, "modules", &mut failures);
                assert_eq!(lines, [shape.replace("REF", "comment-structures/domain/")]);
                assert_eq!(valid, side == "shared");
                if valid {
                    assert!(failures.is_empty());
                } else {
                    assert_eq!(
                        failures,
                        [
                            "rust-backend/code-structures/rust: shared/_template/a.toml:1 comment_structure_ref names the modules mirror"
                        ]
                    );
                }
            }
        }
    }
}
