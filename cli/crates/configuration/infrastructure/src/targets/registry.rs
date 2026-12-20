use crate::context::Context;
use crate::data::{self, Data, doc};
use configuration_application::targets::count;
use configuration_domain::{
    report::Report,
    targets::{
        ARBITER, BUILTIN, LAYOUT, MIRRORS, REGISTRY, REGISTRY_KEYS, root_entry, target_folder,
    },
};
use shared_architecture_domain::gates::{self, Operation};
use shared_digest_infrastructure::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

fn scripts(ctx: &Context<'_>, result: &mut Report) {
    for (name, links) in [("repo-scripts", &ctx.links), ("scripts", &ctx.repo_links)] {
        if links.contains(name) {
            result
                .failures
                .push(format!("{name}/: refusing a symbolic link"));
            return;
        }
    }
    if !ctx.dirs.contains("repo-scripts") {
        // With the directory missing, use the stack's layout to distinguish
        // current recovery advice from the script-era diagnostic.
        let message = if doc(ctx, LAYOUT)
            .dig("dependency_flow.module_policy")
            .as_str()
            == Some(gates::MODULE_POLICY)
        {
            "repo-scripts/: missing; restore the stack's gate definitions (STACK.md)"
        } else {
            "repo-scripts/: missing; the stack ships the repo-root scripts a new app copies (STACK.md)"
        };
        result.failures.push(message.into());
        return;
    }
    let names: BTreeSet<_> = ctx
        .citation_files
        .keys()
        .chain(&ctx.links)
        .chain(&ctx.dirs)
        .filter_map(|p| p.strip_prefix("repo-scripts/"))
        .filter(|p| !p.contains('/'))
        .collect();
    let (mut files, mut compared, mut same) = (0, 0, 0);
    if names.contains(gates::FILE) {
        if !ctx
            .citation_files
            .get(gates::PATH)
            .is_some_and(|text| gates::supported(text.as_bytes()))
        {
            result
                .failures
                .push(format!("{}: invalid native gate manifest", gates::PATH));
            return;
        }
        for name in &names {
            if *name != gates::FILE {
                result.failures.push(format!(
                    "repo-scripts/{name}: unexpected file alongside {}",
                    gates::PATH
                ));
            }
        }
        for op in Operation::REPOSITORY {
            let path = format!("scripts/{}", op.script());
            if ctx.repo_links.contains(path.as_str()) {
                result
                    .failures
                    .push(format!("{path}: refusing a symbolic link"));
            } else if let Some(copy) = ctx.repo_files.get(path.as_str()) {
                compared += 1;
                if format!("{:x}", Sha256::digest(copy.as_bytes())) == op.digest() {
                    same += 1;
                } else {
                    result.failures.push(format!("{path}: differs from the last supported legacy copy. Review local changes and switch to hachi {}",op.name()));
                }
            }
        }
        result.notes.push(format!(
            "native gate manifest: {}, {compared} legacy copies compared, {same} byte-identical",
            gates::PATH
        ));
        return;
    }
    for name in names {
        let key = format!("repo-scripts/{name}");
        let Some(&shipped) = ctx.citation_files.get(key.as_str()) else {
            result
                .failures
                .push(format!("{key}: is not a regular file"));
            continue;
        };
        files += 1;
        let path = format!("scripts/{name}");
        if ctx.repo_links.contains(path.as_str()) {
            result
                .failures
                .push(format!("{path}: refusing a symbolic link"));
            continue;
        }
        let Some(&copy) = ctx.repo_files.get(path.as_str()) else {
            continue;
        };
        compared += 1;
        if copy == shipped {
            same += 1;
        } else {
            result.failures.push(format!(
                "{path}: differs from {key}; a repo-root copy is byte-identical to the stack's copy"
            ));
        }
    }
    result.notes.push(format!(
        "repo-scripts: {} shipped, {compared} compared, {same} byte-identical",
        count(files, "file")
    ));
}

fn rows(ctx: &Context<'_>, fail: &mut Vec<String>) {
    let tree = doc(ctx, REGISTRY).field("tree");
    let roots = tree.field("root_entries").strings();
    if roots.is_none() {
        fail.push(format!("{REGISTRY}: [tree] root_entries is not a list of repo-root entries (the root allow-list, _cross_target.md section 2.1)"));
    }
    let reserved = match tree.get("reserved") {
        Some(item) => item.strings().unwrap_or_else(|| {
            fail.push(format!(
                "{REGISTRY}: [tree] reserved is not a list of repo-root entries"
            ));
            Vec::new()
        }),
        None => Vec::new(),
    };
    for entry in roots
        .iter()
        .flatten()
        .filter(|e| reserved.contains(e))
        .collect::<BTreeSet<_>>()
    {
        fail.push(format!(
            "{REGISTRY}: [tree] \"{entry}\" is both a root entry and reserved"
        ));
    }
    let registry = data::registry(ctx);
    if registry.field(ARBITER).field("status").as_str() != Some("active") {
        fail.push(format!(
            "{REGISTRY}: [targets.{ARBITER}] is missing or not active"
        ));
    }
    let mut owners = BTreeMap::new();
    for (target, row) in registry.entries() {
        let label = format!("{REGISTRY} [targets.{target}]");
        if target == "all" {
            fail.push(format!("{label}: \"all\" cannot be a target id (L-110)"));
        }
        if !row.is_table_like() {
            fail.push(format!("{label} is not a table"));
            continue;
        }
        for key in row
            .entries()
            .into_iter()
            .map(|(k, _)| k)
            .filter(|k| !REGISTRY_KEYS.contains(k))
            .collect::<BTreeSet<_>>()
        {
            fail.push(format!(
                "{label}: unknown key \"{key}\" (the keys are {})",
                REGISTRY_KEYS.join(", ")
            ));
        }
        let status = row.field("status");
        if !matches!(status.as_str(), Some("active" | "later")) {
            fail.push(format!(
                "{label}: status is {}, not one of active, later",
                status.repr()
            ));
        }
        match row.field("mirror").as_bool(){
            None=>fail.push(format!("{label}: mirror is not true or false")),
            Some(false) if MIRRORS.contains(&target)=>fail.push(format!("{label}: mirror must be true: its blueprint keeps shared/_template as a mirror (GENERATION.md section 7, check 8)")),
            _=>{}
        }
        let langs = row.field("languages").strings().unwrap_or_default();
        if langs.is_empty() {
            fail.push(format!(
                "{label}: languages is not a non-empty list of language names"
            ));
        } else if langs.iter().any(|&l| l != l.to_lowercase()) {
            fail.push(format!(
                "{label}: languages are written in lower case (rust, kotlin, c)"
            ));
        }
        if row
            .field("builds")
            .strings()
            .is_none_or(|builds| status.as_str() == Some("active") && builds.is_empty())
        {
            fail.push(format!(
                "{label}: builds is not a list of build names (an active target has one)"
            ));
        }
        let paths = row.field("roots").strings().unwrap_or_default();
        if paths.is_empty() {
            fail.push(format!(
                "{label}: roots is not a non-empty list of repo paths"
            ));
        }
        for root in paths {
            if root.starts_with('/') || root.split('/').any(|p| p == "..") {
                fail.push(format!(
                    "{label}: root \"{root}\" is not a relative repo path"
                ));
                continue;
            }
            if let Some(previous) = owners.insert(root, target) {
                fail.push(format!(
                    "{label}: root \"{root}\" is already claimed by {previous}"
                ));
            }
            let entry = root_entry(root);
            if roots.as_ref().is_some_and(|r| !r.contains(&entry)) {
                fail.push(format!("{label}: root \"{root}\" starts with \"{entry}\", which [tree] root_entries does not list"));
            }
            if reserved.contains(&entry) {
                fail.push(format!(
                    "{label}: root \"{root}\" lies in the reserved \"{entry}\""
                ));
            }
        }
    }
}

fn wiring(ctx: &Context<'_>, fail: &mut Vec<String>) {
    let data = doc(ctx, REGISTRY);
    let registry = data::registry(ctx);
    for target in &ctx.targets {
        for build in registry
            .field(target)
            .field("builds")
            .strings()
            .unwrap_or_default()
        {
            for group in ["justfile_recipes.fan_out", "ci.jobs"] {
                if !data.dig(group).field(build).is_table_like() {
                    fail.push(format!(
                        "{REGISTRY}: {target} builds \"{build}\", but [{group}.{build}] is missing"
                    ));
                }
            }
        }
    }
    let edges = doc(ctx, LAYOUT).dig("dependency_flow.edges");
    if !edges.is_table_like() {
        fail.push(format!("{LAYOUT}: no [dependency_flow.edges] table (the edge allow-list keyed by registry id, _cross_target.md section 2.2)"));
        return;
    }
    for (target, _) in registry.entries() {
        if edges.get(target).is_none() {
            fail.push(format!(
                "{LAYOUT}: [dependency_flow.edges] has no entry for {target}"
            ));
        }
    }
    for (target, list) in edges.entries() {
        let label = format!("{LAYOUT}: [dependency_flow.edges]");
        if registry.get(target).is_none() {
            fail.push(format!(
                "{label} names {target}, which is not a registered target"
            ));
        }
        let Some(allowed) = list.strings() else {
            fail.push(format!("{label} {target} is not a list of registry ids"));
            continue;
        };
        for other in allowed {
            if other == target {
                fail.push(format!("{label} {target} names itself"));
            } else if registry.get(other).is_none() {
                fail.push(format!(
                    "{label} {target} names {other}, which is not a registered target"
                ));
            }
        }
    }
}

pub fn registry(ctx: &Context<'_>) -> Report {
    let mut result = Report::new("registry");
    let top = |name: &&&str| !name.contains('/') && !name.is_empty() && target_folder(name);
    let folders: Vec<_> = ctx.stack_dirs.iter().filter(top).copied().collect();
    for link in ctx.links.iter().filter(top) {
        result.failures.push(format!("{link}: a symbolic link at the stack root; the checker never follows links, so a target here would go unchecked"));
    }
    if !ctx.app_is_example {
        scripts(ctx, &mut result);
    }
    if ctx.citation_files.contains_key(gates::PATH)
        && doc(ctx, LAYOUT)
            .dig("dependency_flow.module_policy")
            .as_str()
            != Some(gates::MODULE_POLICY)
    {
        result.failures.push(format!(
            "{LAYOUT}: {} requires dependency_flow.module_policy = {:?}",
            gates::PATH,
            gates::MODULE_POLICY
        ));
    }
    let registry = ctx.registry();
    let listed = if registry.is_some() {
        format!("{REGISTRY} [targets]")
    } else {
        "the built-in target list".into()
    };
    let fail = &mut result.failures;
    for &folder in &folders {
        if ctx.targets.iter().any(|s| s == folder) {
            continue;
        }
        if ctx.later_targets.iter().any(|s| s == folder) {
            if ctx
                .files
                .keys()
                .any(|p| p.split('/').next() == Some(folder))
            {
                fail.push(format!("{folder}/: registered with status later but holds files; a target becomes active through _cross_target_rules.toml [onboarding] (_cross_target.md section 7.2.1)"));
            }
        } else {
            fail.push(format!("{folder}/: not a registered active target ({listed}); a new target joins only through _cross_target_rules.toml [onboarding] (L-110)"));
        }
    }
    if let Some(rows_table) = registry {
        rows(ctx, fail);
        wiring(ctx, fail);
        let registered = count(rows_table.len(), "target");
        result.summary = if fail.is_empty() {
            format!(
                "{registered} registered ({} active, {} later); every folder under stack/ is a registered active target; roots, tree, edges, fan-out and CI jobs agree",
                ctx.targets.len(),
                ctx.later_targets.len()
            )
        } else {
            format!(
                "{} ({registered} registered)",
                count(fail.len(), "registry problem")
            )
        };
    } else {
        if ctx.files.contains_key(REGISTRY) {
            fail.push(format!(
                "{REGISTRY}: does not parse or has no [targets] table (the target registry, L-110)"
            ));
        } else if ctx.generated.contains(ARBITER) {
            fail.push(format!(
                "{REGISTRY}: missing; it holds the target registry (L-110)"
            ));
        } else {
            result.pending.push(format!("{REGISTRY} [targets] is not generated yet; the built-in list of {} stands in for it",count(BUILTIN.len(),"target folder")));
        }
        result.summary = if fail.is_empty() {
            format!(
                "{} under stack/, each a known target; the registry is pending",
                count(folders.len(), "folder")
            )
        } else {
            count(fail.len(), "registry problem")
        };
    }
    result
}
