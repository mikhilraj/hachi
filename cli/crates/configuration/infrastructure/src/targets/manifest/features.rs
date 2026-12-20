use crate::context::Context;
use crate::data::{Data, doc, feature_scope_rows, quote};
use configuration_domain::{report::Report, targets::FEATURES};
use shared_serialization_infrastructure::toml_edit::Item;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Scope<'a> {
    pub ids: BTreeSet<&'a str>,
    pub current: BTreeSet<&'a str>,
    pub deferred: BTreeSet<&'a str>,
}

fn phases<'a>(
    fail: &mut Vec<String>,
    known: &BTreeSet<&str>,
    table: &'a Item,
    key: &str,
) -> Option<BTreeSet<&'a str>> {
    if key != "phase_1" && table.get(key).is_none() {
        return Some(BTreeSet::new());
    }
    let Some(values) = table.field(key).strings() else {
        fail.push(format!(
            "{FEATURES}: [phases] {key} is not a list of feature ids"
        ));
        return None;
    };
    let ids: BTreeSet<_> = values.into_iter().collect();
    for id in ids.difference(known) {
        fail.push(format!(
            "{FEATURES}: [phases] {key} names unknown feature id {}",
            quote(id)
        ));
    }
    Some(ids)
}

type Owners<'a> = Vec<(String, BTreeMap<&'a str, &'a Item>)>;

fn owners<'a>(rows: &[&'a Item], active: &BTreeSet<&str>) -> Owners<'a> {
    let mut groups: Owners<'a> = Vec::new();
    for row in rows {
        if let Some(target) = row.field("target").as_str()
            && active.contains(target)
            && let Some(name) = row.field("name").as_str()
        {
            let key = if target == "rust-backend" {
                "backend".to_owned()
            } else {
                target.replace('-', "_")
            };
            if let Some((_, modules)) = groups.iter_mut().find(|(k, _)| *k == key) {
                modules.insert(name, *row);
            } else {
                groups.push((key, BTreeMap::from([(name, *row)])));
            }
        }
    }
    groups
}

fn check_owners(row: &Item, id: &str, modules: &Owners<'_>, fail: &mut Vec<String>) {
    let owners = row.field("owners");
    if !owners.is_none() && !owners.is_table_like() {
        fail.push(format!("{FEATURES}: {id} owners must be a table"));
        return;
    }
    for (key, group) in modules {
        let implementing = |module: &&Item| {
            module
                .field("features")
                .strings()
                .is_some_and(|values| values.contains(&id))
        };
        let owner = owners.field(key);
        if owner.is_none() {
            if group.values().any(implementing) {
                fail.push(format!("{FEATURES}: {id} requires owners.{key}"));
            }
        } else if owner.as_str() == Some("none") && !group.values().any(implementing) {
            continue;
        } else if let Some(module) = owner.as_str().and_then(|s| group.get(s)) {
            if !implementing(module) {
                fail.push(format!(
                    "{FEATURES}: owners.{key} module {} does not implement {id}",
                    owner.repr()
                ));
            } else if row.field("phase").as_integer() == Some(1)
                && module.field("phase").as_integer() == Some(2)
            {
                fail.push(format!(
                    "{FEATURES}: phase-1 feature {id} names phase-2 module {} in owners.{key}",
                    owner.repr()
                ));
            }
        } else {
            fail.push(format!(
                "{FEATURES}: {id} owners.{key} names unknown module {}",
                owner.repr()
            ));
        }
    }
}

pub(super) fn read<'a>(
    ctx: &Context<'a>,
    result: &mut Report,
    rows: &[&Item],
    active: &BTreeSet<&str>,
) -> Scope<'a> {
    let mut scope = Scope::default();
    let data = doc(ctx, FEATURES);
    if data.is_none() {
        result
            .failures
            .push(format!("{FEATURES}: missing or does not parse"));
        return scope;
    }
    let groups = owners(rows, active);
    for row in feature_scope_rows(data, result) {
        let id = row.field("id").as_str().unwrap();
        scope.ids.insert(id);
        let phase = row.field("phase");
        match phase.as_integer() {
            Some(1) => {
                scope.current.insert(id);
            }
            Some(2) => {
                scope.deferred.insert(id);
            }
            _ if !phase.is_none() => result
                .failures
                .push(format!("{FEATURES}: {id} invalid phase {}", phase.repr())),
            _ => {}
        }
        check_owners(row, id, &groups, &mut result.failures);
    }
    let table = data.field("phases");
    let mut phase = |key| phases(&mut result.failures, &scope.ids, table, key);
    let current = phase("phase_1");
    let later = phase("phase_2").unwrap_or_default();
    let split = phase("split").unwrap_or_default();
    if let Some(first) = current {
        for id in scope.current.difference(&first) {
            result.failures.push(format!(
                "{FEATURES}: phase-1 feature {id} is missing from [phases] phase_1"
            ));
        }
        scope.current.extend(first);
        scope.deferred.extend(scope.ids.difference(&scope.current));
    }
    scope.deferred.extend(later.difference(&split));
    scope
}
