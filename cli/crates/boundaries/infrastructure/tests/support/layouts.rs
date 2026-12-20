//! Read the published path fields as data, without rendering a product.
use super::{LAYOUT, REPO};
use boundaries_domain::modules;
use boundaries_infrastructure::registry::parse;
use shared_architecture_domain::layers::{Layer, profile};
use shared_serialization_infrastructure::toml::Table;
use std::{collections::BTreeSet, fs, path::Path};

fn visit(dir: &Path, inspect: &mut impl FnMut(&Path, Table)) {
    for item in fs::read_dir(dir).unwrap() {
        let item = item.unwrap();
        let kind = item.file_type().unwrap();
        let path = item.path();
        if kind.is_dir() {
            visit(&path, inspect);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "toml") {
            let doc = fs::read_to_string(&path)
                .unwrap()
                .parse()
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            inspect(&path, doc);
        }
    }
}

// A declared layer can be a literal or the Kotlin template's {layer} slot.
// Check the first module segment only. Nested headers can repeat that name.
fn layer_paths(doc: &Table, layer: &str, file: &Path, check: &impl Fn(&str)) {
    assert_eq!(
        doc["category"]["layer"].as_str(),
        Some(layer),
        "{}",
        file.display()
    );
    let paths = doc["paths"].as_table().unwrap();
    let app = paths
        .get("sources_path")
        .unwrap_or_else(|| &paths["app_path"]);
    if paths.get("target_kind").and_then(|v| v.as_str()) == Some("kernel") {
        // Identifiers have one owner regardless of the consuming feature.
        assert_eq!(layer, "domain", "{}", file.display());
        let source = app.as_str().unwrap();
        assert_eq!(paths["shared_path"], *app, "{}", file.display());
        let owner = paths["swift_target"].as_str().unwrap();
        assert_eq!(owner, "{swift_module_prefix}Kernel", "{}", file.display());
        let segment = paths["directory_segment"].as_str().unwrap();
        assert_eq!(
            source,
            format!("ios/swift-sdk/Sources/{owner}/{segment}"),
            "{}",
            file.display()
        );
        check(source);
        return;
    }
    if app.as_str() == Some("") {
        // Fixed Cargo facades belong to one named shared crate. A missing
        // feature path elsewhere must not silently drop a layer from the test.
        let category = doc["category"]["name"].as_str().unwrap();
        let expected = format!("crates/shared/{category}/{layer}/src/{category}");
        assert_eq!(
            paths["shared_path"].as_str(),
            Some(expected.as_str()),
            "{}",
            file.display()
        );
        check(&expected);
        return;
    }
    for (field, shared) in [(app, false), (&paths["shared_path"], true)] {
        let path = field.as_str().unwrap();
        check(path);
        let label = file.display();
        if let Some((owner, tail)) = path.split_once("/{module}/") {
            let slot = tail.split('/').next().unwrap();
            assert!(
                slot == layer || slot == "{layer}",
                "{label}: {path} should use {layer}"
            );
            assert_eq!(owner.ends_with("/shared"), shared, "{label}: {path}");
        } else if let Some((owner, tail)) = path.split_once("{Module}") {
            // SwiftPM embeds the owner and role in the name of the source target.
            let slot = tail.split('/').next().unwrap();
            assert!(
                slot.eq_ignore_ascii_case(layer),
                "{label}: {path} should use {layer}"
            );
            assert_eq!(owner.ends_with("Shared"), shared, "{label}: {path}");
        } else {
            panic!("{label}: missing module owner in {path}");
        }
    }
}

#[test]
fn shipped_layouts_resolve_to_their_owning_target_and_layer() {
    let rules = parse(REPO, LAYOUT).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let mut folders = BTreeSet::new();
    for item in fs::read_dir(root).unwrap() {
        let item = item.unwrap();
        let dir = item.path().join("folder-structures");
        if !item.file_type().unwrap().is_dir() || dir.is_symlink() || !dir.is_dir() {
            continue;
        }
        let target = item.file_name().into_string().unwrap();
        let role = profile(&target).unwrap_or_else(|| panic!("no profile for {target}"));
        let mut layers = BTreeSet::new();
        visit(&dir, &mut |file, doc| {
            let check = |path: &str| {
                // Older Cargo layouts use workspace-relative source paths.
                let mut source = path.to_owned();
                if path.starts_with("crates/") || path.starts_with("src/") {
                    let (base, _) = rules.roots.iter().find(|(_, row)| **row == target).unwrap();
                    source.insert_str(0, base);
                }
                let path = source.as_str();
                assert_eq!(
                    rules.owner(path),
                    Some(target.as_str()),
                    "{}: {path}",
                    file.display()
                );
                if let Some(problem) = modules::placement(&target, path) {
                    panic!("{}: {path}: {problem}", file.display());
                }
            };
            let relative = file.strip_prefix(&dir).unwrap().to_string_lossy();
            if role.surface().is_some()
                && let Some((layer, _)) = relative.split_once(std::path::MAIN_SEPARATOR)
                && Layer::parse(layer).is_some()
            {
                layer_paths(&doc, layer, file, &check);
                layers.insert(layer.to_owned());
            }
            let Some(examples) = doc.get("examples").and_then(|v| v.as_table()) else {
                return;
            };
            for (key, value) in examples {
                // Source examples begin with a path, sometimes followed by prose.
                // Generated output can be owned by a different target. Negative
                // examples, sibling references and unresolved submodules do not
                // identify a source owned by this template.
                if key.ends_with("_example")
                    && !matches!(key.as_str(), "output_example" | "not_owner_example")
                    && let Some(path) = value
                        .as_str()
                        .and_then(|v| v.split_whitespace().next())
                        .map(|v| v.trim_end_matches([':', ',']))
                    && path.contains('/')
                    && !path.starts_with("../")
                    && !path.contains("{submodule}")
                    && path.rsplit_once('.').is_some_and(|(_, ext)| {
                        matches!(
                            ext,
                            "rs" | "kt"
                                | "swift"
                                | "py"
                                | "ts"
                                | "tsx"
                                | "js"
                                | "jsx"
                                | "c"
                                | "h"
                                | "cpp"
                                | "hpp"
                                | "goose"
                        )
                    })
                {
                    check(path);
                }
            }
        });
        if let Some(surface) = role.surface() {
            // Each target ships a complete layer catalog even if an individual
            // consumer module has no external adapters.
            assert!(
                layers.contains("infrastructure"),
                "{target} has no infrastructure templates"
            );
            assert!(
                layers.contains(surface),
                "{target} has no {surface} templates"
            );
            assert!(
                role.module_problems("sample", &layers.iter().map(String::as_str).collect())
                    .is_empty(),
                "{target}: {layers:?}"
            );
        }
        folders.insert(target);
    }
    assert_eq!(folders, rules.roots.values().cloned().collect());
}

#[test]
fn every_target_publishes_its_dependency_policy() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let rules = parse(REPO, LAYOUT).unwrap();
    assert_eq!(
        rules.module_policy,
        boundaries_domain::registry::ModulePolicy::DddV1
    );
    for target in rules.edges.keys() {
        let (file, id) = match target.as_str() {
            "_cross_target" => ("organization/monorepo-layout.toml", "monorepo-layout"),
            "graphics" => ("layer-dependencies.toml", "layer-dependencies"),
            _ => (
                "_cross_cutting/layer-dependencies.toml",
                "layer-dependencies",
            ),
        };
        let path = root.join(target).join("design-rules").join(file);
        let doc: Table = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
            .parse()
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let meta = &doc["metadata"];
        assert_eq!(meta["rule_id"].as_str(), Some(id), "{target}");
        assert_eq!(meta["severity"].as_str(), Some("error"), "{target}");
        if target == "_cross_target" || meta.get("binds").is_some() {
            let bound: BTreeSet<_> = meta["binds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect();
            let expected = if target == "_cross_target" {
                rules.edges.keys().map(String::as_str).collect()
            } else {
                BTreeSet::from([target.as_str()])
            };
            assert_eq!(bound, expected, "{target}");
        }
    }
}

#[test]
fn graphics_feature_owners_match_workspace_members() {
    use shared_architecture_domain::layers::GRAPHICS_OWNERS;
    let workspace: Table =
        include_str!("../../../../../../graphics/folder-structures/workspace.toml")
            .parse()
            .unwrap();
    // Shared capabilities and the composition roots outside crates/ are not features.
    // The reserved Metal member is a valid owner even before adoption.
    let actual: BTreeSet<_> = workspace["members"]
        .as_table()
        .unwrap()
        .values()
        .filter_map(|m| m["path"].as_str().unwrap().strip_prefix("graphics/crates/"))
        .filter(|path| !path.starts_with("shared/"))
        .map(|path| path.trim_end_matches('/').split_once('/').unwrap())
        .collect();
    let expected = GRAPHICS_OWNERS
        .iter()
        .flat_map(|&(owner, layers)| layers.iter().map(move |&layer| (owner, layer)))
        .collect();
    assert_eq!(actual, expected);
}
