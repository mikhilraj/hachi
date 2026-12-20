mod features;
mod pin;
mod prose;
use crate::context::Context;
use crate::data::{Data, children, doc, quote, registry};
use configuration_application::targets::{count, module_layers};
use configuration_domain::{
    report::Report,
    targets::{ARBITER, FEATURES, MANIFEST},
};
use shared_architecture_domain::layers::{ExportProblem, GRAPHICS_OWNERS, validate_exports};
use shared_serialization_infrastructure::toml_edit::Item;
use std::collections::{BTreeMap, BTreeSet};

const ROLES: [(&str, &str, &str); 4] = [
    ("device-module", "kotlin-sdk", "{device_module}"),
    ("permission-module", "kotlin-sdk", "{permission_module}"),
    ("surface-module", "kotlin-sdk", "{surface_module}"),
    (
        "worker-contract",
        "rust-backend",
        "{worker_contract_module}",
    ),
];

fn enabled(ctx: &Context<'_>, target: &str) -> bool {
    registry(ctx).field(target).field("status").as_str() == Some("active")
}

fn exemptions<'a>(
    ctx: &Context<'_>,
    item: &'a Item,
    fail: &mut Vec<String>,
) -> BTreeMap<&'a str, String> {
    let mut result = BTreeMap::new();
    if item.is_none() {
        return result;
    }
    let Some(rows) = item.list() else {
        fail.push(format!(
            "{MANIFEST}: [targets] exemptions is not a list of tables"
        ));
        return result;
    };
    for (index, row) in rows.into_iter().enumerate() {
        let label = format!("[[targets.exemptions]] row {}", index + 1);
        if !row.is_table_like() {
            fail.push(format!("{label}: is not a table"));
            continue;
        }
        let Some(target) = row.field("target").as_str().filter(|s| !s.is_empty()) else {
            fail.push(format!("{label}: target is not a registry id"));
            continue;
        };
        let reason = row.field("reason");
        let message = reason
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| reason.repr());
        if result.insert(target, message).is_some() {
            fail.push(format!("{label}: target {} is exempt twice", quote(target)));
        }
        if !enabled(ctx, target) {
            fail.push(format!(
                "{label}: target {} is not an active registry id",
                quote(target)
            ));
        }
        if reason.as_str().is_none_or(|s| s.trim().is_empty()) {
            fail.push(format!("{label}: target {} has no reason", quote(target)));
        }
    }
    result
}

fn layers(
    ctx: &Context<'_>,
    fail: &mut Vec<String>,
    label: &str,
    row: &Item,
    target: Option<&str>,
    name: Option<&str>,
) {
    let item = row.field("layers");
    let (layers, description) = if let Some(values) = item.list() {
        (values, item.repr())
    } else {
        fail.push(format!("{label}: layers is not a list of layer names"));
        (Vec::new(), "[]".into())
    };
    let known = target.and_then(|t| {
        let root = format!("{t}/folder-structures");
        if !ctx.dirs.contains(root.as_str()) {
            fail.push(format!("{label}: target {} has no {root}/", quote(t)));
            return None;
        }
        if t == "graphics" {
            Some(
                GRAPHICS_OWNERS
                    .iter()
                    .flat_map(|(_, v)| v.iter().copied())
                    .collect(),
            )
        } else {
            Some(children(ctx, &root))
        }
    });
    let mut names = Vec::new();
    for layer in layers {
        if let Some(value) = layer.as_str() {
            names.push(value);
            if let Some(t) = target
                && known.as_ref().is_some_and(|set| !set.contains(value))
            {
                fail.push(format!(
                    "{label}: layer {} is not under {t}/folder-structures/",
                    quote(value)
                ));
            }
        } else {
            fail.push(format!("{label}: layer {} is not a string", layer.repr()));
        }
    }
    match validate_exports(
        target.unwrap_or_default(),
        names.contains(&"presentation"),
        row.get("exports").map(Item::as_bool),
    ) {
        Ok(()) => {}
        Err(ExportProblem::NotBoolean) => fail.push(format!("{label}: exports must be a boolean")),
        Err(ExportProblem::PresentationMismatch) => fail.push(format!(
            "{label}: rust-sdk exports={} must match presence of 'presentation' in layers {description} (S-65)",
            row.field("exports").repr()
        )),
    }
    if let Some(t) = target {
        module_layers(fail, t, name, &names, label, &description);
    }
}

#[derive(Default)]
struct Modules<'a> {
    seen: BTreeMap<(&'a str, &'a str), usize>,
    covered: BTreeSet<&'a str>,
    targets: BTreeMap<&'a str, usize>,
    later: Vec<String>,
    roles: BTreeMap<&'a str, Vec<&'a str>>,
}

impl<'a> Modules<'a> {
    fn row(
        &mut self,
        ctx: &Context<'_>,
        result: &mut Report,
        scope: &features::Scope<'_>,
        active: &BTreeSet<&str>,
        index: usize,
        row: &'a Item,
    ) {
        let fail = &mut result.failures;
        let mut label = format!("[[modules]] row {index}");
        if !row.is_table_like() {
            fail.push(format!("{label}: is not a table"));
            return;
        }
        let name = row.field("name").as_str().filter(|s| !s.trim().is_empty());
        if let Some(n) = name {
            label.push_str(&format!(" (\"{n}\")"));
        } else {
            fail.push(format!("{label}: name is not a non-empty string"));
        }
        let target = row.field("target").as_str().filter(|s| !s.is_empty());
        match target {
            None => fail.push(format!("{label}: target is not a registry id")),
            Some(t) if !enabled(ctx, t) => fail.push(format!(
                "{label}: target {} is not an active registry id",
                quote(t)
            )),
            Some(t) if !active.contains(t) => fail.push(format!(
                "{label}: target {} is not in [targets] active",
                quote(t)
            )),
            _ => {}
        }
        let phase = row.field("phase").as_integer();
        if !matches!(phase, Some(1 | 2)) {
            fail.push(format!(
                "{label}: phase {} is not 1 or 2",
                row.field("phase").repr()
            ));
        }
        let features = row.field("features").list().unwrap_or_default();
        if features.is_empty() {
            fail.push(format!(
                "{label}: features is not a non-empty list of feature ids"
            ));
        }
        for value in features {
            match value.as_str(){
                None=>fail.push(format!("{label}: feature id {} is not a string",value.repr())),
                Some(f) if !scope.ids.is_empty()&&!scope.ids.contains(f)=>fail.push(format!("{label}: feature id {} is not in {FEATURES}",quote(f))),
                Some(f) if phase==Some(1)&&scope.deferred.contains(f)=>fail.push(format!("{MANIFEST}: {label}: phase-1 module references phase-2 feature {} in {FEATURES}",quote(f))),
                Some(f) if phase==Some(1)=>{self.covered.insert(f);}
                _=>{}
            }
        }
        layers(ctx, fail, &label, row, target, name);
        let roles = row.field("roles");
        if let Some(values) = roles.list() {
            for value in values {
                if let Some(&(role, t, _)) =
                    ROLES.iter().find(|(r, _, _)| value.as_str() == Some(*r))
                {
                    if target != Some(t) || phase != Some(1) {
                        fail.push(format!(
                            "{label}: role '{role}' belongs on a phase-1 {t} row"
                        ));
                    } else {
                        self.roles
                            .entry(role)
                            .or_default()
                            .push(name.unwrap_or("None"));
                    }
                } else {
                    fail.push(format!("{label}: role {} is not one of device-module, permission-module, surface-module, worker-contract",value.repr()));
                }
            }
        } else if !roles.is_none() {
            fail.push(format!("{label}: roles is not a list of role names"));
        }
        if let Some(t) = target {
            if let Some(n) = name {
                let previous = *self.seen.entry((n, t)).or_insert(index);
                if previous != index {
                    fail.push(format!(
                        "{label}: duplicate (name, target) pair ({}, {}), already row {previous}",
                        quote(n),
                        quote(t)
                    ));
                }
            }
            *self.targets.entry(t).or_default() += 1;
        }
        if phase == Some(2) {
            self.later
                .push(format!("{}/{}", name.unwrap_or("?"), target.unwrap_or("?")));
        }
    }

    fn complete(
        &self,
        result: &mut Report,
        active: &BTreeSet<&str>,
        exempt: BTreeMap<&str, String>,
        scope: &features::Scope<'_>,
    ) {
        let fail = &mut result.failures;
        if !active.contains(ARBITER) {
            fail.push(format!(
                "{MANIFEST}: [targets] active must name '{ARBITER}' (the arbiter every app uses)"
            ));
        }
        for &t in active {
            match (self.targets.get(t),exempt.contains_key(t)){
                (None,false)=>fail.push(format!("{MANIFEST}: active target {} has no [[modules]] row and no [[targets.exemptions]] row with a reason",quote(t))),
                (Some(&n),true)=>fail.push(format!("{MANIFEST}: target {} is exempt from the module manifest but has {}",quote(t),count(n,"[[modules]] row"))),
                _=>{}
            }
        }
        for (t, reason) in exempt {
            if !self.targets.contains_key(t) {
                result
                    .notes
                    .push(format!("exempt from [[modules]]: {t} ({reason})"));
            }
        }
        for f in scope.current.difference(&self.covered) {
            fail.push(format!("{MANIFEST}: phase-1 feature {f} has no module"));
        }
        for (role, t, token) in ROLES {
            if !active.contains(t) || role == "worker-contract" && !active.contains("python-worker")
            {
                continue;
            }
            let holders = self.roles.get(role).map(Vec::as_slice).unwrap_or(&[]);
            if let [holder] = holders {
                result.notes.push(format!("{token} = {holder}"));
            } else {
                fail.push(format!("{MANIFEST}: role '{role}' (token {token}) must be held by exactly one row, found {}",holders.len()));
            }
        }
    }
}

pub fn manifest(ctx: &Context<'_>) -> Report {
    let mut result = Report::new("manifest");
    let data = doc(ctx, MANIFEST);
    if data.is_none() {
        result.summary = format!("{MANIFEST}: missing or does not parse");
        result.failures.push(result.summary.clone());
        return result;
    }
    let values = data.dig("targets.active").strings();
    let selected = values.is_some();
    let mut active = BTreeSet::new();
    if let Some(values) = values {
        for target in values {
            if !enabled(ctx, target) {
                result.failures.push(format!(
                    "{MANIFEST}: [targets] active names {}, not an active registry id",
                    quote(target)
                ));
            }
            active.insert(target);
        }
    } else {
        result.failures.push(format!(
            "{MANIFEST}: [targets] active is not a list of registry ids"
        ));
    }
    let exempt = exemptions(ctx, data.dig("targets.exemptions"), &mut result.failures);
    let rows = data.field("modules").list().unwrap_or_default();
    if rows.is_empty() {
        result
            .failures
            .push(format!("{MANIFEST}: no [[modules]] rows"));
        result.summary = count(result.failures.len(), "manifest problem");
        return result;
    }
    let scope = features::read(ctx, &mut result, &rows, &active);
    let mut modules = Modules::default();
    for (index, row) in rows.iter().enumerate() {
        modules.row(ctx, &mut result, &scope, &active, index + 1, row);
    }
    modules.complete(&mut result, &active, exempt, &scope);
    let paths = prose::check(ctx, &mut result, &active, selected);
    pin::check(ctx, &mut result);
    result.summary = if result.failures.is_empty() {
        format!(
            "{} rows over {} target(s), {} phase-2 row(s), {} target(s) in [targets] active with a module row or an exemption, {paths} prose product path(s) checked: every listed target is an active registry id, every feature id known, every layer present, every phase-1 feature covered, (name, target) unique",
            rows.len(),
            modules.targets.len(),
            modules.later.len(),
            active.len()
        )
    } else {
        format!(
            "{} in the module manifest",
            count(result.failures.len(), "problem")
        )
    };
    for (target, n) in modules.targets {
        result.notes.push(format!("{target}: {}", count(n, "row")));
    }
    if !modules.later.is_empty() {
        result
            .notes
            .push(format!("phase-2 rows: {}", modules.later.join(", ")));
    }
    result
}
