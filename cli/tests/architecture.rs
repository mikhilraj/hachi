//! Cross-check the published target registry and the rules used by the CLI.
use shared_architecture_domain::layers::{PROFILES, Profile};
use std::collections::BTreeSet;
use std::path::Path;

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
