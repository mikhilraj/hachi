//! Public module-layer checks from scripts/tests/test_module_profiles.py.
//! The registry and graphics owner inventory are covered in architecture.rs.
use configuration_application::targets::module_layers;
use shared_architecture_domain::layers::{PROFILES, Profile};
use shared_serialization_infrastructure::toml;
use std::collections::BTreeSet;

fn valid(target: &str, layers: &[&str]) -> bool {
    let mut failures = Vec::new();
    module_layers(&mut failures, target, None, layers, "sample", "layers");
    failures.is_empty()
}

#[test]
fn check_every_layer_subset_and_duplicate() {
    for &(target, profile) in PROFILES {
        match profile {
            Profile::Layered | Profile::Sdk => {
                let (facade, foreign) = if profile == Profile::Sdk {
                    ("api", "presentation")
                } else {
                    ("presentation", "api")
                };
                let roles = [
                    "domain",
                    "application",
                    "infrastructure",
                    facade,
                    foreign,
                    "testing",
                ];
                for mask in 0..64 {
                    let has = |i: usize| mask & (1 << i) != 0;
                    let selected = roles
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &name)| has(i).then_some(name))
                        .collect::<Vec<_>>();
                    let legal = has(0) && (has(1) || !has(3)) && !has(4) && !has(5);
                    assert_eq!(valid(target, &selected), legal, "{target} {selected:?}");
                }
                assert!(!valid(target, &["domain", "domain"]));
            }
            Profile::Client => {
                assert!(valid(target, &["presentation"]));
                for layer in [
                    "api",
                    "domain",
                    "application",
                    "testing",
                    "common",
                    "composition_root",
                ] {
                    assert!(!valid(target, &["presentation", layer]));
                    assert!(!valid(target, &[layer]));
                }
            }
            Profile::Desktop => {
                assert!(valid(target, &["commands"]));
                assert!(!valid(target, &["app"]));
            }
            Profile::Web => {
                for layer in ["app", "features", "entities"] {
                    assert!(valid(target, &[layer]));
                }
                assert!(!valid(target, &["features", "entities"]));
            }
            Profile::Worker => {
                assert!(valid(target, &["api"]));
                assert!(valid(target, &["application", "infrastructure", "api"]));
                assert!(!valid(target, &["domain"]));
                assert!(!valid(target, &["testing"]));
            }
            Profile::Graphics => (),
            _ => assert!(!valid(target, &["presentation"])),
        }
    }
}

#[test]
fn module_diagnostics_keep_all_prerequisites_and_the_declared_owner() {
    let mut failures = Vec::new();
    module_layers(
        &mut failures,
        "kotlin-sdk",
        Some("orders"),
        &["api", "testing"],
        "sample",
        "['api', 'testing']",
    );
    assert_eq!(failures.len(), 3);
    assert!(failures[0].contains("must include 'domain'"));
    assert!(failures[1].contains("'api' without 'application'"));
    assert!(failures[2].ends_with("api, application, domain, infrastructure"));
    for (owner, valid) in [("webgpu", true), ("vulkan", false), ("other", false)] {
        failures.clear();
        module_layers(
            &mut failures,
            "graphics",
            Some(owner),
            &["presentation"],
            "sample",
            "['presentation']",
        );
        assert_eq!(failures.is_empty(), valid, "{owner} {failures:?}");
    }
}

#[test]
fn all_shipped_module_samples_use_product_roles() {
    let template = include_str!("../../../templates/product/product.toml");
    let mut targets = BTreeSet::new();
    for part in template.split("# [sample target=").skip(1) {
        let body = part.split_once("# [end sample]").unwrap().0;
        let code = &body[body.find("# [[modules]]").unwrap()..];
        let source = code
            .lines()
            .map(|line| line.strip_prefix("# ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");
        let doc = source.parse::<toml::Table>().unwrap();
        for module in doc["modules"].as_array().unwrap() {
            let target = module["target"].as_str().unwrap();
            let layers = module["layers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>();
            assert!(valid(target, &layers), "{target} {layers:?}");
            targets.insert(target.to_owned());
        }
    }
    let expected = PROFILES
        .iter()
        .filter(|(_, p)| {
            matches!(
                p,
                Profile::Layered | Profile::Sdk | Profile::Client | Profile::Desktop | Profile::Web
            )
        })
        .map(|(name, _)| name.to_string())
        .collect::<BTreeSet<_>>();
    assert_eq!(targets, expected);
}
