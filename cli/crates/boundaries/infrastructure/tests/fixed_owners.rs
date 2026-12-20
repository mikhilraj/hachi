//! Fixed Cargo owners and the phone-only SDK test re-export are policy-dependent.
#[path = "support/inspection.rs"]
mod inspection;

use inspection::{inspect, inspect_with_policy};

#[test]
fn current_manifests_and_source_paths_share_the_fixed_workspace_owners() {
    for (root, allowed, denied) in [
        ("desktop", "shell/presentation", "commands/presentation"),
        (
            "desktop",
            "shared/logging/application",
            "shared/logging/presentation",
        ),
        (
            "desktop",
            "shared/json/infrastructure",
            "shared/json/domain",
        ),
        (
            "desktop",
            "shared/platform/domain",
            "shared/platform/application",
        ),
        (
            "desktop",
            "shared/tauri/presentation",
            "shared/clock/domain",
        ),
        ("graphics", "graphics/domain", "graphics/infrastructure"),
        ("graphics", "android/presentation", "android/domain"),
        ("graphics", "webgpu/presentation", "webgpu/application"),
        ("graphics", "shared/math/domain", "shared/math/presentation"),
        (
            "graphics",
            "shared/testing/infrastructure",
            "shared/testing/application",
        ),
    ] {
        for suffix in ["Cargo.toml", "src/lib.rs"] {
            let path = |owner: &str| format!("{root}/crates/{owner}/{suffix}");
            let legal = path(allowed);
            let bad = path(denied);
            assert_eq!(
                inspect(&[(&legal, ""), (&bad, "")]),
                [format!("{bad}: unregistered {root} crate owner {denied}")],
                "{legal}"
            );
        }
    }
}

const WEAR: &str = "android/wear/core/testing/build.gradle.kts";
const REEXPORT: &str = r#"dependencies { api(project(":sdk:testing-android")) }"#;
const WEAR_SOURCE: &str = "android/wear/core/testing/src/main/kotlin/Fixtures.kt";
const IMPORT: &str =
    "package com.demo.wear.core.testing\nimport com.demo.sdk.testing.surfaces.FakeAccount";

#[test]
fn only_phone_core_testing_can_reexport_the_sdk_surface_fakes() {
    let phone_import = IMPORT.replace("wear.core", "core");
    let legal = [
        ("android/core/testing/build.gradle.kts", REEXPORT),
        (
            "android/app/build.gradle.kts",
            r#"dependencies { testImplementation(project(":core:testing")) }"#,
        ),
        (
            "android/core/testing/src/main/kotlin/Fixtures.kt",
            &phone_import,
        ),
        (
            "android/wear/app/build.gradle.kts",
            r#"dependencies {
            testImplementation(project(":sdk:testing-android"))
            androidTestImplementation(project(":sdk:testing-android"))
            screenshotTestImplementation(project(":sdk:testing-android"))
            testImplementation(project(":wear:core:testing"))
        }"#,
        ),
        (
            "android/wear/feature/books/build.gradle.kts",
            r#"dependencies {
            testImplementation(project(":sdk:testing-android"))
            screenshotTestImplementation(project(":sdk:testing-android"))
        }"#,
        ),
        (
            "android/wear/core/testing/src/test/kotlin/Fixtures.kt",
            IMPORT,
        ),
        (
            WEAR,
            r#"dependencies { implementation(project(":sdk:runtime")) }"#,
        ),
    ];
    assert_eq!(inspect(&legal), Vec::<String>::new());
    for (path, text) in [
        (WEAR, REEXPORT),
        (WEAR, "api(projects.sdk.testingAndroid)"),
        (
            "android/wear/core/testing/build.gradle",
            "api project(':sdk:testing-android')",
        ),
        (
            WEAR,
            r#"dependencies { implementation(project(":sdk:testing-android")) }"#,
        ),
        (WEAR_SOURCE, IMPORT),
        (
            WEAR_SOURCE,
            "package com.demo.wear.core.testing\nimport com.demo.sdk.testing.surfaces.*",
        ),
    ] {
        let errors = inspect(&[(path, text)]);
        assert_eq!(errors.len(), 1, "{path}: {errors:?}");
        assert!(
            errors[0].contains(":sdk:testing-android") && errors[0].contains("test-only"),
            "{errors:?}"
        );
    }
}

#[test]
fn historical_policy_keeps_both_reexports_and_generic_cargo_owners() {
    let cases = [
        (WEAR, REEXPORT),
        (WEAR_SOURCE, IMPORT),
        ("android/core/testing/build.gradle.kts", REEXPORT),
        ("desktop/crates/books/domain/Cargo.toml", ""),
        ("graphics/crates/shared/clock/domain/Cargo.toml", ""),
    ];
    assert_eq!(inspect_with_policy(&cases, false), Vec::<String>::new());
    let bad = [(
        WEAR,
        r#"dependencies { implementation(project(":sdk:testing-android")) }"#,
    )];
    assert_eq!(inspect_with_policy(&bad, false), inspect(&bad));
    assert_eq!(inspect(&bad).len(), 1);
}

#[test]
fn graphics_composition_roots_link_only_their_own_host_and_renderer() {
    let android = "crates/android/presentation";
    let vulkan = "crates/vulkan/infrastructure";
    let web = "crates/webgpu/presentation";
    let renderer = "crates/webgpu/infrastructure";
    let app = "crates/graphics/application";
    for (root, legal, illegal) in [
        ("android-cdylib", android, web),
        ("android-cdylib", vulkan, renderer),
        ("android-cdylib", app, "xtask"),
        ("webgpu-cdylib", web, android),
        ("webgpu-cdylib", renderer, vulkan),
        ("webgpu-cdylib", app, "crates/shared/testing/infrastructure"),
        ("xtask", "crates/graphics/domain", "android-cdylib"),
        ("xtask", app, vulkan),
    ] {
        let importer = format!("graphics/{root}/Cargo.toml");
        for target in [legal, illegal] {
            let pin = format!("[workspace.dependencies]\nengine={{path='{target}'}}");
            let files = [
                ("graphics/Cargo.toml", pin.as_str()),
                (importer.as_str(), "[dependencies]\nengine.workspace=true"),
            ];
            assert!(inspect_with_policy(&files, false).is_empty());
            let errors = inspect(&files);
            assert_eq!(
                errors.len(),
                usize::from(target == illegal),
                "{root} -> {target}: {errors:?}"
            );
            if target == illegal {
                assert!(
                    errors[0].starts_with(&format!("{importer}:2:")) && errors[0].contains(target)
                );
            }
        }
    }
}

#[test]
fn native_android_hosts_use_only_their_declared_test_support() {
    const FAKES: &str = ":sdk:testing-android";
    for (owner, cfg, dep) in [
        ("core/common", "testImplementation", ":core:testing"),
        ("core/testing", "testImplementation", FAKES),
        ("baselineprofile", "testImplementation", FAKES),
        ("wear/lint", "testImplementation", ":wear:core:testing"),
        ("wear/lint", "testImplementation", FAKES),
        ("wear/tile", "androidTestImplementation", FAKES),
        ("wear/core/ui", "testImplementation", FAKES),
        ("wear/core/data", "testImplementation", FAKES),
        ("wear/core/preferences", "testImplementation", FAKES),
        ("wear/core/designsystem", "testImplementation", FAKES),
        ("wear/core/testing", "testImplementation", FAKES),
        ("wear/feature/books", "androidTestImplementation", FAKES),
        ("wear/feature/books/nested", "testImplementation", FAKES),
        ("wear/app", "testFixturesApi", FAKES),
        ("wear/app", "testApi", FAKES),
    ] {
        let path = format!("android/{owner}/build.gradle.kts");
        let script = format!(r#"dependencies {{ {cfg}(project("{dep}")) }}"#);
        let files = [(path.as_str(), script.as_str())];
        let errors = inspect(&files);
        assert_eq!(errors.len(), 1, "{owner} {script}: {errors:?}");
        assert!(errors[0].contains(dep), "{errors:?}");
        assert!(
            inspect_with_policy(&files, false).is_empty(),
            "{owner} {script}"
        );
    }
    for (owner, dep) in [
        ("core/preferences", ":core:testing"),
        ("feature/books", ":core:testing"),
        ("wear/core/data", ":wear:core:testing"),
        ("wear/tile", ":wear:core:testing"),
        ("sdk/books/api", FAKES),
    ] {
        let path = format!("android/{owner}/build.gradle.kts");
        let script = format!(r#"dependencies {{ testImplementation(project("{dep}")) }}"#);
        assert!(inspect(&[(&path, &script)]).is_empty(), "{owner}");
    }
}
