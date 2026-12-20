use crate::{
    context::Context,
    data::active,
    product::{
        fill::{FILL, linked, template_files},
        onboarding_steps,
    },
};
use configuration_domain::{
    options::{COMPANION, Todo, Work, scaffold},
    product::Step,
    report::Report,
};
use shared_text_infrastructure::regex::Regex;
use std::{collections::BTreeMap, sync::LazyLock};

fn samples<'a>(lines: &[&'a str]) -> Vec<(&'a str, usize, usize)> {
    static START: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*#\s*\[sample\s+target=([A-Za-z0-9_-]+)\]\s*$").unwrap());
    static END: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*#\s*\[end\s+sample\]\s*$").unwrap());
    let mut depth = 0;
    let mut open = None;
    let mut pairs = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if let Some(m) = START.captures(line) {
            depth += 1;
            // Nested blocks are ambiguous. Discard the entire outer range.
            open = (depth == 1).then(|| (m.get(1).unwrap().as_str(), i + 1));
        } else if depth > 0 && END.is_match(line) {
            depth -= 1;
            if depth == 0
                && let Some((target, start)) = open.take()
            {
                pairs.push((target, start, i + 1));
            }
        }
    }
    pairs
}

fn tasks(ctx: &Context<'_>, steps: &[Step<'_>]) -> Work {
    let active = active(ctx);
    let mut work = Work::default();
    for step in steps {
        let mut entries = Vec::new();
        let skipped = !step.needs_targets.is_empty()
            && active
                .as_ref()
                .is_some_and(|selected| !step.needs_targets.iter().any(|t| selected.contains(t)));
        work.steps_run += usize::from(!skipped);
        for &path in &step.files {
            let optional = scaffold(path);
            if skipped {
                if !optional && ctx.app_files.contains(path) {
                    let why = if step.needs_targets.len() == 1 {
                        format!("target {} is", step.needs_targets[0])
                    } else {
                        format!("targets {} are", step.needs_targets.join(", "))
                    };
                    entries.push(format!("delete: {path} (its {why} not listed)"));
                    work.deleted.insert(path.to_owned());
                }
                continue;
            }
            if linked(path, &ctx.escaping_links) {
                if !optional {
                    entries.push(format!(
                        "outside: {path} (its real path leaves the app root)"
                    ));
                }
                continue;
            }
            if !ctx.app_files.contains(path) {
                if !optional {
                    entries.push(format!("missing: {path}"));
                }
                continue;
            }
            let Some(text) = ctx
                .citation_files
                .get(path)
                .or_else(|| ctx.files.get(path))
                .filter(|_| !ctx.binary.contains(path) && !ctx.lossy.contains(path))
            else {
                if !optional {
                    entries.push(format!("missing: {path} (not UTF-8 text)"));
                }
                continue;
            };
            let lines = text.lines().collect::<Vec<_>>();
            let accounted = work.accounted.entry(path.to_owned()).or_default();
            for (target, first, last) in samples(&lines).into_iter().rev() {
                if active
                    .as_ref()
                    .is_none_or(|selected| selected.contains(target))
                {
                    continue;
                }
                entries.push(format!(
                    "delete: {path}:{first}-{last} sample for unlisted target {target}"
                ));
                accounted.extend(first..=last);
            }
            for (index, line) in lines.into_iter().enumerate() {
                let number = index + 1;
                if !accounted.contains(&number) && FILL.is_match(line) {
                    accounted.insert(number);
                    entries.push(format!(
                        "{path}:{number}: {}",
                        line.trim().chars().take(120).collect::<String>()
                    ));
                }
            }
        }
        if !entries.is_empty() {
            work.tasks.insert(step.step, entries);
        }
    }
    work
}

fn boundary(after: &str) -> bool {
    after.is_empty()
        || after.starts_with(char::is_whitespace)
        || after.starts_with([':', ';', ',', '\'', '"', '`', ')', ']'])
}

/// Only a logical app path belongs to this plan. An identically named
/// file beneath a template or another example belongs to the stack.
fn failure_step(message: &str, planned: &BTreeMap<String, i64>) -> Option<i64> {
    static FILE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:config|product)/[A-Za-z0-9_./-]+\.(?:toml|json|md|txt|yaml|yml|kts|kt|rs|swift|py|sh|gitkeep)").unwrap()
    });
    let mut fallback = None;
    for (start, c) in message
        .char_indices()
        .filter(|(_, c)| matches!(c, 'c' | 'p' | '.'))
    {
        let prior = message[..start].chars().next_back();
        if prior.is_some_and(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '/' | '-'))
        {
            continue;
        }
        let tail = &message[start..];
        let tail = if c == '.' {
            let Some(rest) = tail
                .strip_prefix(".hachi/")
                .or_else(|| tail.strip_prefix(".code-generation-config/"))
            else {
                continue;
            };
            rest
        } else {
            tail
        };
        if !tail.starts_with("config/") && !tail.starts_with("product/") {
            continue;
        }
        if prior.is_none_or(|ch| !ch.is_alphanumeric())
            && let Some((path, &step)) = planned
                .iter()
                .filter(|(path, _)| tail.strip_prefix(path.as_str()).is_some_and(boundary))
                .max_by_key(|(path, _)| path.len())
        {
            return if path.starts_with("product/_blueprints/") {
                planned.get(COMPANION).copied()
            } else {
                Some(step)
            };
        }
        if fallback.is_none()
            && let Some(file) = FILE.find(tail)
            && boundary(&tail[file.end()..])
        {
            fallback = Some(file.as_str());
        }
    }
    let path = fallback?;
    planned
        .get(if path.starts_with("product/_blueprints/") {
            COMPANION
        } else {
            path
        })
        .copied()
}

fn fill_key(message: &str) -> Option<(&str, usize)> {
    let (prefix, _) = message.split_once(": [fill] left: ")?;
    let (path, line) = prefix.rsplit_once(':')?;
    Some((path, line.parse().ok()?))
}

pub struct Plan {
    planned: BTreeMap<String, i64>,
    todo: Todo,
}

impl Plan {
    pub fn prepare(ctx: &Context<'_>) -> Result<Self, Vec<String>> {
        let mut errors = Vec::new();
        let steps = onboarding_steps(ctx, &mut errors);
        if !errors.is_empty() {
            return Err(errors);
        }
        let planned = steps
            .iter()
            .flat_map(|s| s.files.iter().map(|&path| (path.to_owned(), s.step)))
            .collect();
        let todo = Todo {
            root: ctx.app_root.clone(),
            steps: steps.iter().map(|s| (s.step, s.title.to_owned())).collect(),
            work: tasks(ctx, &steps),
            templates: template_files(ctx).len(),
        };
        Ok(Self { planned, todo })
    }

    pub fn finish(self, reports: &[Report]) -> Todo {
        let Self { planned, mut todo } = self;
        let work = &mut todo.work;
        for report in reports {
            for message in &report.failures {
                if report.name == "fill-markers"
                    && fill_key(message).is_some_and(|(file, row)| work.listed(file, row))
                {
                    continue;
                }
                let line = format!("{}: {message}", report.name);
                if report.name != "examples"
                    && let Some(step) = failure_step(message, &planned)
                {
                    work.errors.entry(step).or_default().push(line);
                } else {
                    work.other.push(line);
                }
            }
        }
        todo
    }
}

#[cfg(test)]
mod tests {
    use super::failure_step;
    use crate::data::resolve;
    use configuration_domain::references::anchor;
    use std::collections::BTreeMap;

    #[test]
    fn config_anchors_resolve_to_the_same_stack_and_product() {
        let planned = BTreeMap::from([("product/product.toml".into(), 3)]);
        for prefix in [".hachi/", ".code-generation-config/"] {
            for path in [
                "product/contracts/accounts.toml",
                "stack/rust-sdk/design-rules/api.toml",
            ] {
                let reference = format!("{prefix}{path}");
                assert_eq!(anchor(&reference), Some(path));
                assert_eq!(
                    resolve("other/sub/rule.toml", &reference).as_deref(),
                    Some(path.trim_start_matches("stack/"))
                );
            }
            let failure = format!("{prefix}product/product.toml: invalid");
            assert_eq!(failure_step(&failure, &planned), Some(3));
        }
    }
}
