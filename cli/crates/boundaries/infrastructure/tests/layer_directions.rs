//! Compare the actual language front ends on the same feature. Fixed
//! capabilities and cross-owner dependencies have additional restrictions.
#[path = "support/inspection.rs"]
mod inspection;

use inspection::{inspect, inspect_with_policy};

#[test]
fn ordinary_modules_agree_on_all_distinct_layer_directions() {
    let layers = [
        ("domain", "domain", "Domain"),
        ("application", "application", "Application"),
        ("infrastructure", "infrastructure", "Infrastructure"),
        ("presentation", "api", "Api"),
    ];
    for (src, api_src, swift_src) in layers {
        for (dst, api_dst, swift_dst) in layers {
            if src == dst {
                continue;
            }
            let allowed = matches!(
                (src, dst),
                ("application", "domain")
                    | ("infrastructure", "domain" | "application")
                    | ("presentation", "application")
            );
            let mut files = vec![
                (
                    format!("android/sdk/books/{api_src}/build.gradle.kts"),
                    format!(
                        r#"dependencies {{ implementation(project(":sdk:books:{api_dst}")) }}"#
                    ),
                ),
                (
                    format!("ios/swift-sdk/Sources/DemoSdkBooks{swift_src}/File.swift"),
                    format!("import DemoSdkBooks{swift_dst}"),
                ),
                (
                    format!("ts-sdk/src/modules/books/{api_src}/index.ts"),
                    format!("import '../{api_dst}/index.js';"),
                ),
                (
                    format!("wasm/worker/src/{src}/index.ts"),
                    format!("import '../{dst}/index.js';"),
                ),
            ];
            for workspace in ["backend", "sdk", "runtime", "wasm"] {
                files.push((
                    format!("{workspace}/crates/books/{src}/Cargo.toml"),
                    format!("dependencies.edge={{path='../{dst}'}}"),
                ));
            }
            for family in ["sdk", "backend", "runtime"] {
                let (from, to) = if family == "sdk" {
                    (api_src, api_dst)
                } else {
                    (src, dst)
                };
                files.push((
                    format!("goose-{family}/modules/books/{from}/use.goose"),
                    format!("import modules.books.{to}.item;"),
                ));
                for (language, ext) in [("c", "h"), ("cpp", "hpp")] {
                    let base = format!("{language}-{family}/modules/books");
                    files.push((
                        format!("{base}/{from}/use.{ext}"),
                        format!(r#"#include "../{to}/item.{ext}""#),
                    ));
                    files.push((format!("{base}/{to}/item.{ext}"), String::new()));
                }
            }
            let inputs: Vec<_> = files
                .iter()
                .map(|(p, s)| (p.as_str(), s.as_str()))
                .collect();
            let findings = inspect(&inputs);
            assert_eq!(
                findings,
                inspect_with_policy(&inputs, false),
                "{src} -> {dst}"
            );
            for (path, content) in inputs {
                let rejected = findings.iter().any(|m| m.starts_with(&format!("{path}:")));
                assert_eq!(
                    rejected,
                    !allowed && !content.is_empty(),
                    "{path} -> {dst}: {findings:?}"
                );
            }
        }
    }
}
