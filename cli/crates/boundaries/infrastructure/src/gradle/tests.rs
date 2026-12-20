use super::*;

#[test]
fn kotlin_configuration_receivers() {
    let mut group = "";
    let mut failed = Vec::new();
    let mut checked = 0;
    for (index, line) in include_str!("../../../../../../scripts/tests/boundary_lexer.cases")
        .lines()
        .enumerate()
    {
        if line.starts_with('[') && line.ends_with(']') {
            group = line;
            continue;
        }
        if !matches!(group, "[gradle]" | "[gradle-local]")
            || line.is_empty()
            || line.starts_with('#')
        {
            continue;
        }
        let source = format!(
            "dependencies {{ testImplementation({}) }}",
            line.replace("\\n", "\n")
        );
        let findings = check([("android/sdk/agent/domain/build.gradle.kts", source.as_str())]);
        let ok = if group == "[gradle]" {
            findings.iter().any(|(_, f)| {
                f.message
                    .contains(":sdk:testing is a test-only sdk project")
            })
        } else {
            findings.is_empty()
        };
        if !ok {
            failed.push(format!("{}: {line}", index + 1));
        }
        checked += 1;
    }
    assert!(checked > 300);
    assert!(
        failed.is_empty(),
        "{} failures:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

const APP: &str = "android/app/build.gradle.kts";

#[test]
fn settings_registration_and_real_runtime_exports_are_both_required() {
    let settings = r#"
val moduleLayers = mapOf<String,List<String>>("books" to listOf("api"))
moduleLayers.forEach { (module, layers) ->
    layers.forEach { layer -> include(":sdk:${module}:${layer}") }
}
fileTree("sources").matching { include(":sdk:private:api") }
"#;
    let runtime = r#"
dependencies {
  api(project(mapOf("path" to ":sdk:books:api")))
  api(project(":sdk:private:api"))
  constraints { api(project(":sdk:kernel")) { because("}") } }
  implementation(project(":sdk:shared:common:api"))
}"#;
    let app = r#"implementation(project(":sdk:books:api"))
implementation(project(":sdk:kernel"))
implementation(project(":sdk:private:api"))
implementation(project(":sdk:shared:common:api"))"#;
    let findings = check([(APP, app), (RUNTIME, runtime), (SETTINGS, settings)]);
    assert_eq!(
        findings
            .iter()
            .map(|(path, f)| (*path, f.line))
            .collect::<Vec<_>>(),
        [(APP, 2), (APP, 3), (APP, 4)]
    );
    assert!(
        findings
            .iter()
            .all(|(_, f)| f.message.contains("not a public sdk project"))
    );
}

#[test]
fn checks_phone_wear_and_gradle_accessors_in_both_dialects() {
    let phone = "android/feature/books/build.gradle";
    let wear = "android/wear/tile/build.gradle.kts";
    let findings = check([
        (
            phone,
            "implementation project(':core:ui')\nimplementation projects.feature.loans",
        ),
        (
            wear,
            "implementation(projects.sdk.kernel)\nimplementation(projects.sdk.runtime)",
        ),
    ]);
    assert_eq!(
        findings
            .iter()
            .map(|(path, f)| (*path, f.line))
            .collect::<Vec<_>>(),
        [(phone, 2), (wear, 2)]
    );
    assert!(check([(APP, "testImplementation(projects.sdk.testingAndroid)")]).is_empty());
    assert!(
        check([(
            "android/core/common/build.gradle.kts",
            "testImplementation(project(\":core:testing\"))"
        )])
        .is_empty()
    );
    assert!(
        check([(
            "android/wear/core/testing/build.gradle.kts",
            "api(project(\":sdk:testing-android\"))"
        )])
        .is_empty()
    );
}

#[test]
fn malformed_targets_and_indirect_configuration_fail_closed() {
    let path = "android/sdk/books/api/build.gradle.kts";
    let source = r#"/* outer /* hidden */ comment */
add(cfg, project(":sdk:books:application"))
implementation(project(path = ":sdk:" + layer))
implementation(project(":sdk:books:domain")
implementation(project(
"#;
    let found = check([(path, source)]);
    for (line, text) in [
        (2, "may expose only"),
        (3, "cannot derive"),
        (4, "forbidden SDK DDD"),
        (5, "cannot parse"),
    ] {
        assert!(
            found
                .iter()
                .any(|(_, f)| f.line == line && f.message.contains(text)),
            "{found:?}"
        );
    }
}

#[test]
fn tests_and_shared_owners_keep_their_layer_restrictions() {
    for (src, dep, reason) in [
        ("books/domain", "books/domain", "self-dependency"),
        ("books/api", "testing", "even in tests"),
        ("books/application", "loans/domain", "cross-module"),
        (
            "shared/core/application",
            "books/domain",
            "shared SDK project",
        ),
        (
            "books/infrastructure",
            "shared/ffi/infrastructure",
            "only :sdk:shared:core",
        ),
        ("fixture", "kernel", "may depend only"),
    ] {
        let file = format!("android/sdk/{src}/build.gradle.kts");
        let source = format!(
            "testImplementation(project(\":sdk:{}\"))",
            dep.replace('/', ":")
        );
        assert!(
            check([(file.as_str(), source.as_str())])
                .iter()
                .any(|(_, f)| f.message.contains(reason)),
            "{src} -> {dep}"
        );
    }
}

#[test]
fn supplied_registry_controls_edges_and_build_logic_is_not_a_project() {
    let source = "implementation(project(\":sdk:runtime\"))";
    assert!(check([(APP, source)]).is_empty());
    let denied = check_with_edges([(APP, source)], |_, _| false);
    assert!(denied[0].1.message.contains("kotlin-app -> kotlin-sdk"));
    assert!(!is_input("android/build-logic/convention/build.gradle.kts"));
    assert!(!is_input("android/build.gradle.kts"));
}
