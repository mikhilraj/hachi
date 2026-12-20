use crate::context::Context;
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
            if ctx.app_files.contains(name.as_str())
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
