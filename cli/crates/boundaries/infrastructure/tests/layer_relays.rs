//! A production layer cannot reach another feature's adapter through wiring
//! or through a first-party helper that has no layer of its own.
#[path = "support/inspection.rs"]
mod inspection;
use inspection::{inspect, inspect_with_policy};

fn current_only(files: &[(&str, &str)], importer: &str, evidence: &str) {
    let legacy = inspect_with_policy(files, false);
    assert!(legacy.is_empty(), "{legacy:?}");
    let issues = inspect(files);
    assert!(
        issues.len() == 1 && issues[0].starts_with(importer) && issues[0].contains(evidence),
        "{files:?}: {issues:?}"
    );
}

#[test]
fn native_modules_cannot_include_their_composition_root() {
    for (family, slot) in [
        ("backend", "bootstrap"),
        ("sdk", "composition"),
        ("runtime", "wiring"),
    ] {
        for (language, ext) in [("c", "h"), ("cpp", "hpp"), ("cpp", "hxx")] {
            let target = format!("{language}-{family}");
            let domain = format!("{target}/modules/books/domain/model.{ext}");
            let wiring = format!("{target}/src/{slot}/factory.{ext}");
            let adapter = format!("{target}/modules/loans/infrastructure/store.{ext}");
            let bind = format!(r#"#include "loans/infrastructure/store.{ext}""#);
            for include in [
                format!(r#"#include "../../../src/{slot}/factory.{ext}""#),
                format!("#include <{wiring}>"),
                format!("#include <src/{slot}/factory.{ext}>"),
                format!(r#"#include "{slot}/factory.{ext}""#),
            ] {
                current_only(
                    &[(&domain, &include), (&wiring, &bind), (&adapter, "")],
                    &domain,
                    "composition",
                );
            }
            // Composition can import adapters. A layer can have its own src/
            // subtree with the same spelling as the target's root.
            let local = format!("{target}/modules/books/domain/src/{slot}/factory.{ext}");
            let include = format!(r#"#include "src/{slot}/factory.{ext}""#);
            let good = [
                (domain.as_str(), include.as_str()),
                (&local, ""),
                (&wiring, &bind),
                (&adapter, ""),
            ];
            assert_eq!(inspect(&good), Vec::<String>::new(), "{target}");
        }
    }
}

#[test]
fn goose_layers_cannot_reach_adapters_through_local_helpers() {
    for target in ["goose-backend", "goose-sdk", "goose-runtime"] {
        let domain = format!("{target}/modules/books/domain/item.goose");
        let adapter = format!("{target}/modules/loans/infrastructure/db.goose");
        for helper in ["services.factory", "src.other", "tests.fixture", "other"] {
            let path = format!("{target}/{}.goose", helper.replace('.', "/"));
            let import = format!("import {helper};");
            current_only(
                &[
                    (&domain, &import),
                    (&path, "import modules.loans.infrastructure.db;"),
                    (&adapter, ""),
                ],
                &domain,
                "unowned",
            );
        }
        // A leading dot is relative to the importing file. A missing local
        // name may also be a standard library or external package.
        let local = format!("{target}/modules/books/domain/helper.goose");
        let other = format!("{target}/helper.goose");
        let legal = [
            (
                domain.as_str(),
                "import .helper; import math; import tools.external;",
            ),
            (&local, ""),
            (&other, ""),
        ];
        assert!(inspect(&legal).is_empty());
    }
    let sdk = [
        (
            "goose-sdk/modules/books/domain/item.goose",
            "import kernel.types;",
        ),
        ("goose-sdk/kernel/types.goose", ""),
        (
            "goose-sdk/sdk.goose",
            "import modules.books.infrastructure.db;",
        ),
        (
            "goose-sdk/modules/books/infrastructure/db.goose",
            "import src.generated.record;",
        ),
        ("goose-sdk/src/generated/record.goose", ""),
    ];
    assert!(inspect(&sdk).is_empty());
}

#[test]
fn goose_shared_native_owners_apply_outside_the_modules_tree() {
    for (target, function, lib, owner) in [
        (
            "goose-backend",
            "PQconnectdb",
            "pq",
            "shared/db/infrastructure",
        ),
        (
            "goose-runtime",
            "uv_run",
            "uv",
            "shared/gateway/infrastructure",
        ),
        (
            "goose-sdk",
            "sqlite3_open",
            "sqlite3",
            "shared/storage/infrastructure",
        ),
    ] {
        for (ext, text) in [
            ("goose", format!("extern fn {function}();")),
            ("build", format!(r#"c_libs = ["{lib}"];"#)),
        ] {
            let bad = format!("{target}/services/other.{ext}");
            current_only(&[(&bad, &text)], &bad, owner);
            for dir in ["tests", "examples", "tools", "out", "build"] {
                let control = format!("{target}/{dir}/other.{ext}");
                assert!(inspect(&[(&control, &text)]).is_empty(), "{control}");
            }
            let good = format!("{target}/modules/{owner}/bindings.{ext}");
            assert!(inspect(&[(&good, &text)]).is_empty(), "{good}");
        }
    }
}

#[test]
fn local_goose_leaf_can_shadow_a_standard_module_without_relaying_dependencies() {
    let domain = "goose-runtime/modules/books/domain/item.goose";
    let uses = "import os; fn get_id() -> i32 { return local_id(); }";
    let leaf = "goose-runtime/os.goose";
    let pure = "/* import another; */ fn local_id() -> i32 { return 1; }";
    assert!(inspect(&[(domain, uses), (leaf, pure)]).is_empty());
    current_only(
        &[
            (domain, uses),
            (leaf, "import modules.books.infrastructure.data;"),
        ],
        domain,
        "unowned",
    );
    current_only(
        &[(domain, uses), (leaf, pure), ("goose-runtime/os.build", "")],
        domain,
        "unowned",
    );
}

#[test]
fn native_sdk_keeps_public_headers_generated_code_and_examples() {
    for (target, ext) in [("c-sdk", "h"), ("cpp-sdk", "hpp")] {
        let umbrella = format!("{target}/include/demo/sdk.{ext}");
        let kernel = format!("{target}/include/demo/kernel/key.{ext}");
        let api = format!("{target}/modules/books/api/surface.{ext}");
        let generated = format!("{target}/src/generated/mapping.{ext}");
        let example = format!("{target}/examples/usage.{ext}");
        let files = [
            (
                umbrella.as_str(),
                format!("#include <books/api/surface.{ext}>"),
            ),
            (&kernel, String::new()),
            (
                &api,
                format!(
                    "#include <demo/kernel/key.{ext}>\n#include \"../../../src/generated/mapping.{ext}\""
                ),
            ),
            (&generated, String::new()),
            (&example, format!("#include <demo/sdk.{ext}>")),
        ];
        let inputs = files.each_ref().map(|(path, text)| (*path, text.as_str()));
        assert_eq!(inspect(&inputs), Vec::<String>::new());
    }
}

#[test]
fn typescript_layers_cannot_import_a_flat_source_reexport() {
    let domain = "ts-sdk/src/modules/books/domain/Book.ts";
    let helper = "ts-sdk/src/helper.ts";
    let relay = "export { store } from './modules/loans/infrastructure/index.js';";
    let adapter = "ts-sdk/src/modules/loans/infrastructure/index.ts";
    for spec in [
        "../../../helper.js",
        "../../../helper",
        "../../../helper.ts",
    ] {
        let import = format!("import {{ store }} from '{spec}';");
        current_only(
            &[(domain, &import), (helper, relay), (adapter, "")],
            domain,
            "helper",
        );
    }
    let legal = [
        (
            "ts-sdk/src/index.ts",
            "export { create } from './composition/create.js';",
        ),
        (
            "ts-sdk/src/composition/create.ts",
            "import { store } from '../modules/loans/infrastructure/index.js';",
        ),
        (adapter, ""),
        (domain, "import type { Key } from '../../../kernel/key.js';"),
        ("ts-sdk/src/kernel/key.ts", "export type Key = string;"),
        ("ts-sdk/scripts/build.ts", ""),
        ("ts-sdk/src/ambient.d.ts", ""),
    ];
    assert_eq!(inspect(&legal), Vec::<String>::new());
}

#[test]
fn swift_sdk_imports_and_package_edges_require_a_known_layer() {
    let domain = "ios/swift-sdk/Sources/DemoSdkBooksDomain/Book.swift";
    for suffix in ["BooksPresentation", "BooksLogic"] {
        let target = format!("DemoSdk{suffix}");
        let helper = format!("ios/swift-sdk/Sources/{target}/Relay.swift");
        let import = format!("import {target}");
        let sources = [
            (domain, import.as_str()),
            (helper.as_str(), "import DemoSdkLoansInfrastructure"),
            (
                "ios/swift-sdk/Sources/DemoSdkLoansInfrastructure/Store.swift",
                "",
            ),
        ];
        current_only(&sources, domain, &target);
        let package = format!(
            r#"import PackageDescription
let package = Package(name: "DemoSdk", products: [.library(name: "DemoSdk", targets: ["DemoSdk"])], targets: [
    .target(name: "DemoSdk", dependencies: ["DemoSdkBooksDomain"]),
    .target(name: "DemoSdkBooksDomain", dependencies: ["{target}"]),
    .target(name: "{target}", dependencies: ["DemoSdkLoansInfrastructure"]),
    .target(name: "DemoSdkLoansInfrastructure")
])"#
        );
        let manifest = [
            ("ios/swift-sdk/Package.swift", package.as_str()),
            ("ios/swift-sdk/Scripts/check_boundaries.py", "# fixture"),
        ];
        current_only(&manifest, "ios/swift-sdk/Package.swift:4:", &target);
    }
    let legal = [
        (
            domain,
            "import Foundation\nimport DemoSdkKernel\nimport DemoSdkSharedCoreDomain",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdk/Entry.swift",
            "import DemoSdkBooksInfrastructure",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkSharedFFIInfrastructure/Bridge.swift",
            "import DemoSdkFFIBooks",
        ),
        (
            "ios/swift-sdk/Tests/Tools/Tool.swift",
            "import DemoSdkTesting",
        ),
    ];
    assert_eq!(inspect(&legal), Vec::<String>::new());
}
