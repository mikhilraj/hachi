#[path = "support/inspection.rs"]
mod inspection;
use inspection::inspect;

#[test]
fn native_and_goose_validate_feature_and_shared_layer_slots_before_reading_imports() {
    for family in ["backend", "runtime", "sdk"] {
        let (surface, wrong) = if family == "sdk" {
            ("api", "presentation")
        } else {
            ("presentation", "api")
        };
        for (language, ext) in [("c", "h"), ("cpp", "hpp"), ("goose", "goose")] {
            for owner in ["books", "shared/books"] {
                let base = format!("{language}-{family}/modules/{owner}");
                let good = format!("{base}/{surface}/nested/domain/item.{ext}");
                assert!(inspect(&[(&good, "")]).is_empty(), "{good}");
                let import = if language == "goose" {
                    format!(
                        "import modules.{}.infrastructure.handle;",
                        owner.replace('/', ".")
                    )
                } else {
                    format!(r#"#include "../infrastructure/handle.{ext}""#)
                };
                for layer in ["logic", wrong] {
                    let bad = format!("{base}/{layer}/item.{ext}");
                    let findings = inspect(&[(&bad, &import)]);
                    assert!(
                        findings
                            .iter()
                            .any(|s| s.starts_with(&bad) && s.contains("module layer")),
                        "{bad}: {findings:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn script_layers_include_the_sdk_surface_and_worker_entry_points() {
    for (root, surface, wrong) in [
        ("ts-sdk/src/modules/books", "api", "presentation"),
        ("ts-sdk/src/shared/core", "api", "presentation"),
        ("wasm/worker/src", "presentation", "api"),
    ] {
        let good = format!("{root}/{surface}/index.ts");
        assert!(inspect(&[(&good, "")]).is_empty(), "{good}");
        for layer in ["logic", wrong] {
            let bad = format!("{root}/{layer}/index.ts");
            let findings = inspect(&[(&bad, "import '../infrastructure/index.js'")]);
            assert!(
                findings.iter().any(|s| s.contains("module layer")),
                "{bad}: {findings:?}"
            );
        }
    }
    let controls = [
        "ts-sdk/src/kernel/ids.ts",
        "ts-sdk/src/index.ts",
        "wasm/worker/src/index.ts",
        "wasm/worker/src/composition/runtime.ts",
        "c-backend/modules/books/CMakeLists.txt",
        "cpp-sdk/modules/books/README.md",
        "goose-sdk/modules/books/build/ignored.goose",
        "goose-sdk/out/generated.goose",
        "goose-backend/main.build",
        "goose-runtime/tests/example.goose",
        "cpp-sdk/examples/demo.cpp",
        "c-sdk/include/demo/api.h",
        "ts-sdk/tests/fixtures/module.ts",
    ];
    let findings = inspect(&controls.map(|path| (path, "")));
    assert!(findings.is_empty(), "{findings:?}");
    for path in [
        "c-sdk/modules/books/item.h",
        "cpp-sdk/modules/shared/books/file.hpp",
        "goose-sdk/modules/books/logic/native.build",
        "ts-sdk/src/shared/books/index.ts",
    ] {
        assert!(
            inspect(&[(path, "")])
                .iter()
                .any(|s| s.contains("module layer")),
            "{path}"
        );
    }
}

#[test]
fn cargo_manifests_need_a_layer_or_a_registered_root() {
    for root in [
        "backend",
        "sdk",
        "runtime",
        "wasm",
        "contracts",
        "desktop",
        "graphics",
    ] {
        for slot in ["src/books", "custom/crates/books/domain", "lib"] {
            let path = format!("{root}/{slot}/Cargo.toml");
            assert!(
                inspect(&[(&path, "")])
                    .iter()
                    .any(|m| m.contains("outside")),
                "{path}"
            );
        }
        for slot in ["", "xtask/"] {
            let path = format!("{root}/{slot}Cargo.toml");
            assert!(inspect(&[(&path, "")]).is_empty(), "{path}");
        }
    }
    let legal = [
        "sdk/host/Cargo.toml",
        "sdk/host/crates/adapters/infrastructure/Cargo.toml",
        "sdk/fuzz/Cargo.toml",
        "desktop/tests/Cargo.toml",
        "desktop/src-tauri/Cargo.toml",
        "graphics/android-cdylib/Cargo.toml",
        "graphics/webgpu-cdylib/Cargo.toml",
        "wasm/cdylib/Cargo.toml",
    ];
    assert!(inspect(&legal.map(|path| (path, ""))).is_empty());
}

#[test]
fn production_dependencies_use_the_resolved_owner_in_all_cargo_tables() {
    for root in ["backend", "sdk", "runtime", "wasm"] {
        let workspace = format!("{root}/Cargo.toml");
        let versions = "[workspace.dependencies]\nwire={package='serde',version='1'}\nerr={package='thiserror',version='2'}";
        for layer in ["domain", "application", "infrastructure", "presentation"] {
            let path = format!("{root}/crates/books/{layer}/Cargo.toml");
            let legal =
                "[dependencies]\nerr.workspace=true\n[dev-dependencies]\nwire.workspace=true";
            assert!(
                inspect(&[(&workspace, versions), (&path, legal)]).is_empty(),
                "{path}"
            );
            for section in [
                "dependencies",
                "build-dependencies",
                "target.'cfg(unix)'.dependencies",
                "target.'cfg(windows)'.build_dependencies",
            ] {
                let source = format!(
                    "[{section}]\nwire.workspace=true\ndb={{package='tokio',version='1',optional=true}}"
                );
                let findings = inspect(&[(&workspace, versions), (&path, &source)]);
                assert_eq!(findings.len(), 2, "{path}: {source}: {findings:?}");
                for (line, name) in [(2, "serde"), (3, "tokio")] {
                    assert!(
                        findings
                            .iter()
                            .any(|f| f.starts_with(&format!("{path}:{line}:")) && f.contains(name)),
                        "{findings:?}"
                    );
                }
            }
        }
    }
    for dep in [
        "serde='1'",
        "tokio='1'",
        "shared-other-domain='1'",
        "unknown.workspace=true",
    ] {
        let manifest = format!("[dependencies]\n{dep}");
        assert!(
            !inspect(&[("backend/crates/books/domain/Cargo.toml", &manifest)]).is_empty(),
            "{dep}"
        );
    }
}

#[test]
fn shared_adapters_have_one_physical_owner_per_workspace() {
    let hash = "sdk/crates/shared/hash/infrastructure/Cargo.toml";
    let host = "sdk/host/Cargo.toml";
    let pin = "[workspace.dependencies]\ndigest={package='sha2',version='1'}";
    let inherited = "[package]\nworkspace='../../../../host'\n[dependencies]\ndigest.workspace=true\n[target.'cfg(unix)'.dependencies]\nsha2='1'";
    let backend = "backend/crates/shared/crypto/infrastructure/Cargo.toml";
    let second = "sdk/crates/shared/other/infrastructure/Cargo.toml";
    let alias = "[build-dependencies]\nsecond={package='sha2',version='1'}";
    assert!(inspect(&[(host, pin), (hash, inherited), (backend, alias)]).is_empty());
    let issues = inspect(&[(host, pin), (hash, inherited), (second, alias)]);
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert!(issues[0].contains("already owned") && issues[0].contains("sha2"));
}

#[test]
fn c_lib_verification_respects_private_feature_headers() {
    for (file, valid, invalid) in [
        (
            "c/tests/audio/test_decode.c",
            "audio/demo_native_audio_internal.h",
            "audio/demo_native_audio_constants.h",
        ),
        (
            "c/fuzz/audio/fuzz_decode.c",
            "audio/demo_native_audio.h",
            "audio/demo_native_audio_internal.h",
        ),
        (
            "c/fuzz/audio/fuzz_decode.c",
            "common/demo_native_checked.h",
            "audio/demo_native_audio_decode.c",
        ),
        (
            "c/src/audio/demo_native_audio.h",
            "common/demo_native_checked.h",
            "audio/demo_native_audio_internal.h",
        ),
        (
            "c/src/audio/demo_native_audio.h",
            "common/demo_native_checked.h",
            "audio/demo_native_audio_constants.h",
        ),
        (
            "c/src/audio/demo_native_audio_internal.h",
            "audio/demo_native_audio_constants.h",
            "audio/demo_native_audio.h",
        ),
    ] {
        let source = format!("#include \"{valid}\"\n#include \"{invalid}\"");
        let files = [
            (file, source.as_str()),
            ("c/src/audio/demo_native_audio_decode.c", ""),
        ];
        assert!(inspection::inspect_with_policy(&files, false).is_empty());
        let errors = inspect(&files);
        assert_eq!(errors.len(), 1, "{file}: {errors:?}");
        assert!(errors[0].starts_with(&format!("{file}:2:")) && errors[0].contains(invalid));
    }
    let constants = [(
        "c/src/audio/demo_native_audio_constants.h",
        "#include \"common/demo_native_checked.h\"",
    )];
    assert!(inspection::inspect_with_policy(&constants, false).is_empty());
    assert_eq!(inspect(&constants).len(), 1);
    let abi = [(
        "c/tests/abi/test_decode.c",
        "#include \"abi/demo_native_abi_internal.h\"",
    )];
    for current in [true, false] {
        assert_eq!(inspection::inspect_with_policy(&abi, current).len(), 1);
    }
}
