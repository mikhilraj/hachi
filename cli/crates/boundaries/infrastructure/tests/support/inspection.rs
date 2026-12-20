use boundaries_infrastructure::{
    inspect::{Snapshot, check, is_input},
    registry::parse,
};
use std::collections::{BTreeMap, BTreeSet};

pub fn inspect(files: &[(&str, &str)]) -> Vec<String> {
    inspect_with_policy(files, true)
}

pub fn inspect_with_policy(files: &[(&str, &str)], current: bool) -> Vec<String> {
    let mut rules = parse(
        include_str!("../../../../../../_cross_target/folder-structures/repo.toml"),
        include_str!(
            "../../../../../../_cross_target/design-rules/organization/monorepo-layout.toml"
        ),
    )
    .unwrap();
    if !current {
        rules.module_policy = boundaries_domain::registry::ModulePolicy::Legacy;
    }
    let sources = files
        .iter()
        .filter(|(p, _)| is_input(p))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect::<BTreeMap<_, _>>();
    let paths = files.iter().map(|(k, _)| k.to_string()).collect();
    let empty = BTreeSet::new();
    check(
        &Snapshot {
            root: "/repo",
            paths: &paths,
            missing: &empty,
            reserved: &empty,
            sources: &sources,
            links: &BTreeMap::new(),
        },
        &rules,
    )
    .violations
}
