use super::*;

fn owner(path: &str) -> Option<&'static str> {
    match path.split('/').next()? {
        "ios" if path.starts_with("ios/swift-sdk") => Some("swift-sdk"),
        "ios" if path.starts_with("ios/watchos-app") => Some("watchos-app"),
        "ios" => Some("swift-app"),
        "macos" => Some("macos-app"),
        "backend" => Some("rust-backend"),
        "sdk" => Some("rust-sdk"),
        _ => None,
    }
}

fn scan<'a>(files: &[(&'a str, &'a str)]) -> Vec<(&'a str, Finding)> {
    let tracked = files.iter().map(|(path, _)| path.to_string()).collect();
    check(
        files.iter().copied(),
        &tracked,
        "/repo",
        owner,
        |from, to| matches!(from, "macos-app" | "swift-app") && to == "swift-sdk",
    )
}

#[test]
fn checker_and_manifest_must_be_paired_without_script_execution() {
    let missing = scan(&[(SDK, "let package = Package(name: \"Example\")")]);
    assert!(
        missing
            .iter()
            .any(|(_, f)| f.message.contains("requires a tracked"))
    );
    let orphan = scan(&[(CHECKER, "raise SystemExit(1)")]);
    assert_eq!(orphan.len(), 1);
    assert!(
        orphan[0]
            .1
            .message
            .contains("missing ios/swift-sdk/Package.swift")
    );
}

#[test]
fn standalone_paths_are_checked_without_inventing_a_package_graph() {
    for fragment in [
        r#"let folder = "../sdk-baselines""#,
        r#".package(path: "Vendor/c-sdk")"#,
    ] {
        assert!(scan(&[(SDK, fragment), (CHECKER, "pass")]).is_empty());
    }
    for manifest in [
        "let package = loadFromEnvironment()",
        "let package = Package(",
    ] {
        assert!(
            scan(&[(SDK, manifest), (CHECKER, "pass")])
                .iter()
                .any(|(_, f)| f.message.contains("unresolved"))
        );
    }
}

#[test]
fn literal_paths_use_registry_and_language_specific_comments() {
    let source = r#"// .package(path: "../../sdk")
.package(path: "../../ios/swift-sdk")
.package(path: /* outer /* inner */ */ "/repo/sdk")
.package(path: "../.././sdk")
"#;
    let results = scan(&[
        ("macos/macos-app/Package.swift", source),
        (
            "ios/swift-app/Sources/Read.swift",
            "\u{feff}// ../sdk/\nlet path = \"../../sdk/a\"\nlet nonmatch = \"../mock-backend/a\"",
        ),
        (
            "ios/swift-sdk/Sources/Core/shim.c",
            "#include \"../backend/codec.h\"",
        ),
        ("ios/swift-sdk/Sources/backend/codec.h", "#pragma once"),
        (
            "ios/watchos-app/Package.swift",
            ".package(path: \"../swift-sdk\")",
        ),
    ]);
    assert_eq!(results.len(), 4, "{results:?}");
    assert_eq!(
        results.iter().map(|(_, f)| f.line).collect::<Vec<_>>(),
        [2, 1, 3, 4]
    );
}

#[test]
fn swiftpm_static_map_and_flat_map_match_the_documented_template() {
    let manifest = r#"
        let modules = ["DemoSdkBooks","DemoSdkLoans"]
        let apis = modules.map { $0 + "Api" }
        let kernel = "DemoSdkKernel"
        let package = Package(
            name:"DemoSdk",
            products: ([kernel] + apis).map { .library(name:$0, targets:[$0]) },
            dependencies: [],
            targets:[.target(name:kernel)] + modules.flatMap { module -> [Target] in [
                .target(name:module+"Domain", dependencies:[.target(name:kernel)]),
                .target(name:module+"Application", dependencies:[module+"Domain"]),
                .target(name:module+"Api", dependencies:[module+"Application"]),
            ] }
        )"#;
    let doc = manifest::parse(manifest);
    assert_eq!(doc.targets.len(), 7);
    assert_eq!(doc.products.len(), 3);
    let results = scan(&[
        (SDK, manifest),
        (CHECKER, "# checker"),
        (
            "ios/swift-sdk/Sources/DemoSdkBooksApi/Read.swift",
            "import DemoSdkKernel\nimport DemoSdkLoansDomain",
        ),
    ]);
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0].1.line, 2);
    assert!(results[0].1.message.contains("dependency closure"));
}

#[test]
fn illegal_edges_and_unpublished_targets_are_diagnosed_statically() {
    let manifest = r#"
        let package = Package(name:"DemoSdk",
            products:[.library(name:"DemoSdkBooksApi", targets:["DemoSdkBooksApi"])],
            dependencies:[.package(url:"https://example.invalid", from:"1.0.0")],
            targets:[
                .target(name:"DemoSdkBooksApi", dependencies:["DemoSdkBooksDomain"]),
                .target(name:"DemoSdkBooksDomain", dependencies:["DemoSdkBooksApi"]),
                .target(name:"DemoSdkSharedCache")
            ])"#;
    let results = scan(&[(SDK, manifest), (CHECKER, "# checker")]);
    for reason in [
        "external SwiftPM",
        "cycle",
        "flat shared",
        "unreachable",
        "API must not",
    ] {
        assert!(
            results.iter().any(|(_, f)| f.message.contains(reason)),
            "{reason}: {results:?}"
        );
    }
}

#[test]
fn unresolved_or_recursive_data_does_not_evaluate_swift() {
    let manifest = r#"let cycle = cycle
    let package = Package(name:"DemoSdk", targets:cycle)"#;
    assert!(manifest::parse(manifest).unresolved);
    assert!(
        manifest::parse("let package = Package(name: \"Demo\", targets: loadFromEnvironment())")
            .unresolved
    );
}
