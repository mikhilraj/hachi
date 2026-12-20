//! Production mobile owners with package or source paths different from their project names.
#[path = "support/inspection.rs"]
mod inspection;
use inspection::{inspect, inspect_with_policy};

fn current_only(path: &str, text: &str, evidence: &str) {
    let files = [(path, text)];
    let errors = inspect(&files);
    assert_eq!(errors.len(), 1, "{path}: {text}: {errors:?}");
    assert!(errors[0].contains(evidence), "{errors:?}");
    assert_eq!(inspect_with_policy(&files, false), Vec::<String>::new());
}

#[test]
fn host_gradle_declarations_are_narrower_than_reexported_kotlin_types() {
    let settings =
        r#"include(":sdk:kernel", ":sdk:runtime", ":sdk:books:api", ":sdk:shared:common:api")"#;
    let runtime = r#"dependencies {
        api(project(":sdk:kernel"))
        api(project(":sdk:books:api"))
        api(project(":sdk:shared:common:api"))
    }"#;
    let manifest = "android/sdk/runtime/build.gradle.kts";
    for owner in [
        "app",
        "feature/books",
        "core/testing",
        "core/ui",
        "wear/app",
        "wear/feature/books",
        "wear/core/ui",
        "wear/core/testing",
    ] {
        let path = format!("android/{owner}/build.gradle.kts");
        let source = format!("android/{owner}/src/main/kotlin/Reader.kt");
        let imports = format!(
            "package demo.{}\nimport demo.sdk.kernel.Id\nimport demo.sdk.books.api.Book\nimport demo.sdk.shared.common.api.Error",
            owner.replace('/', ".")
        );
        let files = |script| {
            [
                ("android/settings.gradle.kts", settings),
                (manifest, runtime),
                (path.as_str(), script),
                (source.as_str(), imports.as_str()),
            ]
        };
        assert_eq!(
            inspect(&files("implementation(projects.sdk.runtime)")),
            Vec::<String>::new(),
            "{owner}"
        );
        for (dep, script) in [
            (":sdk:kernel", "api(projects.sdk.kernel)"),
            (
                ":sdk:books:api",
                r#"implementation(project(":sdk:books:api"))"#,
            ),
            (
                ":sdk:shared:common:api",
                "implementation(projects.sdk.shared.common.api)",
            ),
        ] {
            let cases = files(script);
            let issues = inspect(&cases);
            assert_eq!(issues.len(), 1, "{owner} {dep}: {issues:?}");
            assert!(
                issues[0].starts_with(&path) && issues[0].contains(dep),
                "{issues:?}"
            );
            if !owner.starts_with("wear/") || dep == ":sdk:kernel" {
                assert!(
                    inspect_with_policy(&cases, false).is_empty(),
                    "{owner} {dep}"
                );
            }
        }
    }
    for owner in [
        "core/common",
        "wear/core/common",
        "wear/core/data",
        "wear/tile",
    ] {
        let path = format!("android/{owner}/build.gradle.kts");
        let script = if owner == "wear/tile" {
            "implementation(projects.sdk.kernel)"
        } else {
            "api(projects.sdk.kernel)"
        };
        let files = [(manifest, runtime), (path.as_str(), script)];
        assert_eq!(inspect(&files), Vec::<String>::new(), "{owner}");
        let issues = inspect(&[(&path, "implementation(projects.sdk.runtime)")]);
        assert_eq!(issues.len(), 1, "{owner} {issues:?}");
    }
    for owner in ["core/unknown", "wear/feature/books/nested"] {
        let path = format!("android/{owner}/build.gradle.kts");
        current_only(
            &path,
            "implementation(projects.sdk.runtime)",
            ":sdk:runtime",
        );
    }
}

#[test]
fn kotlin_production_roots_and_sdk_package_aliases() {
    let source =
        |pkg: &str, import: &str| format!("package com.demo.{pkg}\nimport com.demo.{import}\n");
    for (project, package, allowed, denied) in [
        (
            "sdk/lending/domain",
            "sdk.lending.domain.models",
            "sdk.kernel.types.Id",
            "sdk.DemoSdk",
        ),
        (
            "wear/tile",
            "wear.tile",
            "sdk.kernel.types.Id",
            "sdk.NotificationExtras",
        ),
        (
            "sdk/runtime",
            "sdk",
            "sdk.wiring.SurfaceGates",
            "sdk.shared.ffi.sdkApiVersion",
        ),
        (
            "sdk/runtime",
            "sdk.bootstrap",
            "sdk.shared.core.infrastructure.Core",
            "sdk.testing.surfaces.FakeAccount",
        ),
        (
            "sdk/runtime",
            "sdk.wiring",
            "sdk.lending.api.surface.Loans",
            "sdk.shared.ffi.*",
        ),
        (
            "sdk/lending/api",
            "sdk.lending.api.models",
            "sdk.kernel.types.Id",
            "sdk.shared.ffi.sdkApiVersion",
        ),
        (
            "sdk/lending/infrastructure",
            "sdk.lending.infrastructure.adapters",
            "sdk.lending.domain.Loan",
            "sdk.shared.ffi.*",
        ),
        (
            "sdk/shared/ffi/infrastructure",
            "sdk.shared.ffi",
            "sdk.kernel.types.Id",
            "sdk.lending.domain.Loan",
        ),
    ] {
        let path = format!("android/{project}/src/main/kotlin/Reader.kt");
        assert!(
            inspect(&[(&path, &source(package, allowed))]).is_empty(),
            "{project} -> {allowed}"
        );
        current_only(&path, &source(package, denied), ":2: import com.demo.");
    }
    for import in ["sdk.bootstrap.Bootstrap", "sdk.wiring.SdkGraph", "sdk.*"] {
        current_only(
            "android/sdk/lending/domain/src/main/kotlin/Read.kt",
            &source("sdk.lending.domain", import),
            ":sdk:runtime",
        );
    }
    let main = source("sdk.lending.api.models", "sdk.lending.domain.Loan");
    for slot in ["main/java", "release/kotlin", "release/java"] {
        current_only(
            &format!("android/sdk/lending/api/src/{slot}/Loan.kt"),
            &main,
            "forbidden SDK DDD layer",
        );
    }
    for slot in [
        "test/kotlin",
        "androidTest/java",
        "screenshotTest/kotlin",
        "debug/kotlin",
    ] {
        let path = format!("android/wear/app/src/{slot}/Fixture.kt");
        assert!(
            inspect(&[(
                &path,
                &source("wear.app", "sdk.testing.surfaces.FakeAccount")
            )])
            .is_empty()
        );
    }
    let legal = [
        (
            "android/sdk/shared/core/infrastructure/src/main/kotlin/Adapter.kt",
            "package com.demo.sdk.shared.core.infrastructure.adapters\nimport com.demo.sdk.shared.ffi.sdkApiVersion",
        ),
        (
            "android/app/src/main/kotlin/MainActivity.kt",
            "package com.demo.app\nimport com.demo.sdk.DemoSdk",
        ),
        (
            "android/wear/app/src/main/kotlin/MainActivity.kt",
            "package com.demo.wear.app\nimport com.demo.sdk.NotificationExtras",
        ),
        (
            "android/wear/tile/src/main/kotlin/Tile.kt",
            "package com.demo.wear.tile\nimport com.vendor.sdk.DemoSdk",
        ),
    ];
    assert_eq!(inspect(&legal), Vec::<String>::new());
}

#[test]
fn swift_shared_core_imports_and_manifest_dependencies_agree() {
    for (owner, dep, allowed) in [
        ("SharedCoreDomain", "Kernel", true),
        ("SharedCoreDomain", "SharedGateDomain", false),
        ("SharedCoreApplication", "SharedCoreDomain", true),
        ("SharedCoreApplication", "Kernel", true),
        ("SharedCoreApplication", "SharedGateDomain", false),
        (
            "SharedCoreApplication",
            "SharedObservabilityApplication",
            false,
        ),
        ("LendingApplication", "SharedObservabilityApplication", true),
    ] {
        let path = format!("ios/swift-sdk/Sources/DemoSdk{owner}/Read.swift");
        let source = format!("import Foundation\nimport DemoSdk{dep}");
        let package = format!(
            r#"import PackageDescription
let package = Package(name: "DemoSdk", products: [.library(name: "DemoSdk", targets: ["DemoSdk"])], targets: [
    .target(name: "DemoSdk", dependencies: ["DemoSdk{owner}"]),
    .target(name: "DemoSdk{owner}", dependencies: ["DemoSdk{dep}"]),
    .target(name: "DemoSdk{dep}")
])"#
        );
        let files = [
            (path.as_str(), source.as_str()),
            ("ios/swift-sdk/Package.swift", package.as_str()),
            ("ios/swift-sdk/Scripts/check_boundaries.py", "# fixture"),
        ];
        assert_eq!(inspect_with_policy(&files, false), Vec::<String>::new());
        let errors = inspect(&files);
        if allowed {
            assert!(errors.is_empty(), "{errors:?}");
        } else {
            assert_eq!(errors.len(), 2, "{owner} -> {dep}: {errors:?}");
            assert!(
                errors.iter().any(|s| s.contains(":2: import ")),
                "{errors:?}"
            );
            assert!(
                errors.iter().any(|s| s.contains(":4: SwiftPM target edge")),
                "{errors:?}"
            );
        }
    }
}

#[test]
fn swift_domain_frameworks_and_watch_entry_points() {
    let domain = "ios/swift-sdk/Sources/DemoSdkLendingDomain/Lending.swift";
    for module in ["SwiftUI", "UIKit", "AppKit"] {
        current_only(
            domain,
            &format!("#if canImport({module})\nimport {module}\n#endif"),
            ":2: import ",
        );
    }
    let app = "ios/watchos-app/App/DemoWatchApp.swift";
    let widget = "ios/watchos-app/Widgets/DemoWatchWidget/DemoWatchWidget.swift";
    let legal = [
        (app, "import SwiftUI\nimport DemoWatchShell"),
        (
            widget,
            "import SwiftUI\nimport WidgetKit\nimport DemoWatchComplications",
        ),
        (
            "ios/watchos-app/App/WatchExtensionDelegate.swift",
            "import Foundation\nimport WatchKit\nimport DemoWatchShell",
        ),
        (domain, "import Foundation\nimport DemoSdkKernel"),
        (
            "ios/swift-sdk/Sources/DemoSdk/SettingsOpener.swift",
            "import UIKit",
        ),
        (
            "ios/swift-sdk/Sources/DemoSdkLendingInfrastructure/Adapter.swift",
            "import UIKit",
        ),
        (
            "ios/swift-sdk/Tests/DemoSdkLendingDomainTests/Preview.swift",
            "import SwiftUI",
        ),
        (
            "ios/swift-app/Sources/DemoAppShell/Main.swift",
            "import SwiftUI\nimport DemoSdk",
        ),
    ];
    assert_eq!(inspect(&legal), Vec::<String>::new());
    for (path, module) in [
        (app, "DemoSdk"),
        (app, "DemoWatchUI"),
        (widget, "DemoWatchShell"),
        (widget, "DemoSdkKernel"),
    ] {
        current_only(path, &format!("import {module}"), module);
    }
}

#[test]
fn app_entry_points_link_the_shell_and_leave_sdk_access_to_it() {
    for (workspace, platform) in [("ios/swift-app", "UIKit"), ("macos/macos-app", "AppKit")] {
        let app = format!("{workspace}/App/DemoApp.swift");
        let shell = format!("{workspace}/Sources/DemoAppShell/AppDelegate.swift");
        let preview = format!("{workspace}/App/Previews/DemoApp.swift");
        let test = format!("{workspace}/Tests/DemoAppShellTests/Fixture.swift");
        let shell_imports = format!("import DemoSdk\nimport {platform}");
        let legal = [
            (app.as_str(), "import SwiftUI\nimport DemoAppShell"),
            (shell.as_str(), shell_imports.as_str()),
            (preview.as_str(), "import DemoFeatureLending"),
            (test.as_str(), "import DemoCoreTesting"),
        ];
        assert_eq!(inspect(&legal), Vec::<String>::new());
        for import in [
            "DemoSdk",
            "DemoSdkKernel",
            "DemoSdkLendingInfrastructure",
            "DemoCoreUI",
            "DemoCoreTesting",
            "DemoFeatureLending",
            "DemoCoreFFI",
            platform,
        ] {
            current_only(&app, &format!("import SwiftUI\nimport {import}"), import);
        }
    }
}

#[test]
fn swift_generated_namespaces_and_clang_stay_below_the_sdk_layers() {
    const MANIFEST: &str = "ios/swift-sdk/Package.swift";
    const CHECKER: &str = "ios/swift-sdk/Scripts/check_boundaries.py";
    const BINDINGS: &str = "ios/swift-sdk/Sources/DemoSdkFFIBooks/Books.swift";
    let package = r#"import PackageDescription
let package = Package(name: "DemoSdk",
    products: [.library(name: "DemoSdk", targets: ["DemoSdk"])],
    targets: [
        .target(name: "DemoSdk", dependencies: ["DemoSdkSharedCoreInfrastructure", "DemoSdkBooksDomain"]),
        .target(name: "DemoSdkBooksDomain"),
        .target(name: "DemoSdkSharedCoreInfrastructure", dependencies: ["DemoSdkSharedFFIInfrastructure"]),
        .target(name: "DemoSdkSharedFFIInfrastructure", dependencies: ["DemoSdkFFIBooks", "DemoCoreFFI", "DemoCore"]),
        .target(name: "DemoSdkFFIBooks", dependencies: ["DemoCoreFFI", "DemoCore", "DemoSdkFFICore"]),
        .target(name: "DemoSdkFFICore", dependencies: ["DemoCoreFFI", "DemoCore"]),
        .target(name: "DemoCoreFFI", dependencies: ["DemoCore"]),
        .binaryTarget(name: "DemoCore", path: "Artifacts/DemoCore.xcframework")
    ])"#;
    let imports = "import Foundation\nimport DemoCoreFFI\nimport DemoSdkFFICore";
    let valid = [
        (MANIFEST, package),
        (CHECKER, "# fixture"),
        (BINDINGS, imports),
    ];
    for current in [true, false] {
        assert_eq!(inspect_with_policy(&valid, current), Vec::<String>::new());
    }
    for (source, line) in [("DemoSdkFFIBooks", 9), ("DemoCoreFFI", 11)] {
        let prefix = format!(r#".target(name: "{source}", dependencies: ["#);
        let bad = package.replace(&prefix, &format!(r#"{prefix}"DemoSdkBooksDomain", "#));
        let files = [(MANIFEST, bad.as_str()), (CHECKER, "# fixture")];
        assert_eq!(inspect_with_policy(&files, false), Vec::<String>::new());
        let errors = inspect(&files);
        assert_eq!(errors.len(), 1, "{source}: {errors:?}");
        assert!(
            errors[0].contains(&format!(
                "{MANIFEST}:{line}: SwiftPM target edge {source} -> DemoSdkBooksDomain"
            )),
            "{errors:?}"
        );
    }
    // Every declared SwiftPM dependency here is a local target. An extra
    // target without the SDK prefix is still outside the generated bridge.
    let helper = package.replace(
        r#".target(name: "DemoSdkFFIBooks", dependencies: ["#,
        r#".target(name: "Utility"), .target(name: "DemoSdkFFIBooks", dependencies: ["Utility", "#,
    );
    let files = [(MANIFEST, helper.as_str()), (CHECKER, "# fixture")];
    assert!(inspect_with_policy(&files, false).is_empty());
    let errors = inspect(&files);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("DemoSdkFFIBooks -> Utility"));
    current_only(
        BINDINGS,
        "import Foundation\nimport DemoSdkBooksDomain",
        ":2: import DemoSdkBooksDomain",
    );
}
