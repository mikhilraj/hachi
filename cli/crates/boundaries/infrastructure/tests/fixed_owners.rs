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
