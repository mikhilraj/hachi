//! Cross-check the published target registry and the rules used by the CLI.
use shared_architecture_domain::layers::{GRAPHICS_OWNERS, PROFILES, Profile, valid_module};
use shared_serialization_infrastructure::toml;
use std::collections::BTreeSet;
use std::path::Path;

#[test]
fn individual_graphics_crates_only_claim_their_workspace_roles() {
    let workspace = include_str!("../../graphics/folder-structures/workspace.toml")
        .parse::<toml::Table>()
        .unwrap();
    let declared = workspace["members"]
        .as_table()
        .unwrap()
        .values()
        .filter_map(|row| row["path"].as_str()?.strip_prefix("graphics/crates/"))
        .filter(|s| !s.starts_with("shared/"))
        .collect::<BTreeSet<_>>();
    let roles = GRAPHICS_OWNERS
        .iter()
        .flat_map(|(name, layers)| {
            assert!(valid_module(
                "graphics",
                name,
                &layers.iter().copied().collect()
            ));
            layers.iter().map(move |role| format!("{name}/{role}/"))
        })
        .collect::<Vec<_>>();
    assert_eq!(declared, roles.iter().map(String::as_str).collect());
    assert!(!valid_module("graphics", "vulkan", &["domain"].into()));
    assert!(!valid_module(
        "graphics",
        "unknown",
        &["application"].into()
    ));
    assert!(valid_module(
        "python-worker",
        "media",
        &["api", "application", "infrastructure"].into()
    ));
    assert!(!valid_module("python-worker", "media", &["domain"].into()));
}

#[test]
fn every_active_target_has_exactly_one_ownership_profile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let repo = std::fs::read_to_string(root.join("_cross_target/folder-structures/repo.toml"))
        .unwrap()
        .parse::<toml::Table>()
        .unwrap();
    let active = repo["targets"]
        .as_table()
        .unwrap()
        .iter()
        .filter(|(_, row)| row["status"].as_str() == Some("active"))
        .map(|(target, _)| target.as_str())
        .collect::<BTreeSet<_>>();
    let classified = PROFILES
        .iter()
        .map(|(name, _)| *name)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        classified.len(),
        PROFILES.len(),
        "duplicate ownership profile"
    );
    assert_eq!(classified, active);
    for &(target, role) in PROFILES {
        let folders = root.join(target).join("folder-structures");
        let required = match role {
            Profile::Layered | Profile::Sdk => vec![
                "domain",
                "application",
                "infrastructure",
                role.surface().unwrap(),
            ],
            Profile::Client => vec!["presentation"],
            Profile::Desktop => vec!["commands"],
            Profile::Web => vec!["features", "entities", "app"],
            Profile::Worker => vec!["api", "application", "infrastructure"],
            Profile::Contracts => vec!["contracts"],
            Profile::NativeLibrary => vec!["abi", "native"],
            Profile::Graphics | Profile::Extension => vec![],
        };
        assert!(folders.is_dir(), "{target}");
        for layer in required {
            assert!(folders.join(layer).is_dir(), "{target} needs {layer}");
        }
    }
}
