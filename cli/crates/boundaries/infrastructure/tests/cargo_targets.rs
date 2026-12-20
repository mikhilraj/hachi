//! Each explicit Cargo target compiles source owned by its declaring package.
#[path = "support/inspection.rs"]
mod inspection;
use boundaries_infrastructure::{
    inspect::{Snapshot, check},
    registry,
};
use inspection::{inspect, inspect_with_policy};
use std::collections::{BTreeMap, BTreeSet};

const DOMAIN: &str = "backend/crates/orders/domain/Cargo.toml";

#[test]
fn physical_target_paths_cannot_borrow_another_layer_or_workspace() {
    for (file, manifest, field, line) in [
        (
            DOMAIN,
            "[lib]\nname='orders_domain'\npath='../infrastructure/src/lib.rs'",
            "lib.path",
            3,
        ),
        (
            DOMAIN,
            "lib.path = '../../payments/domain/src/lib.rs'",
            "lib.path",
            1,
        ),
        (
            DOMAIN,
            "package.build = '../infrastructure/build.rs'",
            "package.build",
            1,
        ),
        (
            "backend/Cargo.toml",
            "[[bin]]\nname='worker'\npath='src/bin/worker.rs'\n[[bin]]\nname='admin'\npath='crates/orders/infrastructure/src/lib.rs'",
            "bin.path",
            6,
        ),
        (
            "backend/Cargo.toml",
            "bin = [{name='admin', path='../sdk/src/lib.rs'}]",
            "bin.path",
            1,
        ),
        (
            "sdk/Cargo.toml",
            "lib = { path='crates/shared/gateway/infrastructure/src/lib.rs' }",
            "lib.path",
            1,
        ),
        (
            "sdk/Cargo.toml",
            "package.build='xtask/src/main.rs'",
            "package.build",
            1,
        ),
        (
            "sdk/Cargo.toml",
            "lib.path='host/crates/shared/common/domain/src/lib.rs'",
            "lib.path",
            1,
        ),
        (
            "desktop/crates/shell/infrastructure/Cargo.toml",
            "[lib]\npath='../../../../sdk/src/lib.rs'",
            "lib.path",
            2,
        ),
        (
            "graphics/android-cdylib/Cargo.toml",
            "[package]\nbuild='../../backend/build.rs'",
            "package.build",
            2,
        ),
        (
            "contracts/crates/shared/api/domain/Cargo.toml",
            "lib.path = '/repo/contracts/crates/shared/api/application/src/lib.rs'",
            "lib.path",
            1,
        ),
        (
            "runtime/crates/orders/application/Cargo.toml",
            "[lib]\npath='../domain/src/lib.rs'",
            "lib.path",
            2,
        ),
        (
            "wasm/cdylib/Cargo.toml",
            "package.build = '../../runtime/build.rs'",
            "package.build",
            1,
        ),
        (
            "sdk/xtask/Cargo.toml",
            "package.build = '../../../unrelated/build.rs'",
            "package.build",
            1,
        ),
    ] {
        let files = [(file, manifest)];
        assert_eq!(inspect_with_policy(&files, false), Vec::<String>::new());
        let errors = inspect(&files);
        assert_eq!(errors.len(), 1, "{file}: {manifest}: {errors:?}");
        assert!(
            errors[0].starts_with(&format!("{file}:{line}:")) && errors[0].contains(field),
            "{errors:?}"
        );
    }
}

#[test]
fn local_sources_and_legitimate_dependency_exceptions_survive() {
    let files = [
        (
            DOMAIN,
            "[package]\nbuild=false\n[lib]\npath='src/../src/lib.rs'",
        ),
        (
            "backend/Cargo.toml",
            "[workspace.dependencies]\napi={path='../contracts/crates/shared/api/domain'}\n[[bin]]\nname='migrate'\npath='src/bin/migrate.rs'",
        ),
        (
            "desktop/tests/Cargo.toml",
            "[lib]\nname='desktop_test_support'\npath='support/mod.rs'\n[[test]]\nname='contract'\npath='main.rs'",
        ),
        (
            "desktop/src-tauri/Cargo.toml",
            "package.build=true\nbin=[{name='app',path='src/main.rs'}]",
        ),
        (
            "sdk/crates/shared/native/infrastructure/Cargo.toml",
            "package.build='build.rs'",
        ),
        ("runtime/Cargo.toml", "lib.path='/repo/runtime/src/lib.rs'"),
    ];
    assert_eq!(inspect(&files), Vec::<String>::new());
}

#[test]
fn only_the_physical_cabi_package_can_front_other_feature_facades() {
    for root in ["sdk", "sdk/host"] {
        for (owner, path) in [
            ("shared/cabi", "../../../orders/application"),
            ("shared_cabi", "../../orders/application"),
            ("shared/other", "../../../orders/application"),
        ] {
            let ws = format!("{root}/Cargo.toml");
            let src = format!("{root}/crates/{owner}/presentation/Cargo.toml");
            let dst = format!("{root}/crates/orders/application/Cargo.toml");
            let direct = format!("dependencies.ui={{package='orders-application',path='{path}'}}");
            for consumer in [direct.as_str(), "dependencies.ui.workspace=true"] {
                let files = [
                    (
                        ws.as_str(),
                        "workspace.dependencies.ui={package='orders-application',path='crates/orders/application'}",
                    ),
                    (src.as_str(), consumer),
                    (dst.as_str(), "package.name='orders-application'"),
                ];
                let findings = inspect(&files);
                if root == "sdk" && owner == "shared/cabi" {
                    assert!(findings.is_empty(), "{files:?} {findings:?}");
                } else {
                    assert!(
                        findings.iter().any(|m| m.contains("cross-module")),
                        "{files:?} {findings:?}"
                    );
                }
                assert_eq!(
                    inspect_with_policy(&files, false).is_empty(),
                    owner != "shared/other"
                );
            }
        }
    }
}

#[test]
fn sdk_host_and_core_share_external_ownership_and_reserved_names() {
    let driver = "dependencies.local={package='custom-io',version='1'}";
    let host = "sdk/host/crates/shared/device/infrastructure/Cargo.toml";
    let core = "sdk/crates/shared/device/infrastructure/Cargo.toml";
    assert!(inspect(&[(host, driver)]).is_empty());
    let errors = inspect(&[(core, driver), (host, driver)]);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("already owned"), "{errors:?}");
    for (file, source, reason) in [
        (
            "sdk/host/crates/shared/native/infrastructure/Cargo.toml",
            "build-dependencies.cc='1'",
            "not owned",
        ),
        (
            "sdk/host/crates/shared/kernel/domain/src/lib.rs",
            "",
            "kernel belongs only",
        ),
        (
            "sdk/host/crates/shared/kernel/domain/Cargo.toml",
            "",
            "kernel belongs only",
        ),
        (
            "sdk/host/crates/orders/application/Cargo.toml",
            "dependencies.p={path='../../../x/crates/orders/domain'}",
            "layer owner",
        ),
        (
            "sdk/host/crates/orders/application/Cargo.toml",
            "dependencies.p={path='../../..'}",
            "layer owner",
        ),
    ] {
        let issues = inspect(&[(file, source)]);
        assert_eq!(issues.len(), 1, "{file} {issues:?}");
        assert!(issues[0].contains(reason), "{file} {issues:?}");
    }
}

#[test]
fn optional_host_does_not_expand_the_workspace_source_boundary() {
    let host = "sdk/host/crates/orders/infrastructure/Cargo.toml";
    let error = inspect(&[(
        host,
        "lib.path='../../../../crates/orders/infrastructure/src/lib.rs'",
    )]);
    assert!(
        error.iter().any(|s| s.contains("outside its package")),
        "{error:?}"
    );
    let locals = [
        (
            host,
            "lib.path='src/lib.rs'\ndependencies.port={path='../../../../crates/orders/domain'}",
        ),
        (
            "sdk/host/Cargo.toml",
            "dependencies.api={path='..'}\n[[bin]]\npath='src/main.rs'",
        ),
    ];
    assert!(inspect(&locals).is_empty());
}

#[test]
fn resolve_aliases_before_dot_dot_and_reject_cycles() {
    let rules = registry::parse(
        include_str!("../../../../../_cross_target/folder-structures/repo.toml"),
        include_str!("../../../../../_cross_target/design-rules/organization/monorepo-layout.toml"),
    )
    .unwrap();
    let lib = "backend/crates/orders/domain/src/lib.rs";
    let paths = BTreeSet::from([DOMAIN.to_owned(), lib.to_owned()]);
    let links = BTreeMap::from([
        (
            "backend/crates/orders/domain/local".into(),
            "src/sub".into(),
        ),
        (
            "backend/crates/orders/domain/foreign".into(),
            "../infrastructure/src".into(),
        ),
        ("backend/crates/orders/domain/cycle".into(), "cycle".into()),
    ]);
    let sources = BTreeMap::from([
        (
            DOMAIN.to_owned(),
            "package.build='cycle'\nlib.path='local/../lib.rs'\n[[bin]]\npath='foreign/../src/lib.rs'"
                .into(),
        ),
        (
            lib.into(),
            r#"include!("../local/../helper.rs");
               #[path="../foreign/../src/driver.rs"] mod driver;
               include!("../cycle/helper.rs");"#
                .into(),
        ),
    ]);
    let findings = check(
        &Snapshot {
            root: "/repo",
            paths: &paths,
            missing: &BTreeSet::new(),
            reserved: &BTreeSet::new(),
            links: &links,
            sources: &sources,
        },
        &rules,
    )
    .violations;
    assert_eq!(findings.len(), 4, "{findings:?}");
    assert!(
        findings
            .iter()
            .any(|s| s.contains(&format!("{lib}:2:")) && s.contains("infrastructure")),
        "{findings:?}"
    );
    assert!(
        findings
            .iter()
            .any(|s| s.contains(&format!("{lib}:3:")) && s.contains("outside the repo")),
        "{findings:?}"
    );
    assert!(
        findings
            .iter()
            .any(|s| s.contains(":1:") && s.contains("outside the repo")),
        "{findings:?}"
    );
    assert!(
        findings
            .iter()
            .any(|s| s.contains(":4:") && s.contains("infrastructure")),
        "{findings:?}"
    );
}

#[test]
fn rust_source_references_obey_the_same_package_boundary() {
    let domain = "backend/crates/orders/domain/src/lib.rs";
    for (file, source) in [
        (
            domain,
            "#[path = \"../../infrastructure/src/helper.rs\"]\nmod helper;",
        ),
        (
            domain,
            "#[cfg_attr(all(), path = \"../../infrastructure/src/helper.rs\")] mod helper;",
        ),
        (
            domain,
            r#"#[r#cfg_attr(true, r#path="../../infrastructure/src/helper.rs")] mod helper;"#,
        ),
        (
            domain,
            r#"fn f() { #[path="../../infrastructure/src/helper.rs"] mod helper; }"#,
        ),
        (
            domain,
            r#"mod nested { #[path="../../../infrastructure/src/helper.rs"] mod helper; }"#,
        ),
        (
            domain,
            r#"#[path="nested/another"] mod nested { #[path="../../../../infrastructure/src/helper.rs"] mod helper; }"#,
        ),
        (
            "backend/crates/src/domain/src/lib.rs",
            r#"::std::r#include!("../../infrastructure/src/helper.rs");"#,
        ),
        (
            domain,
            "::core::include!(\"../../infrastructure/src/helper.rs\");",
        ),
        (
            domain,
            "std::include!(\"../../infrastructure/src/helper.rs\");",
        ),
        (
            domain,
            "include /* file */ !(r#\"../../../payments/domain/src/helper.rs\"#,);",
        ),
        (
            "sdk/src/lib.rs",
            "include!(\"../crates/orders/domain/src/helper.rs\");",
        ),
        (
            "backend/crates/orders/domain/build.rs",
            "#[path=\"../application/src/helper.rs\"] mod helper;",
        ),
    ] {
        let files = [(file, source)];
        assert!(inspect_with_policy(&files, false).is_empty());
        let problems = inspect(&files);
        assert_eq!(problems.len(), 1, "{file}: {source}: {problems:?}");
        assert!(
            problems[0].starts_with(&format!("{file}:1:")) && problems[0].contains("helper.rs"),
            "{problems:?}"
        );
    }
    let local = r##"
        #[path = "../src/helper.rs"] mod helper;
        #[cfg_attr(unix, path = "local.rs")] mod platform;
        include!("local.rs");
        mod nested { #[path="../../local.rs"] mod helper; }
        #[path="nested/another"] mod with_base { #[path="../../../local.rs"] mod helper; }
        other::include!("../../infrastructure/src/helper.rs");
        include_str!("../../infrastructure/src/helper.rs");
        include!(concat!(env!("OUT_DIR"), "/generated.rs"));
        // include!("../../infrastructure/src/helper.rs");
        const EXAMPLE: &str = r#"#[path = "../../infrastructure/src/helper.rs"] mod helper;"#;
    "##;
    assert!(inspect(&[(domain, local)]).is_empty());
}

#[test]
fn sdk_wasm_redactor_can_reach_only_the_primary_rules_application() {
    const WASM: &str = "sdk/crates/shared/wasm/presentation/Cargo.toml";
    const ROOT: &str = "sdk/Cargo.toml";
    let pin = "workspace.dependencies.redact={package='rules-application',path='crates/rules/application'}";
    for manifest in [
        "dependencies.redact={package='rules-application',path='../../../rules/application'}",
        "dependencies.redact.workspace=true",
    ] {
        let files = [(ROOT, pin), (WASM, manifest)];
        assert_eq!(inspect(&files), Vec::<String>::new());
        assert!(
            inspect_with_policy(&files, false)
                .iter()
                .any(|s| s.contains("cross-module"))
        );
    }
    for illegal in [
        "build-dependencies.redact.workspace=true",
        "dependencies.rules-application='1'",
    ] {
        let errors = inspect(&[(ROOT, pin), (WASM, illegal)]);
        assert!(errors.iter().any(|s| s.contains("edge")), "{errors:?}");
    }
    for (src, path) in [
        (WASM, "crates/orders/application"),
        (WASM, "crates/rules/domain"),
        (WASM, "host/crates/rules/application"),
        (
            "sdk/host/crates/shared/wasm/presentation/Cargo.toml",
            "crates/rules/application",
        ),
        (
            "sdk/crates/shared_wasm/presentation/Cargo.toml",
            "crates/rules/application",
        ),
    ] {
        let target = pin.replace("crates/rules/application", path);
        let errors = inspect(&[(ROOT, &target), (src, "dependencies.redact.workspace=true")]);
        assert!(
            errors
                .iter()
                .any(|s| s.starts_with(src) && s.contains("edge")),
            "{src} -> {path}: {errors:?}"
        );
    }
}

#[test]
fn sdk_wasm_adapter_has_a_closed_set_of_production_dependencies() {
    let adapter = "sdk/crates/shared/wasm/presentation/Cargo.toml";
    let root = "sdk/Cargo.toml";
    let deps = r#"
        [dependencies]
        thiserror = "1"
        binding = { package = "wasm-bindgen", version = "0.2" }
        api.workspace = true
    "#;
    for owner in [
        "workspace.dependencies.api={package='shared-api-application',path='../contracts/crates/shared/api/application'}",
        "workspace.dependencies.api={package='shared-api-application',version='1'}",
    ] {
        let errors = inspect(&[(root, owner), (adapter, deps)]);
        assert!(errors.is_empty(), "{errors:?}");
    }
    for manifest in [
        "dependencies.shared-async-application={path='../../async/application'}",
        "dependencies.shared-common-presentation={path='../../common/presentation'}",
        "dependencies.shared-api-application={path='../../other/application'}",
        "dependencies.wasm-bindgen={path='../../common/presentation'}",
        "dependencies.unrelated={path='../../../rules/application'}",
    ] {
        let errors = inspect(&[(adapter, manifest)]);
        assert!(
            errors.iter().any(|s| s.contains("edge")),
            "{manifest}: {errors:?}"
        );
    }
    for edge in [
        "dependencies.bindings={package='shared-wasm-presentation',path='crates/shared/wasm/presentation'}",
        "workspace.dependencies.bindings={package='shared-wasm-presentation',path='crates/shared/wasm/presentation'}\ndependencies.bindings.workspace=true",
    ] {
        let errors = inspect(&[(root, edge)]);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("SDK root"));
        assert!(inspect_with_policy(&[(root, edge)], false).is_empty());
    }
}
