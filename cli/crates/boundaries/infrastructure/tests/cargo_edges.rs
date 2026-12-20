#[path = "support/inspection.rs"]
mod inspection;
use boundaries_infrastructure::inspect::is_input;
use inspection::inspect;

const APPLICATION: &str = "backend/crates/orders/application/Cargo.toml";
const ROOT: &str = "backend/Cargo.toml";

#[test]
fn desktop_shell_and_test_support_have_named_ports() {
    const SHELL: &str = "desktop/crates/shell/infrastructure/Cargo.toml";
    for section in [
        "dependencies",
        "build-dependencies",
        "target.'cfg(unix)'.dependencies",
    ] {
        for (path, legal) in [
            ("../domain", true),
            ("../application", false),
            ("../../shared/logging/infrastructure", true),
            ("../../shared/logging/application", false),
            ("../../shared/platform/domain", true),
            ("../../shared/unknown/domain", false),
        ] {
            let manifest = format!("[{section}]\nalias={{path='{path}'}}");
            let result = inspect(&[(SHELL, &manifest)]);
            assert_eq!(result.is_empty(), legal, "{manifest}: {result:?}");
        }
    }
    let workspace = "[workspace.dependencies]\nfoo={ package='demo-desktop-tests', path='tests' }\ninner={package='shell-application',path='crates/shell/application'}";
    for key in ["foo", "inner"] {
        let member = format!("[dependencies]\n{key}.workspace=true");
        let result = inspect(&[("desktop/Cargo.toml", workspace), (SHELL, &member)]);
        assert_eq!(result.len(), 1, "{member}: {result:?}");
    }
    let test = "desktop/tests/Cargo.toml";
    let edges = "[dependencies]\nport={path='../crates/shell/domain'}\n[dev-dependencies]\napp={path='../crates/shell/application'}";
    assert!(inspect(&[(test, edges)]).is_empty());
    let bad = edges.replace("dev-dependencies", "build-dependencies");
    let issues = inspect(&[(test, &bad)]);
    assert!(
        issues.iter().any(|s| s.contains("desktop-test-support")),
        "{issues:?}"
    );
}

#[test]
fn inherited_aliases_take_the_owner_path_even_with_member_fields() {
    let workspace = r#"[workspace.dependencies]
safe = { package = "orders-domain", path = "crates/orders/domain" }
storage = { package = "orders-infrastructure", path = "crates/orders/infrastructure" }
peer = { package = "orders-domain", path = "crates/invoices/domain" }"#;
    for section in [
        r#""depe\x6edencies""#,
        "build_dependencies",
        "build-dependencies",
        r#"target.'cfg(unix)'.dependencies"#,
        r#"target."cfg(any())".build-dependencies"#,
    ] {
        for (name, reason) in [("storage", "layer edge"), ("peer", "cross-module")] {
            let member = format!(
                "[{section}]\n{name} = {{ workspace=true, package='orders-domain', path='../domain' }}"
            );
            let result = inspect(&[(ROOT, workspace), (APPLICATION, &member)]);
            assert_eq!(result.len(), 1, "{result:?}");
            assert!(
                result[0].contains(reason) && result[0].contains(":2:"),
                "{result:?}"
            );
        }
    }
    let member = r#"["depe\x6Edencies"]
safe = { workspace=true, package='orders-infrastructure', path='../infrastructure' }
[dev-dependencies]
storage.workspace=true"#;
    assert!(inspect(&[(ROOT, workspace), (APPLICATION, member)]).is_empty());
}

#[test]
fn every_declared_path_must_be_owned_including_patches_and_dev() {
    for section in [
        r#"patch."crates-io""#,
        "replace",
        "dependencies",
        "dev-dependencies",
        "target.'cfg(test)'.dev_dependencies",
        "workspace.dependencies",
    ] {
        for (raw, reason) in [
            ("../sdk", "cross-workspace path"),
            ("/repo-copy/sdk", "outside the repo"),
            ("../../other", "outside the repo"),
            ("../unknown", "no registry root"),
        ] {
            let member = format!("[{section}]\nentry = {{ path='{raw}' }}");
            let result = inspect(&[(ROOT, &member)]);
            assert!(
                result.iter().any(|s| s.contains(reason)),
                "{member}: {result:?}"
            );
        }
    }
    assert!(!is_input(".hachi/stack/examples/demo/Cargo.toml"));
    assert!(!is_input("sdk/fuzz/Cargo.toml"));
    assert!(inspect(&[(APPLICATION, "[dependencies\n")])[0].contains("cannot parse"));
}

#[test]
fn explicit_workspace_uses_its_own_aliases_and_cannot_cross_targets() {
    let member = "[package]\nworkspace='../../../host'\n[dependencies]\nport.workspace=true";
    let src = "sdk/crates/adapters/application/Cargo.toml";
    let main = "[workspace.dependencies]\nport={ path='crates/adapters/domain' }";
    let nested = "[workspace.dependencies]\nport={ path='../crates/session/domain' }";
    let result = inspect(&[
        ("sdk/Cargo.toml", main),
        ("sdk/host/Cargo.toml", nested),
        (src, member),
    ]);
    assert_eq!(result.len(), 1);
    assert!(result[0].contains("cross-module"));
    let result = inspect(&[
        (ROOT, main),
        (src, &member.replace("../../../host", "../../../../backend")),
    ]);
    assert!(result.iter().any(|s| s.contains("same target")));
}

#[test]
fn sanctioned_edges_are_exact_and_directional() {
    let control = ".hachi/product/overrides/rust-backend/design-rules/agent-split.toml";
    let sanction = "[sanctioned_edges.lookup]\nfrom='orders-application'\nto='invoices-application'\nreason='Read a published invoice total'\nactive=true\nread_only=true";
    let dep = "[dependencies]\ninvoices-application = '1'";
    assert!(inspect(&[(APPLICATION, dep)])[0].contains("cross-module"));
    assert!(inspect(&[(control, sanction), (APPLICATION, dep)]).is_empty());
    for (path, source) in [
        (APPLICATION, "[dependencies]\ninvoices-domain='1'"),
        (
            "backend/crates/invoices/application/Cargo.toml",
            "[dependencies]\norders-application='1'",
        ),
        ("sdk/crates/orders/application/Cargo.toml", dep),
        ("backend/crates/shared/books/application/Cargo.toml", dep),
    ] {
        assert!(
            inspect(&[(control, sanction), (path, source)])
                .iter()
                .any(|s| s.contains("cross-module"))
        );
    }
    assert!(
        inspect(&[
            (
                control,
                &sanction.replace("read_only=true", "read_only=false")
            ),
            (APPLICATION, dep)
        ])
        .iter()
        .any(|s| s.contains("read-only"))
    );
}

#[test]
fn versioned_wire_crates_and_composition_roots_have_fixed_owners() {
    let wire = "[dependencies]\nadapter = { package='shared_api_infrastructure', version='1' }";
    for path in [
        "sdk/crates/shared/gateway/infrastructure/Cargo.toml",
        "runtime/crates/shared/gateway/infrastructure/Cargo.toml",
        "wasm/crates/shared/contracts/infrastructure/Cargo.toml",
        "backend/crates/shared/llm/infrastructure/Cargo.toml",
        "backend/xtask/Cargo.toml",
    ] {
        let ok = inspect(&[(path, wire)]);
        assert!(ok.is_empty(), "{path}: {ok:?}");
    }
    assert!(
        inspect(&[(APPLICATION, wire)])
            .iter()
            .any(|s| s.contains("wire_crate_importers"))
    );
    let root = "[dependencies]\nbase = {path='../../..'}";
    assert!(inspect(&[(APPLICATION, root)])[0].contains("composition root"));
    let alias = "[dependencies]\nbase = {package='company-backend', version='1'}";
    assert!(
        inspect(&[
            (APPLICATION, alias),
            (ROOT, "[package]\nname='company-backend'")
        ])[0]
            .contains("composition root")
    );
}

#[test]
fn contract_mode_applies_to_both_cargo_and_c_includes_and_malformed_modes_fail_closed() {
    let ws = "[workspace.dependencies]\napi={path='../contracts/crates/shared/api/domain'}";
    assert!(inspect(&[(ROOT, ws)]).is_empty());
    for mode in ["mode = 'artifact'", "mode = 'unknown'", "[broken"] {
        let bad = inspect(&[
            (ROOT, ws),
            (".hachi/contracts.toml", mode),
            ("c/tests/ct.c", "#include <../../../external/root.h>"),
        ]);
        assert!(
            bad.iter().any(|s| s.contains("sibling contracts"))
                && bad.iter().any(|s| s.contains("outside the repository")),
            "{bad:?}"
        );
    }
    for descriptor in [
        ".hachi/contracts.toml",
        ".code-generation-config/contracts.toml",
    ] {
        let bad = inspect(&[
            (ROOT, ws),
            (descriptor, "mode='workspace'"),
            ("contracts.lock.json", "{}"),
            ("c/tests/ct.c", "#include <../../../external/root.h>"),
        ]);
        for issue in [
            "workspace mode conflicts",
            "sibling contracts",
            "outside the repository",
        ] {
            assert!(bad.iter().any(|s| s.contains(issue)), "{bad:?}");
        }
    }
    assert!(
        inspect(&[(
            "contracts/crates/shared/kernel/domain/Cargo.toml",
            "[dependencies]\nshared-api-domain='1'"
        )])[0]
            .contains("cannot depend")
    );
    assert!(
        inspect(&[("backend/crates/shared/kernel/src/foo.rs", "")])[0]
            .contains("kernel belongs only")
    );
}

#[test]
fn only_active_canonical_read_only_queries_can_grant_a_normal_edge() {
    let dep = "[dependencies]\ninvoices-application='1'";
    let build = dep.replace("dependencies", "build-dependencies");
    let active = "[sanctioned_edges.lookup]\nfrom='orders-application'\nto='invoices-application'\nreason='Read total'\nread_only=true\nactive=true";
    for cfg in [".hachi", ".code-generation-config"] {
        let canonical =
            format!("{cfg}/product/overrides/rust-backend/design-rules/agent-split.toml");
        assert!(inspect(&[(&canonical, active), (APPLICATION, dep)]).is_empty());
        let bound = format!("[metadata]\nbinds=['rust-backend']\n{active}");
        let conditional = dep.replace("dependencies", "target.'cfg(unix)'.dependencies");
        assert!(inspect(&[(&canonical, &bound), (APPLICATION, &conditional)]).is_empty());
        for (path, row, source) in [
            (
                canonical.clone(),
                bound.replace("rust-backend", "absent"),
                dep,
            ),
            (
                canonical.clone(),
                format!("[metadata]\nactive=false\n{active}"),
                dep,
            ),
            (
                canonical.clone(),
                active.replace("active=true", "active=false"),
                dep,
            ),
            (
                canonical.clone(),
                active.replace("active=true", "active='true'"),
                dep,
            ),
            (canonical.clone(), active.replace("active=true", ""), dep),
            (canonical.clone(), active.into(), build.as_str()),
            (
                canonical.replace("design-rules", "archive/design-rules"),
                active.into(),
                dep,
            ),
            (
                canonical.replace("design-rules", "unrelated"),
                active.into(),
                dep,
            ),
        ] {
            let findings = inspect(&[(&path, &row), (APPLICATION, source)]);
            assert!(
                findings.iter().any(|s| s.contains("cross-module")),
                "{path}: {row}: {findings:?}"
            );
        }
    }
}
