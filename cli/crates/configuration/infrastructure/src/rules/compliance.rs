//! Resolve prompt mentions in their target, the arbiter and the active
//! product. Build the basename and role indexes once per scope.
use super::{Context, Report, collect_rule_ids, data, rows};
use crate::references::{add_skipped, enabled, state};
use configuration_application::targets::count;
use configuration_domain::{
    product::SUBFOLDERS,
    references::{State, anchor, repo_dir, repo_file},
    targets::{ARBITER, BLUEPRINT},
};
use shared_text_infrastructure::regex::Regex;
use std::{collections::BTreeSet, sync::LazyLock};

const COMPLIANCE: &str = "compliance-test-prompts-for-llm-agent";
static MENTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w./{}<>*-]*\.toml\b").unwrap());
static FIXED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Today\s+`[a-z][a-z0-9-]*`(?:'s)?\s+`?\[[a-z_]+\]`?\s+scans").unwrap()
});
static ROOTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Roots:\s*(?:the\s+)?(?:one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|thirteen|fourteen|fifteen|sixteen)\s+(?:bound\s+targets|roots)").unwrap()
});
static LIST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:Roots:[^.]{0,200}\(\s*(?:`[a-z0-9_.-]+/`\s*,\s*){2,}|\(roots?\s+of\b[^)]{0,220}\))").unwrap()
});
static ONLY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bbinds?\b[^.]{0,140}`[a-z0-9_-]+`[^.]{0,140}\bonly\b").unwrap());

struct Scope<'a> {
    folders: BTreeSet<&'a str>,
    basenames: BTreeSet<&'a str>,
    bases: Vec<String>,
    prompts: Vec<&'a str>,
}
impl<'a> Scope<'a> {
    fn new(ctx: &Context<'a>, target: &str) -> Self {
        let mut folders = BTreeSet::new();
        let mut basenames = BTreeSet::new();
        let mut prompts = Vec::new();
        let base = format!("{target}/");
        let product = format!("product/overrides/{target}/");
        let docs = format!("{COMPLIANCE}/");
        for prefix in [&base, &product] {
            for (&path, _) in ctx
                .files
                .range::<str, _>((
                    std::ops::Bound::Included(prefix.as_str()),
                    std::ops::Bound::Unbounded,
                ))
                .take_while(|(p, _)| p.starts_with(prefix))
            {
                let under = &path[prefix.len()..];
                let leaf = under.rsplit('/').next().unwrap();
                if prefix == &base {
                    basenames.insert(leaf);
                    if under.starts_with(&docs) && leaf.ends_with(".md") {
                        prompts.push(path);
                    }
                }
                if let Some(f) = under
                    .strip_prefix("design-rules/")
                    .and_then(|p| p.rsplit_once('/'))
                {
                    folders.extend(f.0.split('/'));
                }
            }
        }
        let prompt = format!("product/compliance/{target}.md");
        if let Some(&path) = ctx.app_files.get(prompt.as_str()) {
            prompts.push(path);
        }
        let mut bases = vec![base];
        bases.extend(SUBFOLDERS.iter().map(|s| format!("{target}/{s}/")));
        let code = format!("{target}/code-structures");
        bases.extend(
            data::children(ctx, &code)
                .into_iter()
                .map(|lang| format!("{code}/{lang}/")),
        );
        Self {
            folders,
            basenames,
            bases,
            prompts,
        }
    }
}

fn mention<'a>(
    ctx: &Context<'_>,
    own: &Scope<'_>,
    arbiter: &Scope<'_>,
    roots: &BTreeSet<&str>,
    text: &'a str,
) -> Option<State<'a>> {
    if text.starts_with('/') || text.contains(['<', '>', '{', '}', '*']) {
        return None;
    }
    let first = text.split('/').next()?;
    let name = text.rsplit('/').next()?;
    let mut pending = false;
    if anchor(text).is_some()
        || ctx.targets.iter().any(|t| t == first)
        || matches!(first, "config" | "product" | "stack")
    {
        let relative = anchor(text).unwrap_or(text);
        let path = data::resolve("", relative.strip_prefix("stack/").unwrap_or(relative));
        match state(ctx, path.as_deref(), false) {
            State::Found => return Some(State::Found),
            State::Pending(_) => pending = true,
            _ => {}
        }
    } else {
        if !text.contains('/') && (own.basenames.contains(name) || arbiter.basenames.contains(name))
        {
            return Some(State::Found);
        }
        for base in own.bases.iter().chain(&arbiter.bases) {
            let candidate = data::resolve(base, text);
            match state(ctx, candidate.as_deref(), false) {
                State::Found => return Some(State::Found),
                State::Pending(_) => pending = true,
                _ => {}
            }
        }
    }
    if repo_file(name)
        || repo_dir(first)
        || roots.contains(first)
        || anchor(text)
            .unwrap_or(text)
            .starts_with("product/overrides/")
    {
        return None;
    }
    Some(if pending || !ctx.generated.contains(ARBITER) {
        State::Pending(ARBITER)
    } else {
        State::Missing
    })
}

fn fixed_lists(place: &str, id: &str, body: &str, failures: &mut Vec<String>) {
    if let Some(m) = ROOTS.find(body) {
        failures.push(format!("{place}: row \"{id}\" claims the fixed root count \"{}\"; derive the roots from the rule's binds at scan time (X-2)",m.as_str()));
    }
    if let Some(m) = LIST.find(body).or_else(|| ONLY.find(body)) {
        failures.push(format!("{place}: row \"{id}\" names a fixed root/target list \"{}\"; derive the roots from the rule's binds at scan time (MF-5, X-2)",m.as_str()));
    }
}

pub fn compliance_rows(ctx: &Context<'_>) -> Report {
    let mut report = Report::new("compliance-rows");
    let active = data::active(ctx);
    let arbiter = Scope::new(ctx, ARBITER);
    let reserved = collect_rule_ids(ctx, ARBITER).0;
    let roots = ctx
        .registry()
        .into_iter()
        .flat_map(|r| r.iter())
        .filter_map(|(_, v)| v.get("roots")?.as_array())
        .flat_map(|a| a.iter())
        .filter_map(|value| Some(value.as_str()?.split_once('/')?.0))
        .collect::<BTreeSet<_>>();
    let mut files = 0;
    let mut total = 0;
    let mut mentions = 0;
    if ctx
        .files
        .get(BLUEPRINT)
        .is_some_and(|text| FIXED.is_match(text))
    {
        report.failures.push(format!("{BLUEPRINT}: a 'Today ... scans' root inventory is back; derive the scan roots from the rule's binds at scan time (S-2/S-7)"));
    }
    for target in ctx.generated_targets().filter(|t| enabled(&active, t)) {
        let own = Scope::new(ctx, target);
        let ids = collect_rule_ids(ctx, target).0;
        if own.prompts.is_empty() {
            report
                .failures
                .push(format!("{target}: no {COMPLIANCE}/*.md file"));
            continue;
        }
        let mut covered = BTreeSet::new();
        for &path in &own.prompts {
            files += 1;
            let text = ctx.files.get(path).copied().unwrap_or_default();
            if target == ARBITER && text.contains("Today (registry rows") {
                report.failures.push(format!("{path}: a fixed 'Today' root inventory is back; derive every root from [targets] at scan time (X-2)"));
            }
            for (line, id, body) in rows(text) {
                total += 1;
                let place = format!("{path}:{line}");
                if target == ARBITER {
                    fixed_lists(&place, &id, &body, &mut report.failures);
                }
                if ids.contains_key(&id) {
                    covered.insert(id.clone());
                } else if !reserved.contains_key(&id)
                    && !own.folders.contains(id.as_str())
                    && !arbiter.folders.contains(id.as_str())
                {
                    if !ctx.generated.contains(ARBITER) {
                        report.pending.push(format!("{place}: row \"{id}\" is not a rule_id of {target}; it may name a _cross_target rule, which is not generated yet"));
                    } else {
                        let owners = if target == ARBITER {
                            target.to_owned()
                        } else {
                            format!("{target} or {ARBITER}")
                        };
                        report.failures.push(format!("{place}: row \"{id}\" maps to no rule file (not a rule_id of {owners}, not a design-rules folder)"));
                    }
                }
                for text in MENTION
                    .find_iter(&body)
                    .map(|m| m.as_str())
                    .collect::<BTreeSet<_>>()
                {
                    match mention(ctx,&own,&arbiter,&roots,text){
                        Some(State::Found)=>mentions+=1,
                        Some(State::Pending(_))=>report.pending.push(format!("{place}: row \"{id}\" names {text}, not found yet (_cross_target not generated)")),
                        Some(_)=>report.failures.push(format!("{place}: row \"{id}\" names {text}, which does not exist")),
                        None=>{}
                    }
                }
            }
        }
        for (id, files) in &ids {
            if !covered.contains(id) {
                report.failures.push(format!(
                    "{target}: rule_id \"{id}\" ({}) has no compliance-prompt row",
                    files[0]
                ));
            }
        }
    }
    let tables = count(files, "prompt file");
    let rows = count(total, "row");
    report.summary = if !report.passed() {
        format!(
            "{} in {rows} of {tables}",
            count(report.failures.len(), "problem")
        )
    } else if files == 0 {
        "no compliance prompt files in the generated folders".into()
    } else {
        let mut summary = format!(
            "{rows} in {tables} map to rule files; every rule_id has a row; {} in prompts resolve",
            count(mentions, "rule-file name")
        );
        if !report.pending.is_empty() {
            summary.push_str(&format!("; {} pending", report.pending.len()));
        }
        summary
    };
    add_skipped(ctx, &active, &mut report);
    report
}
