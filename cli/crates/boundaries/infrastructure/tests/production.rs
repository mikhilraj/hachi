//! Production slots and dependencies are checked even for partial snapshots.
#[path = "support/inspection.rs"]
mod inspection;
use inspection::{inspect, inspect_with_policy};

#[test]
fn platform_source_slots_preserve_composition_and_shared_owners() {
    let cases = [
        ("contracts/xtask/src/main.rs", "contracts/src/main.rs"),
        (
            "backend/crates/books/domain/src/lib.rs",
            "backend/crates/src/lib.rs",
        ),
        (
            "contracts/crates/shared/api/domain/src/lib.rs",
            "contracts/crates/shared/kernel/application/src/lib.rs",
        ),
        (
            "backend/crates/shared/events/derive/domain/src/lib.rs",
            "backend/crates/books/logic/src/lib.rs",
        ),
        (
            "sdk/crates/shared/common/macros/infrastructure/src/lib.rs",
            "sdk/crates/shared/ffi/src/lib.rs",
        ),
        (
            "runtime/crates/books/presentation/src/lib.rs",
            "runtime/crates/books/api/src/lib.rs",
        ),
        (
            "wasm/crates/books/domain/src/lib.rs",
            "wasm/crates/books/src/lib.rs",
        ),
        (
            "graphics/crates/webgpu/presentation/src/lib.rs",
            "graphics/crates/android/domain/src/lib.rs",
        ),
        (
            "desktop/crates/shell/application/src/lib.rs",
            "desktop/crates/commands/domain/src/lib.rs",
        ),
        ("c/src/common/demo_native_status.h", "c/src/common/state.c"),
        (
            "android/sdk/shared/core/application/src/main/kotlin/Run.kt",
            "android/sdk/shared/core/src/main/kotlin/Run.kt",
        ),
        (
            "android/feature/books/src/main/kotlin/demo/feature/books/presentation/Item.kt",
            "android/feature/books/domain/src/main/kotlin/Item.kt",
        ),
        (
            "android/wear/tile/src/main/kotlin/Row.kt",
            "android/wear/feature/books/application/src/main/kotlin/Row.kt",
        ),
        (
            "workers/media/src/media/main.py",
            "workers/media/src/media/domain/order.py",
        ),
        ("web/apps/web/src/App.tsx", "web/apps/web/src/ipc/events.ts"),
        (
            "web/extensions/browser-extension/src/popup/App.tsx",
            "web/extensions/browser-extension/src/services/Client.ts",
        ),
        (
            "ts-sdk/src/composition/create.ts",
            "ts-sdk/src/services/read.ts",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkFFIBooks/File.swift",
            "ios/swift-sdk/Sources/DemoSdkSharedBooks/File.swift",
        ),
    ];
    let mut legal: Vec<_> = cases.iter().map(|&(p, _)| (p, "")).collect();
    legal.extend(
        [
            "workers/media/src/media/__init__.py",
            "workers/media/src/media/constants/limits.py",
            "workers/media/src/media/observability/logging.py",
            "workers/media/tests/fakes/storage.py",
            "web/apps/desktop/src/ipc/events.ts",
            "web/apps/web/src/transport/http.ts",
            "web/apps/web/src/main.tsx",
            "web/extensions/browser-extension/src/messages/uiMessages.ts",
            "android/sdk/runtime/src/main/kotlin/Core.kt",
            "android/sdk/books/api/src/test/kotlin/Fake.kt",
            "android/build-logic/convention/src/main/kotlin/app/Plugin.kt",
            "android/wear/complication/src/main/kotlin/Provider.kt",
            "ios/swift-sdk/Sources/DemoSdkSharedFFIInfrastructure/Core.swift",
            "ios/swift-sdk/Sources/DemoSdkTestingSurfaces/Fake.swift",
            "sdk/src/lib.rs",
            "desktop/src-tauri/src/main.rs",
            "graphics/android-cdylib/src/lib.rs",
            "backend/crates/books/application/src/domain/models/entity.rs",
        ]
        .map(|path| (path, "")),
    );
    assert_eq!(inspect(&legal), Vec::<String>::new());
    let illegal: Vec<_> = cases.iter().map(|&(_, p)| (p, "")).collect();
    let issues = inspect(&illegal);
    let missed: Vec<_> = illegal
        .iter()
        .filter(|(path, _)| !issues.iter().any(|e| e.starts_with(&format!("{path}:"))))
        .collect();
    assert!(
        missed.is_empty(),
        "accepted unowned production files {missed:#?}"
    );
}

#[test]
fn entry_points_cannot_be_imported_from_lower_layers() {
    let pairs = [
        (
            "web/apps/web/src/features/books/list.ts",
            "../../shared/labels",
            "../../App",
        ),
        (
            "web/apps/web/src/App.tsx",
            "./app/providers/AppProviders",
            "./features/books",
        ),
        (
            "web/extensions/browser-extension/manifest/write.ts",
            "../src/shared/constants",
            "../src/background/session",
        ),
        (
            "web/extensions/browser-extension/src/popup/client.ts",
            "../shared/protocol",
            "../../manifest/write",
        ),
    ];
    for (file, legal, illegal) in pairs {
        let check = |reference: &str| inspect(&[(file, &format!("import '{reference}';"))]);
        assert!(check(legal).is_empty(), "{file}: {legal}");
        assert!(
            check(illegal).iter().any(|e| e.contains("forbidden")),
            "{file}: {illegal}"
        );
    }
}

#[test]
fn swift_hosts_and_sdk_restrict_imports_even_without_a_manifest() {
    let pairs = [
        (
            "ios/swift-app/Sources/DemoAppShell/Bootstrap.swift",
            "DemoSdk",
            "DemoSdkBooksInfrastructure",
        ),
        (
            "ios/swift-app/Sources/DemoCoreCommon/Id.swift",
            "DemoSdkKernel",
            "DemoSdk",
        ),
        (
            "macos/macos-app/Sources/DemoCoreCommon/Id.swift",
            "DemoSdkCommonApi",
            "DemoSdkBooksDomain",
        ),
        (
            "macos/macos-app/Sources/DemoCoreTesting/Fake.swift",
            "DemoSdkTestingSurfaces",
            "DemoSdkTesting",
        ),
        (
            "ios/watchos-app/Sources/DemoWatchShell/Item.swift",
            "DemoWatchRelay",
            "DemoSdk",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkBooksApi/Item.swift",
            "DemoSdkBooksApplication",
            "DemoSdkFFIBooks",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkCommonApi/Item.swift",
            "DemoSdkKernel",
            "DemoSdkSharedCoreApplication",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkSharedObservabilityDomain/Log.swift",
            "DemoSdkKernel",
            "DemoSdkSharedCoreDomain",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkSharedGateDomain/Port.swift",
            "DemoSdkKernel",
            "DemoSdkSharedCoreDomain",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkSharedCommonInfrastructure/Clock.swift",
            "DemoSdkKernel",
            "DemoSdkSharedCoreDomain",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkTesting/Fake.swift",
            "DemoSdkBooksDomain",
            "DemoSdkSharedObservabilityDomain",
        ),
    ];
    let check = |bad| {
        let imports: Vec<_> = pairs
            .iter()
            .map(|(_, yes, no)| format!("import {}", if bad { no } else { yes }))
            .collect();
        inspect(
            &pairs
                .iter()
                .zip(&imports)
                .map(|((p, _, _), src)| (*p, src.as_str()))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(check(false), Vec::<String>::new());
    let findings = check(true);
    for (path, _, module) in pairs {
        assert!(
            findings
                .iter()
                .any(|e| e.starts_with(path) && e.contains(module)),
            "{path} -> {module}: {findings:?}"
        );
    }
}

#[test]
fn kotlin_main_imports_obey_the_same_owner_edges_as_gradle_projects() {
    for (owner, package, allowed, denied) in [
        (
            "sdk/books/api",
            "sdk.books.api",
            "sdk.books.application",
            "sdk.books.domain",
        ),
        (
            "sdk/books/application",
            "sdk.books.application",
            "sdk.books.domain",
            "sdk.loans.domain",
        ),
        (
            "feature/books",
            "feature.books.presentation",
            "core.ui",
            "feature.loans.presentation",
        ),
        (
            "wear/feature/books",
            "wear.feature.books.presentation",
            "wear.core.common",
            "wear.feature.loans.presentation",
        ),
        ("wear/tile", "wear.tile", "wear.core.data", "wear.app"),
        (
            "sdk/books/domain",
            "sdk.books.domain",
            "sdk.kernel",
            "feature.books.presentation",
        ),
        (
            "feature/books",
            "feature.books.presentation",
            "sdk.books.api",
            "sdk.books.domain",
        ),
        (
            "core/testing",
            "core.testing",
            "sdk.testing.surfaces",
            "sdk.testing.fakes",
        ),
        ("wear/tile", "wear.tile", "sdk.kernel", "sdk.books.api"),
        (
            "sdk/books/api",
            "sdk.books.api",
            "sdk.shared.common.api",
            "sdk.testing.surfaces",
        ),
    ] {
        let prefix = format!("android/{owner}/src");
        let edge = |source_set: &str, to: &str| {
            let file = format!("{prefix}/{source_set}/kotlin/Screen.kt");
            let source = format!(
                "package com.demo.{package}\n/* import com.demo.{denied}.Thing */\nimport com.demo.{to}.Thing as Model\nimport com.vendor.feature.loans.Type\n"
            );
            inspect(&[(&file, &source)])
        };
        assert!(edge("main", allowed).is_empty(), "{owner} -> {allowed}");
        assert!(edge("test", denied).is_empty());
        let errors = edge("main", denied);
        assert_eq!(errors.len(), 1, "{owner} -> {denied}: {errors:?}");
        assert!(errors[0].contains(":3:"), "{errors:?}");
    }
}

#[test]
fn swiftpm_and_imports_agree_on_sdk_product_visibility() {
    for (root, owner, allowed, denied) in [
        (
            "ios/swift-app",
            "DemoCoreTesting",
            "DemoSdkTestingSurfaces",
            "DemoSdkTesting",
        ),
        (
            "macos/macos-app",
            "DemoCoreCommon",
            "DemoSdkCommonApi",
            "DemoSdk",
        ),
        (
            "ios/watchos-app",
            "DemoWatchRelay",
            "DemoWatchCommon",
            "DemoSdk",
        ),
    ] {
        for (product, reject) in [(allowed, false), (denied, true)] {
            let path = format!("{root}/Package.swift");
            let manifest = format!(
                r#"let package = Package(name: "Demo", targets: [.target(name: "{owner}", dependencies: ["{product}"])])"#
            );
            let issues = inspect(&[(&path, &manifest)]);
            assert_eq!(
                !issues.is_empty(),
                reject,
                "{owner} -> {product}: {issues:?}"
            );
            if reject {
                assert!(
                    issues
                        .iter()
                        .any(|e| e.contains("SwiftPM target edge") && e.contains(product)),
                    "{issues:?}"
                );
            }
        }
    }
}

#[test]
fn earlier_pins_retain_their_own_placement_and_dependency_semantics() {
    let cases = [
        ("backend/crates/books/logic/src/lib.rs", ""),
        (
            "android/sdk/books/api/src/main/kotlin/Get.kt",
            "package com.demo.sdk.books.api\nimport com.demo.sdk.books.domain.Get",
        ),
        (
            "web/apps/web/src/features/books/model.ts",
            "import '../../App';",
        ),
        (
            "ios/watchos-app/Sources/DemoWatchRelay/Bridge.swift",
            "import DemoSdk",
        ),
        ("workers/media/src/media/domain/orders.py", ""),
        (
            "ios/watchos-app/Package.swift",
            r#"let package = Package(name: "Demo", targets: [.target(name: "DemoWatchRelay", dependencies: ["DemoSdk"])])"#,
        ),
    ];
    assert_eq!(
        inspection::inspect_with_policy(&cases, false),
        Vec::<String>::new()
    );
    let errors = inspect(&cases);
    for (p, _) in cases {
        assert!(errors.iter().any(|e| e.starts_with(p)), "{p}: {errors:?}");
    }
    assert!(
        !inspection::inspect_with_policy(
            &[(
                "ios/swift-sdk/Sources/DemoSdkBooksApi/Read.swift",
                "import DemoSdkBooksDomain"
            )],
            false
        )
        .is_empty()
    );
}

#[test]
fn shared_modules_may_use_their_own_domain_but_never_wire_their_adapters() {
    for family in ["sdk", "backend", "runtime"] {
        for (language, ext) in [("c", "h"), ("cpp", "hpp"), ("goose", "goose")] {
            let base = format!("{language}-{family}/modules/shared/events");
            let file = format!("{base}/application/emit.{ext}");
            for (layer, reject) in [("domain", false), ("infrastructure", true)] {
                let dep = format!("{base}/{layer}/event.{ext}");
                let import = if language == "goose" {
                    format!("import modules.shared.events.{layer}.event;")
                } else {
                    format!(r#"#include "../{layer}/event.{ext}""#)
                };
                let issues = inspect(&[(&file, &import), (&dep, "")]);
                assert_eq!(!issues.is_empty(), reject, "{file} -> {layer}: {issues:?}");
                if reject {
                    assert!(
                        issues
                            .iter()
                            .any(|e| e.starts_with(&file) && e.contains("infrastructure")),
                        "{issues:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn worker_observability_can_reach_application_errors_without_a_reverse_edge() {
    let errors = "workers/demo/src/demo/application/errors.py";
    let logger = "workers/demo/src/demo/observability/logging_setup.py";
    let legal = [
        (errors, "from demo.constants import errors as codes"),
        (
            logger,
            "from ..application.errors import LogFieldRejectedError\nfrom .constants import LOG_FIELD_ALLOW_LIST",
        ),
    ];
    assert!(inspect(&legal).is_empty());
    for (file, code) in [
        (
            errors,
            "from ..observability.logging_setup import log_event",
        ),
        (
            logger,
            "from demo.constants.worker_contract import WORKER_PROTOCOL_VERSION",
        ),
    ] {
        let files = [(file, code)];
        assert!(inspection::inspect_with_policy(&files, false).is_empty());
        let findings = inspect(&files);
        assert_eq!(findings.len(), 1, "{file}: {findings:?}");
        assert!(findings[0].starts_with(&format!("{file}:1:")));
    }
}

#[test]
fn swiftpm_host_tests_reach_surface_fakes_only_through_core_testing() {
    let ios = "ios/swift-app";
    let mac = "macos/macos-app";
    let watch = "ios/watchos-app";
    for (root, test, allowed, denied) in [
        (ios, "CoreUITests", "CoreTesting", "SdkTestingSurfaces"),
        (ios, "CoreTestingTests", "CoreTesting", "SdkKernel"),
        (ios, "FeatureLoansTests", "FeatureLoans", "SdkTesting"),
        (ios, "FeatureLoansTests", "CoreTesting", "Sdk"),
        (mac, "CoreUITests", "Sdk", "SdkKernel"),
        (mac, "AppShellTests", "Sdk", "SdkTestingSurfaces"),
        (mac, "FeatureLoansTests", "Sdk", "SdkBooksInfrastructure"),
        (mac, "CoreCommonTests", "CoreTesting", "Sdk"),
        (watch, "WatchRelayTests", "WatchTesting", "Sdk"),
        (watch, "WatchUITests", "WatchUI", "CoreFFI"),
    ] {
        let path = format!("{root}/Package.swift");
        let package = if root == mac { "DemoSdk" } else { "swift-sdk" };
        for (product, reject) in [(allowed, false), (denied, true)] {
            let dep = if product.starts_with("Sdk") {
                format!(r#".product(name: "Demo{product}", package: "{package}")"#)
            } else {
                format!(r#""Demo{product}""#)
            };
            let manifest = format!(
                r#"let package = Package(name: "Demo", targets: [
                .testTarget(name: "Demo{test}", dependencies: [{dep}])
            ])"#
            );
            let files = [(path.as_str(), manifest.as_str())];
            assert!(inspect_with_policy(&files, false).is_empty());
            let issues = inspect(&files);
            assert_eq!(
                issues.len(),
                usize::from(reject),
                "{root} {test} -> {product}: {issues:?}"
            );
            if reject {
                assert!(issues[0].starts_with(&format!(
                    "{path}:2: SwiftPM target edge Demo{test} -> Demo{product}:"
                )));
            }
        }
    }
}

#[test]
fn host_test_sources_cannot_bypass_sdk_ownership_through_transitive_imports() {
    for (root, owner, allowed, denied) in [
        (
            "ios/swift-app",
            "FeatureOrdersTests",
            "Sdk",
            "SdkTestingSurfaces",
        ),
        (
            "ios/swift-app",
            "CoreTestingTests",
            "CoreTesting",
            "SdkTesting",
        ),
        (
            "ios/swift-app",
            "ArchitectureTests",
            "CoreTesting",
            "SdkOrdersDomain",
        ),
        ("macos/macos-app", "CoreUITests", "Sdk", "SdkKernel"),
        ("macos/macos-app", "FeatureOrdersTests", "Sdk", "CoreFFI"),
        ("ios/watchos-app", "WatchRelayTests", "WatchTesting", "Sdk"),
        (
            "ios/watchos-app",
            "WatchArchitectureTests",
            "WatchCommon",
            "Core",
        ),
    ] {
        let ok = format!("import Demo{allowed}\nimport VendorSdkTesting\n");
        let bad = format!("{ok}@testable import Demo{denied}\n");
        // A subgroup named Sources does not make this a production target.
        for suffix in ["Suite.swift", "Sources/Suite.swift"] {
            let file = format!("{root}/Tests/Demo{owner}/{suffix}");
            assert!(inspect(&[(&file, &ok)]).is_empty(), "{file}: {ok}");
            let files = [(file.as_str(), bad.as_str())];
            assert!(inspect_with_policy(&files, false).is_empty());
            let issues = inspect(&files);
            assert_eq!(issues.len(), 1, "{file} -> {denied}: {issues:?}");
            assert!(issues[0].starts_with(&format!("{file}:3: import Demo{denied}:")));
        }
    }
    assert!(
        inspect(&[(
            "ios/swift-sdk/Tests/DemoSdkOrdersApiTests/Suite.swift",
            "import DemoSdkTestingSurfaces",
        )])
        .is_empty()
    );
}

#[test]
fn swiftpm_host_test_rules_leave_sdk_suites_and_named_helper_edges_intact() {
    use boundaries_domain::apple::current_edge_problem;
    for (root, owner, dep, test) in [
        ("ios/swift-sdk", "DemoSdkKernelTests", "DemoSdkKernel", true),
        (
            "ios/swift-sdk",
            "DemoSdkLoansDomainTests",
            "DemoSdkTesting",
            true,
        ),
        (
            "ios/swift-sdk",
            "DemoSdkLoansApiTests",
            "DemoSdkTestingSurfaces",
            true,
        ),
        ("ios/swift-app", "DemoCoreTesting", "DemoSdkKernel", false),
        ("macos/macos-app", "DemoCoreCommon", "DemoSdkKernel", false),
        ("ios/swift-app", "DemoCoreUITests", "VendorSdkTesting", true),
    ] {
        assert_eq!(
            current_edge_problem(root, owner, dep, test),
            None,
            "{owner} -> {dep}"
        );
    }
}
