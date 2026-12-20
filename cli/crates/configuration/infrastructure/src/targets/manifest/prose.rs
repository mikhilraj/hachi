use crate::context::Context;
use crate::data::{Data, doc};
use crate::product::onboarding_steps;
use configuration_application::targets::outside_selection;
use configuration_domain::{report::Report, targets::ARBITER};
use shared_text_infrastructure::regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

static PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:\.hachi/|\.code-generation-config/)?product/[A-Za-z0-9_./{}$*<>-]+").unwrap()
});

fn destination(value: &str) -> Option<String> {
    let value = value
        .strip_prefix(".hachi/")
        .or_else(|| value.strip_prefix(".code-generation-config/"))
        .unwrap_or(value);
    let mut parts = Vec::new();
    for p in value.split('/') {
        match p {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

pub(super) fn check(
    ctx: &Context<'_>,
    result: &mut Report,
    active: &BTreeSet<&str>,
    selected: bool,
) -> usize {
    let mut checked = 0;
    // A shared rule can name an inventory that belongs only to its producer.
    // Never require consumers to copy a file that onboarding asks them to delete.
    // Invalid plans are diagnosed by fill-markers and confer no exemption here.
    let mut problems = Vec::new();
    let steps = onboarding_steps(ctx, &mut problems);
    let inactive_files: BTreeSet<_> = steps
        .into_iter()
        .filter(|step| {
            selected && problems.is_empty() && outside_selection(&step.needs_targets, active)
        })
        .flat_map(|step| step.files)
        .collect();
    for (path, text) in crate::data::walk(ctx) {
        if (!ctx.app_is_example && ctx.app_files.contains(path))
            || path.starts_with("_blueprints/")
            || ctx.lossy.contains(path)
            || matches!(path, "contracts.toml" | "hachi.toml")
        {
            continue;
        }
        let target = ctx.target_of(path);
        if selected && target.is_some_and(|t| t != ARBITER && !active.contains(t)) {
            continue;
        }
        // The arbiter is always active, but a rule like UniFFI only requires
        // product files when at least one of its bound targets participates.
        let outside_scope = selected
            && path.starts_with("_cross_target/design-rules/")
            && doc(ctx, path)
                .dig("metadata.binds")
                .strings()
                .is_some_and(|ids| outside_selection(&ids, active));
        for hit in PATH.find_iter(text) {
            if text[..hit.start()].bytes().next_back().is_some_and(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'.' | b'-')
            }) {
                continue;
            }
            let value = hit
                .as_str()
                .trim_end_matches(['.', '}', ',', ';', ':', ')', ']', '"', '\'', '`']);
            if value.contains(['<', '>', '{', '}', '*']) {
                continue;
            }
            checked += 1;
            let label = format!("{path}: prose product path \"{value}\"");
            let Some(name) = destination(value) else {
                result.failures.push(format!("{label} leaves the app root"));
                continue;
            };
            if ctx
                .app_errors
                .get(name.as_str())
                .is_some_and(|s| s.contains("leaves the app root"))
            {
                result.failures.push(format!("{label} leaves the app root"));
                continue;
            }
            // Containment applies even to a reference in an inactive rule.
            if outside_scope
                || (target == Some(ARBITER) && inactive_files.contains(name.as_str()))
                || ctx.app_files.contains(name.as_str())
                || ctx.dirs.contains(name.as_str())
                || name.is_empty()
            {
                continue;
            }
            if target.is_some() {
                result.failures.push(format!("{label} does not exist"));
            } else {
                result.notes.push(format!(
                    "{label} does not exist (not a generated target file)"
                ));
            }
        }
    }
    checked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::Document;

    fn scan(binds: &str, active: &[&str], selected: bool, reference: &str) -> Report {
        let path = "_cross_target/design-rules/contracts/example.toml";
        let text = format!("[metadata]\n{binds}\n[rule]\nsource = '{reference}'");
        let document = Document::parse(text.clone()).unwrap();
        let mut ctx = Context {
            targets: vec![
                ARBITER.to_owned(),
                "rust-sdk".into(),
                "swift-sdk".into(),
                "typescript-sdk".into(),
            ],
            ..Context::default()
        };
        ctx.citation_files.insert(path, &text);
        ctx.toml.insert(path, &document);
        let owner = Document::parse(
            concat!(
                "[[steps]]\nstep=1\ntitle='Rust exports'\nwhy='Module inventory'\nafter=[]\n",
                "files=['product",
                "/contracts/producer.toml']\nneeds_targets=['rust-sdk']"
            )
            .to_owned(),
        )
        .unwrap();
        ctx.toml
            .insert(configuration_domain::product::ONBOARDING, &owner);
        let mut report = Report::new("manifest");
        check(
            &ctx,
            &mut report,
            &active.iter().copied().collect(),
            selected,
        );
        report
    }

    #[test]
    fn a_bound_consumer_need_not_copy_an_inactive_producers_inventory() {
        let binds = "binds = ['rust-sdk', 'swift-sdk']";
        let path = concat!("product", "/contracts/producer.toml");
        let consumer = [ARBITER, "swift-sdk"];
        assert!(scan(binds, &consumer, true, path).passed());
        assert!(!scan(binds, &[ARBITER, "rust-sdk"], true, path).passed());
        assert!(!scan(binds, &[ARBITER, "rust-sdk", "swift-sdk"], true, path).passed());
        assert!(!scan(binds, &consumer, false, path).passed());
    }

    #[test]
    fn cross_target_prose_uses_the_rules_declared_scope() {
        let binds = "binds = ['rust-sdk', 'swift-sdk']";
        let path = concat!("product", "/contracts/sample.toml");
        let app = [ARBITER, "typescript-sdk"];
        assert!(scan(binds, &app, true, path).passed());
        for active in [
            vec![ARBITER, "rust-sdk"],
            vec![ARBITER, "typescript-sdk", "swift-sdk"],
        ] {
            let report = scan(binds, &active, true, path);
            assert_eq!(report.failures.len(), 1);
            assert!(report.failures[0].contains("does not exist"));
        }
        for unknown in ["", "binds = []", "binds = 42"] {
            assert!(!scan(unknown, &app, true, path).passed());
        }
        assert!(!scan(binds, &app, false, path).passed());
        let traversal = concat!("product", "/../../outside");
        assert!(scan(binds, &app, true, traversal).failures[0].contains("leaves the app root"));
    }
}
