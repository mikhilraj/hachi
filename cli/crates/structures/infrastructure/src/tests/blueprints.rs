//! Keep the diagrams, build fan-out and target descriptions in sync with the registry.
use shared_serialization_infrastructure::toml;
use std::{collections::BTreeSet, fs, path::Path};
use structures_domain::maps::REGISTRY;

pub(super) fn stack_text(path: &str) -> String {
    let stack = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(4)
        .unwrap();
    fs::read_to_string(stack.join(path)).unwrap()
}

#[test]
fn documented_roots_and_builds_match_the_registry() {
    let repo = stack_text(REGISTRY).parse::<toml::Table>().unwrap();
    let mut expected = repo["tree"]["root_entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry.as_str().unwrap())
        .collect::<Vec<_>>();
    expected.sort_unstable();
    for name in [
        "_blueprints/_cross_target.md",
        "_blueprints/structures/README.md",
    ] {
        let text = stack_text(name);
        let diagram = text
            .split_once("<repo root>/")
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0;
        let mut roots = diagram
            .lines()
            .filter_map(|line| {
                line.strip_prefix("├── ")
                    .or_else(|| line.strip_prefix("└── "))
            })
            .filter_map(|line| line.split_whitespace().next())
            .collect::<Vec<_>>();
        roots.sort_unstable();
        assert_eq!(roots, expected, "{name}");
    }
    let builds = repo["targets"]
        .as_table()
        .unwrap()
        .values()
        .filter(|row| row["status"].as_str() == Some("active"))
        .flat_map(|row| row["builds"].as_array().unwrap())
        .map(|name| name.as_str().unwrap())
        .collect::<BTreeSet<_>>();
    let recipes = &repo["justfile_recipes"];
    let order = recipes["common"]["test"]
        .as_str()
        .unwrap()
        .split_once("in the order ")
        .unwrap()
        .1
        .split_once(", and fails")
        .unwrap()
        .0;
    let mut names = order.split(", ").collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, builds.iter().copied().collect::<Vec<_>>());
    for build in builds {
        assert!(recipes["fan_out"].get(build).is_some(), "{build}");
        assert!(repo["ci"]["jobs"].get(build).is_some(), "{build}");
    }
}

#[test]
fn registry_descriptions_include_the_app_and_tooling() {
    let generation = stack_text("_blueprints/GENERATION.md");
    for prefix in ["- **Which folders are targets.", "| 9 | "] {
        let line = generation
            .lines()
            .find(|line| line.starts_with(prefix))
            .unwrap();
        for folder in ["product/", "cli/", "skills/"] {
            assert!(line.contains(folder), "{folder}");
        }
    }
}

#[test]
fn android_layout_matches_the_sdk_project_inventory() {
    let mut layouts = Vec::new();
    for name in [
        "_blueprints/kotlin-app.md",
        "_blueprints/_cross_target.md",
        "_blueprints/structures/README.md",
    ] {
        let blueprint = stack_text(name);
        let sdk = blueprint
            .lines()
            .find(|line| {
                ["sdk/", "kotlin-sdk", "Gradle projects"]
                    .iter()
                    .all(|s| line.contains(s))
            })
            .unwrap();
        assert!(sdk.contains("31 Gradle projects"), "{name}");
        layouts.push(sdk.to_owned());
    }
    assert_eq!(layouts[1], layouts[2]);
    assert!(layouts[1].contains("shared/{ffi,keystore}/infrastructure/"));
    assert!(
        layouts[1].contains("shared/{core,observability}/{domain,application,infrastructure}/")
    );
}
