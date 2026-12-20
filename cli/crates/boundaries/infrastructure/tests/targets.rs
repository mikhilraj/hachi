//! Every shipped target must accept a representative legal edge and reject
//! its nearest illegal counterpart at the actual importing file.
#[path = "support/layouts.rs"]
mod layouts;

use std::collections::{BTreeMap, BTreeSet};

use boundaries_infrastructure::{
    inspect::{Snapshot, check},
    registry::parse,
};

const REPO: &str = include_str!("../../../../../_cross_target/folder-structures/repo.toml");
const LAYOUT: &str =
    include_str!("../../../../../_cross_target/design-rules/organization/monorepo-layout.toml");

#[test]
fn every_registered_target_enforces_ownership() {
    let rules = parse(REPO, LAYOUT).unwrap();
    let mut covered = BTreeSet::new();
    let mut pair = |target: &str, path: &str, good: &str, bad: &str, extra: &[&str]| {
        assert_eq!(rules.owner(path), Some(target), "{path}");
        assert!(
            covered.insert(target.to_string()),
            "duplicate control for {target}"
        );
        for (source, reject) in [(good, false), (bad, true)] {
            assert!(boundaries_infrastructure::inspect::is_input(path), "{path}");
            let mut files = BTreeMap::from([(path.to_owned(), source.to_owned())]);
            for p in extra {
                files.insert(p.to_string(), String::new());
            }
            let snapshot = Snapshot {
                root: "/repo",
                paths: &files.keys().cloned().collect(),
                missing: &BTreeSet::new(),
                reserved: &BTreeSet::new(),
                sources: &files,
                links: &BTreeMap::new(),
            };
            let result = check(&snapshot, &rules);
            let diagnostics = &result.violations;
            if reject {
                assert!(
                    diagnostics
                        .iter()
                        .any(|msg| msg.starts_with(&format!("{path}:"))),
                    "{target}: {source}: {diagnostics:?}"
                );
            } else {
                assert!(
                    diagnostics.is_empty(),
                    "{target}: {source}: {diagnostics:?}"
                );
            }
        }
    };
    for (target, workspace, src, legal, illegal) in [
        (
            "_cross_target",
            "contracts",
            "shared/api/application",
            "../domain",
            "../infrastructure",
        ),
        (
            "rust-backend",
            "backend",
            "books/application",
            "../domain",
            "../../loans/domain",
        ),
        (
            "rust-sdk",
            "sdk",
            "books/application",
            "../domain",
            "../../loans/domain",
        ),
        (
            "rust-runtime",
            "runtime",
            "books/presentation",
            "../application",
            "../domain",
        ),
        (
            "graphics",
            "graphics",
            "android/presentation",
            "../../graphics/application",
            "../../graphics/domain",
        ),
        (
            "desktop",
            "desktop",
            "shell/presentation",
            "../application",
            "../infrastructure",
        ),
    ] {
        let manifest =
            |destination: &str| format!("[dependencies]\nentry = {{ path = \"{destination}\" }}");
        pair(
            target,
            &format!("{workspace}/crates/{src}/Cargo.toml"),
            &manifest(legal),
            &manifest(illegal),
            &[],
        );
    }
    for (target, owner, legal, illegal) in [
        (
            "kotlin-sdk",
            "sdk/books/api",
            "sdk/books/application",
            "sdk/books/domain",
        ),
        ("kotlin-app", "feature/books", "core/ui", "feature/loans"),
        ("wear-app", "wear/tile", "sdk/kernel", "sdk/runtime"),
    ] {
        let file = |name: &str| format!("android/{name}/build.gradle.kts");
        let gradle = |name: &str| {
            format!(
                "dependencies {{ implementation(project(\":{}\")) }}",
                name.replace('/', ":")
            )
        };
        pair(
            target,
            &file(owner),
            &gradle(legal),
            &gradle(illegal),
            &[&file(legal), &file(illegal)],
        );
    }
    pair(
        "python-worker",
        "workers/books_worker/src/books_worker/application/read.py",
        "from books_worker.constants import LIMIT",
        "from books_worker.main import build_app",
        &[],
    );
    pair(
        "c-lib",
        "c/src/books/demo_native_books_state.c",
        r#"#include "../common/demo_native_checked.h""#,
        r#"#include "../loans/demo_native_loans.h""#,
        &[
            "c/src/common/demo_native_checked.h",
            "c/src/loans/demo_native_loans.h",
        ],
    );
    for (target, source, legal, illegal) in [
        (
            "react-web",
            "web/apps/web/src/features/books/index.ts",
            "../../entities/item/index",
            "../loans/index",
        ),
        (
            "browser-extension",
            "web/extensions/browser-extension/src/popup/ui.ts",
            "../shared/protocol",
            "../background/router",
        ),
        (
            "typescript-sdk",
            "ts-sdk/src/modules/books/application/index.ts",
            "../domain/index.js",
            "../../loans/domain/index.js",
        ),
        (
            "wasm-runtime",
            "wasm/worker/src/presentation/index.ts",
            "../application/index.js",
            "../domain/index.js",
        ),
    ] {
        pair(
            target,
            source,
            &format!("import \"{legal}\";"),
            &format!("import \"{illegal}\";"),
            &[],
        );
    }
    for (target, path, legal, illegal) in [
        (
            "swift-sdk",
            "ios/swift-sdk/Sources/DemoSdkBooksApi/Get.swift",
            "DemoSdkBooksApplication",
            "DemoSdkBooksDomain",
        ),
        (
            "swift-app",
            "ios/swift-app/Sources/DemoFeatureBooks/Details.swift",
            "DemoCoreCommon",
            "DemoFeatureLoans",
        ),
        (
            "macos-app",
            "macos/macos-app/Sources/DemoFeatureBooks/Details.swift",
            "DemoCoreCommon",
            "DemoFeatureLoans",
        ),
        (
            "watchos-app",
            "ios/watchos-app/Sources/DemoWatchRelay/Model.swift",
            "Foundation",
            "WatchConnectivity",
        ),
    ] {
        pair(
            target,
            path,
            &format!("import {legal}"),
            &format!("import {illegal}"),
            &[],
        );
    }
    for family in ["sdk", "backend", "runtime"] {
        let surface = if family == "sdk" {
            "api"
        } else {
            "presentation"
        };
        for (language, ext) in [("cpp", "hpp"), ("c", "h")] {
            let target = format!("{language}-{family}");
            let path = |owner: &str| format!("{target}/modules/books/{owner}.{ext}");
            let header = |owner: &str| format!("#include \"../{owner}.{ext}\"");
            pair(
                &target,
                &path(&format!("{surface}/surface")),
                &header("application/service"),
                &header("domain/entity"),
                &[&path("application/service"), &path("domain/entity")],
            );
        }
        let target = format!("goose-{family}");
        pair(
            &target,
            &format!("{target}/modules/books/{surface}/surface.goose"),
            "import modules.books.application.service;",
            "import modules.books.domain.entity;",
            &[],
        );
    }
    let rows = rules.roots.values().cloned().collect::<BTreeSet<_>>();
    assert_eq!(covered, rows);
    assert_eq!(covered, rules.edges.keys().cloned().collect());
    let layout = LAYOUT
        .parse::<shared_serialization_infrastructure::toml::Table>()
        .unwrap();
    let bound = layout["metadata"]["binds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        covered, bound,
        "monorepo-layout must bind every checked target"
    );
}
