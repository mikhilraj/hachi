#[path = "support/inspection.rs"]
mod inspection;
use inspection::inspect;

#[test]
fn named_external_grants_are_local_to_their_sites_and_dependency_kinds() {
    for (name, owner, wrong) in [
        (
            "tokio",
            "backend/crates/shared/async/infrastructure",
            "backend/crates/shared/cache/infrastructure",
        ),
        (
            "uuid",
            "sdk/crates/shared/id/infrastructure",
            "sdk/crates/shared/hash/infrastructure",
        ),
        (
            "uniffi",
            "sdk/crates/books/presentation",
            "sdk/crates/shared/cabi/presentation",
        ),
        (
            "uniffi",
            "sdk/crates/shared/common/presentation",
            "backend/crates/books/presentation",
        ),
        ("uniffi", "sdk", "sdk/crates/books/domain"),
        ("cbindgen", "sdk/xtask", "backend/xtask"),
        (
            "serde",
            "contracts/crates/shared/serialization/infrastructure",
            "sdk/crates/shared/json/infrastructure",
        ),
        (
            "serde_json",
            "desktop/crates/shared/json/presentation",
            "backend/crates/shared/web/presentation",
        ),
        (
            "ts-rs",
            "contracts/crates/shared/serialization/presentation",
            "contracts/crates/shared/serialization/infrastructure",
        ),
        (
            "thiserror",
            "contracts/crates/shared/kernel/domain",
            "contracts/crates/shared/serialization/presentation",
        ),
        (
            "thiserror",
            "desktop/crates/shell/domain",
            "desktop/crates/shared/logging/domain",
        ),
        (
            "wasm-bindgen",
            "sdk/crates/shared/wasm/presentation",
            "sdk/crates/books/presentation",
        ),
        (
            "wasm-bindgen",
            "wasm/cdylib",
            "wasm/crates/books/presentation",
        ),
        (
            "axum",
            "backend/crates/shared/web/presentation",
            "backend/crates/shared/web/infrastructure",
        ),
        (
            "tauri",
            "desktop/src-tauri",
            "desktop/crates/shell/presentation",
        ),
        (
            "jni",
            "graphics/crates/android/presentation",
            "graphics/crates/webgpu/presentation",
        ),
        (
            "wasm-bindgen-futures",
            "graphics/crates/webgpu/infrastructure",
            "graphics/crates/vulkan/infrastructure",
        ),
    ] {
        let body = format!("[dependencies]\nalias={{package='{name}',version='1'}}");
        for (dir, ok) in [(owner, true), (wrong, false)] {
            let findings = inspect(&[(&format!("{dir}/Cargo.toml"), &body)]);
            assert_eq!(findings.is_empty(), ok, "{name} {dir}: {findings:?}");
        }
    }
    for (name, dir) in [
        ("cc", "sdk/crates/shared/native/infrastructure"),
        ("tauri-build", "desktop/src-tauri"),
    ] {
        let path = format!("{dir}/Cargo.toml");
        let body = format!("[build-dependencies]\n{name}='1'");
        assert!(inspect(&[(&path, &body)]).is_empty());
        assert!(!inspect(&[(&path, &body.replace("build-", ""))]).is_empty());
    }
    let pin = "[workspace.dependencies]\nffi={package='uniffi',version='1'}";
    for request in [
        "ffi={workspace=true,features=['cli']}",
        "ffi.workspace=true\n[features]\ntool=['ffi?/cli']",
    ] {
        let body = format!("[dependencies]\n{request}");
        for (dir, ok) in [
            ("sdk/xtask", true),
            ("sdk/crates/books/presentation", false),
        ] {
            let issues = inspect(&[
                ("sdk/Cargo.toml", pin),
                (&format!("{dir}/Cargo.toml"), &body),
            ]);
            assert_eq!(issues.is_empty(), ok, "{dir}: {request}: {issues:?}");
        }
    }
}

#[test]
fn version_only_external_crate_cannot_hide_behind_a_local_package_of_the_same_name() {
    let findings = inspect(&[
        (
            "backend/crates/shared/types/domain/Cargo.toml",
            "[package]\nname='serde'",
        ),
        (
            "backend/crates/books/domain/Cargo.toml",
            "[dependencies]\nwire={package='serde',version='1'}",
        ),
    ]);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(findings[0].contains("external crate 'serde'"));
}

#[test]
fn desktop_runtime_platform_and_logging_crates_have_fixed_owners() {
    for (name, owner) in [
        ("tokio", "tauri"),
        ("windows", "platform"),
        ("zbus", "platform"),
        ("keyring", "platform"),
        ("zeroize", "platform"),
        ("getrandom", "platform"),
        ("tracing", "logging"),
        ("tracing-subscriber", "logging"),
        ("tracing-appender", "logging"),
    ] {
        let root = format!("[workspace.dependencies]\nalias={{package='{name}',version='1'}}");
        for capability in [owner, "json"] {
            let path = format!("desktop/crates/shared/{capability}/infrastructure/Cargo.toml");
            let files = [
                ("desktop/Cargo.toml", root.as_str()),
                (path.as_str(), "[dependencies]\nalias.workspace=true"),
            ];
            assert!(inspection::inspect_with_policy(&files, false).is_empty());
            let findings = inspect(&files);
            assert_eq!(
                findings.is_empty(),
                capability == owner,
                "{name} {path}: {findings:?}"
            );
            if capability != owner {
                assert!(findings[0].contains(&format!("external crate '{name}'")));
            }
        }
    }
}
