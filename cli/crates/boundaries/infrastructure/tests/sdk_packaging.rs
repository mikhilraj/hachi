//! Selecting a native command changes packaging, never workspace ownership.
#[path = "support/inspection.rs"]
mod inspection;
use inspection::{inspect, inspect_with_policy};

const PRODUCT: &str = ".hachi/product/contracts/rust-sdk-modules.toml";
const LEGACY: &str = ".code-generation-config/product/contracts/rust-sdk-modules.toml";
const NATIVE: &str = "[packaging]\nnative_cli=true";
const MANIFEST: &str = "sdk/Cargo.toml";
const LIB: &str = "sdk/src/lib.rs";
const MAIN: &str = "sdk/src/main.rs";
const ROOT: &str = "package.name='my-app-sdk'\npackage.autobins=false\nlib.path='src/lib.rs'";
const BIN: &str = "[[bin]]\nname='my-app-cli'\npath='src/main.rs'";

fn native(manifest: &str) -> Vec<String> {
    inspect(&[
        (PRODUCT, NATIVE),
        (MANIFEST, manifest),
        (LIB, ""),
        (MAIN, ""),
    ])
}

fn has(errors: Vec<String>, why: &str) {
    assert!(
        errors.iter().any(|s| s.contains(why)),
        "expected {why}: {errors:?}"
    );
}

#[test]
fn the_default_library_denies_all_binary_sources_even_with_discovery_disabled() {
    let lib = "package.name='demo-core'\npackage.autobins=false\nfeatures.cabi=[]";
    let manifest = format!("{lib}\n{BIN}");
    let mut files = vec![(MANIFEST, lib), (LIB, "")];
    assert!(inspect(&files).is_empty());
    for path in [MAIN, "sdk/src/bin/other.rs", "sdk/src/bin/demo/main.rs"] {
        files.push((path, ""));
        has(inspect(&files), "default SDK library");
        assert!(inspect_with_policy(&files, false).is_empty());
        files.pop();
    }
    for product in ["", "[packaging]\nnative_cli=false"] {
        has(
            inspect(&[(PRODUCT, product), (MANIFEST, &manifest)]),
            "default SDK library",
        );
    }
    // The separately owned host package may still have a binary.
    assert!(
        inspect(&[
            ("sdk/host/Cargo.toml", "package.name='demo-host'"),
            ("sdk/host/src/main.rs", "")
        ])
        .is_empty()
    );
}

#[test]
fn native_layout_accepts_both_product_locations_and_cargo_table_encodings() {
    for path in [PRODUCT, LEGACY] {
        for bin in [BIN, "bin=[{name='my-app-cli',path='src/main.rs'}]"] {
            for lib in ["", "lib.name='my_app_sdk'\nlib.crate-type=['rlib']"] {
                let manifest = format!("{ROOT}\n{lib}\n{bin}");
                let errors =
                    inspect(&[(path, NATIVE), (MANIFEST, &manifest), (LIB, ""), (MAIN, "")]);
                assert!(errors.is_empty(), "{manifest}: {errors:?}");
            }
        }
    }
}

#[test]
fn invalid_product_packaging_cannot_enable_the_profile() {
    let manifest = format!("{ROOT}\n{BIN}");
    for product in [
        "packaging=true",
        "[packaging]",
        "packaging.native_cli='true'",
        "packaging.native_cli=true\npackaging.bypass=true",
        "packaging.native=true",
        "[packaging",
    ] {
        has(
            inspect(&[
                (PRODUCT, product),
                (MANIFEST, &manifest),
                (LIB, ""),
                (MAIN, ""),
            ]),
            PRODUCT,
        );
    }
}

#[test]
fn native_layout_checks_both_sources_and_disallows_additional_targets() {
    let manifest = format!("{ROOT}\n{BIN}");
    for (present, missing) in [(LIB, "src/main.rs"), (MAIN, "src/lib.rs")] {
        has(
            inspect(&[(PRODUCT, NATIVE), (MANIFEST, &manifest), (present, "")]),
            missing,
        );
    }
    has(
        inspect(&[
            (PRODUCT, NATIVE),
            (MANIFEST, &manifest),
            (LIB, ""),
            (MAIN, ""),
            ("sdk/src/bin/spare.rs", ""),
        ]),
        "src/bin/",
    );
    for (variant, reason) in [
        (manifest.replace("-sdk", "-core"), "{project}-sdk"),
        (manifest.replace("false", "true"), "autobins"),
        (manifest.replace("package.autobins=false", ""), "autobins"),
        (manifest.replace("main.rs", "other.rs"), "{project}-cli"),
        (manifest.replace("my-app-cli", "other-cli"), "{project}-cli"),
        (manifest.replace("lib.rs", "other.rs"), "src/lib.rs"),
        (format!("{manifest}\n{BIN}"), "{project}-cli"),
        (ROOT.into(), "{project}-cli"),
        (
            format!("{ROOT}\nbin=[{{name='my-app-cli',path='src/main.rs'}},{{}}]"),
            "{project}-cli",
        ),
    ] {
        has(native(&variant), reason);
    }
}

#[test]
fn the_cli_cannot_be_a_generator_or_binding_library() {
    for (field, reason) in [
        ("lib.crate-type=['rlib','cdylib']", "native SDK"),
        ("lib.crate_type=['staticlib']", "native SDK"),
        ("lib.proc-macro=true", "native SDK"),
        ("lib.name='other'", "native SDK"),
        ("lib.name=2", "string for Cargo name"),
        ("features.cabi=[]", "cabi"),
        ("features.cli=[]", "cli feature"),
        ("dependencies.cli.optional=true", "cli feature"),
        (
            "target.'cfg(unix)'.build-dependencies.cabi.optional=true",
            "cabi",
        ),
        (
            "dependencies.bridge={package='uniffi',version='1'}",
            "cannot link UniFFI",
        ),
        (
            "workspace.dependencies.bridge={package='uniffi',version='1'}\ndependencies.bridge.workspace=true",
            "cannot link UniFFI",
        ),
    ] {
        has(native(&format!("{ROOT}\n{field}\n{BIN}")), reason);
    }
    let explicit =
        "features.parser=['dep:cli']\ndependencies.cli={package='ui',version='1',optional=true}";
    let errors = native(&format!("{ROOT}\n{explicit}\n{BIN}"));
    assert!(
        !errors.iter().any(|s| s.contains("cli feature")),
        "{errors:?}"
    );
}

#[test]
fn packaging_errors_do_not_mask_dependency_violations() {
    let errors = native(&format!(
        "{ROOT}\ndependencies.external.path='../../outside'"
    ));
    assert!(
        errors.iter().any(|s| s.contains("{project}-cli")),
        "{errors:?}"
    );
    has(errors, "outside the repo");
}
