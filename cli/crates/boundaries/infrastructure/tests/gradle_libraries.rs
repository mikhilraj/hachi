//! Current Android dependencies are checked using source evidence only.
#[path = "support/inspection.rs"]
mod inspection;

use inspection::{inspect, inspect_with_policy};

const DOMAIN: &str = "android/sdk/lending/domain/build.gradle.kts";
const CATALOG: &str = "android/gradle/libs.versions.toml";

fn violation(files: &[(&str, &str)], expected: &[&str]) {
    let issues = inspect(files);
    assert_eq!(issues.len(), 1, "{files:?}: {issues:?}");
    for needle in expected {
        assert!(issues[0].contains(needle), "{needle}: {issues:?}");
    }
    assert!(inspect_with_policy(files, false).is_empty());
}

#[test]
fn android_clients_cannot_bypass_the_sdk_transport() {
    for (path, declaration, package) in [
        (
            DOMAIN,
            r#"implementation("com.squareup.okhttp3:okhttp:4.12.0")"#,
            "okhttp",
        ),
        (
            "android/wear/app/build.gradle",
            "api 'io.ktor:ktor-client-core:3'",
            "ktor-client-core",
        ),
        (
            "android/app/build.gradle.kts",
            r#"add("implementation", "com.squareup.retrofit2:retrofit:2")"#,
            "retrofit",
        ),
        (
            "android/feature/books/build.gradle.kts",
            r#"releaseImplementation("com.android.volley:volley:1")"#,
            "volley",
        ),
        (
            "android/sdk/runtime/build.gradle.kts",
            r#"api("io.grpc:grpc-okhttp:1")"#,
            "grpc-okhttp",
        ),
    ] {
        let text = format!("dependencies {{\n    {declaration}\n}}");
        violation(&[(path, &text)], &[path, ":2:", package, "client"]);
    }
    let controls = r#"
        // implementation("com.squareup.okhttp3:okhttp:4")
        val label = "com.squareup.okhttp3:okhttp:4"
        dependencies {
          testImplementation("com.squareup.okhttp3:mockwebserver:4")
          implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1")
          implementation("org.jetbrains.kotlin:kotlin-stdlib:2")
          implementation(project(":sdk:kernel"))
          implementation("example:lib:$version") { because("com.squareup.okhttp3:okhttp:4") }
          constraints { implementation("com.squareup.okhttp3:okhttp:4") }
        }
    "#;
    assert!(inspect(&[("android/sdk/runtime/build.gradle.kts", controls)]).is_empty());
}

#[test]
fn catalog_coordinates_and_jvm_owners_use_the_declared_module() {
    for entry in [
        r#"innocent = "com.squareup.okhttp3:okhttp:4""#,
        r#"innocent = { module = "io.ktor:ktor-client-okhttp", version.ref = "v" }"#,
        r#"innocent = { group = "com.android.volley", name = "volley", version = "1" }"#,
    ] {
        let catalog = format!("[libraries]\n{entry}");
        violation(&[(CATALOG, &catalog)], &[CATALOG, ":2:", "client"]);
    }
    let catalog = r#"[libraries]
ffi-runtime = { module = "net.java.dev.jna:jna", version = "5" }
coroutines_android = "org.jetbrains.kotlinx:kotlinx-coroutines-android:1"
okhttp = { group="org.jetbrains.kotlinx", name="kotlinx-coroutines-core", version="1" }
[bundles]
mobile-deps = ["coroutines_android"]
"#;
    for declaration in [
        "implementation(libs.ffi.runtime)",
        "implementation(libs.coroutines.android)",
        "implementation(libs.bundles.mobile.deps)",
        r#"api("net.java.dev.jna:jna:5.19.1@aar")"#,
        r#"implementation("androidx.core:core:1")"#,
        r#"implementation("com.example:business-sdk:1")"#,
    ] {
        let script = format!("dependencies {{ {declaration} }}");
        violation(
            &[(CATALOG, catalog), (DOMAIN, &script)],
            &[DOMAIN, ":sdk:lending:domain"],
        );
    }
    let legal = [
        (CATALOG, catalog),
        (DOMAIN, "dependencies { api(libs.okhttp) }"),
        (
            "android/sdk/shared/ffi/infrastructure/build.gradle.kts",
            "dependencies { api(libs.ffi.runtime) { artifact { type = \"aar\" } } }",
        ),
        (
            "android/sdk/runtime/build.gradle.kts",
            "dependencies { implementation(libs.coroutines.android) }",
        ),
    ];
    assert_eq!(inspect(&legal), Vec::<String>::new());
}

#[test]
fn jvm_hosts_reject_android_libraries_but_allow_the_lint_api_and_test_dependencies() {
    let catalog = r#"[libraries]
dispatcher = "org.jetbrains.kotlinx:kotlinx-coroutines-android:1"
"#;
    for owner in ["core/common", "wear/core/common", "wear/lint"] {
        let path = format!("android/{owner}/build.gradle.kts");
        for script in [
            r#"implementation("androidx.core:core:1")"#,
            "testImplementation(libs.dispatcher)",
        ] {
            violation(&[(CATALOG, catalog), (&path, script)], &[&path, "JVM"]);
        }
        assert!(inspect(&[(&path, r#"testImplementation("junit:junit:4.13.2")"#)]).is_empty());
    }
    let allowed = [
        (
            "android/wear/lint/build.gradle.kts",
            r#"compileOnly("com.android.tools.lint:lint-api:31")"#,
        ),
        (
            "android/baselineprofile/build.gradle.kts",
            r#"implementation("androidx.benchmark:benchmark-macro-junit4:1")"#,
        ),
    ];
    assert!(inspect(&allowed).is_empty());
}

#[test]
fn kotlin_platform_and_binding_imports_respect_the_physical_owner() {
    let check = |project: &str, import: &str, bad| {
        let path = format!("android/{project}/src/main/kotlin/Model.kt");
        let source = format!(
            "package demo.{}\nimport {import} as Hidden",
            project.replace('/', ".")
        );
        let files = [(path.as_str(), source.as_str())];
        if bad {
            violation(&files, &[&path, ":2:", import]);
        } else {
            assert!(inspect(&files).is_empty(), "{files:?}");
        }
    };
    for owner in [
        "sdk/kernel",
        "sdk/lending/domain",
        "sdk/lending/application",
        "sdk/shared/common/infrastructure",
        "sdk/shared/observability/infrastructure",
        "core/common",
        "wear/core/common",
        "wear/lint",
    ] {
        check(owner, "android.content.Context", true);
        check(owner, "androidx.annotation.Keep", true);
        check(owner, "kotlinx.coroutines.flow.Flow", false);
        check(owner, "androidish.content.Context", false);
    }
    for owner in [
        "sdk/shared/ffi/infrastructure",
        "sdk/shared/core/infrastructure",
    ] {
        check(owner, "com.sun.jna.Pointer", false);
    }
    check("sdk/lending/infrastructure", "com.sun.jna.Pointer", true);
    check("sdk/lending/api", "android.content.Intent", false);
    check("sdk/lending/api", "android.app.Service", true);
    check("wear/app", "okhttp3.OkHttpClient", true);
    check("app", "java.net.HttpURLConnection", true);
    check(
        "wear/lint",
        "com.android.tools.lint.detector.api.Detector",
        false,
    );
    check(
        "baselineprofile",
        "androidx.test.uiautomator.UiDevice",
        false,
    );
    check(
        "sdk/lending/infrastructure",
        "android.content.Context",
        false,
    );
}

#[test]
fn use_only_complete_dependency_arguments_and_report_invalid_catalogs() {
    let script = r#"
        dependencies {
            implementation(selectArtifact("com.squareup.okhttp3:okhttp:4"))
            implementation(prefix + "com.squareup.okhttp3:okhttp:4")
            implementation("com.squareup.okhttp3:okhttp" + suffix)
            implementation(files("C:/local.jar"))
            constraints { api("com.squareup.okhttp3:okhttp:4") }
            testImplementation("org.junit.jupiter:junit-jupiter-api:5")
        }
    "#;
    assert_eq!(inspect(&[(DOMAIN, script)]), Vec::<String>::new());
    violation(
        &[(CATALOG, "[libraries]\nwrong = [")],
        &[CATALOG, ":2:", "cannot parse"],
    );
    violation(
        &[(
            DOMAIN,
            r#"dependencies { testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1") }"#,
        )],
        &[DOMAIN, "JVM"],
    );
    violation(
        &[(
            DOMAIN,
            r#"dependencies { api("com.squareup.okhttp3:okhttp:$version") }"#,
        )],
        &[DOMAIN, "okhttp"],
    );
}
