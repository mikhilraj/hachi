use super::check;

#[test]
fn graphics_abi_lexer_corpus() {
    const CASES: &str = include_str!("../../../../../../scripts/tests/boundary_lexer.cases");
    let mut group = "";
    let mut checked = 0;
    for (index, line) in CASES.lines().enumerate() {
        if line.starts_with('[') && line.ends_with(']') {
            group = line;
            continue;
        }
        if line.is_empty() || line.starts_with("# ") {
            continue;
        }
        let file = match group {
            "[vk-debug-local]" | "[vk-debug-reject]" => {
                "graphics/crates/vulkan/infrastructure/src/vk/debug.rs"
            }
            "[graphics-extern-reject]" => "graphics/crates/vulkan/infrastructure/src/debug.rs",
            _ => continue,
        };
        let results = check(file, &line.replace("\\n", "\n"));
        assert_eq!(
            results.is_empty(),
            group == "[vk-debug-local]",
            "boundary_lexer.cases:{}: {line} {results:?}",
            index + 1
        );
        checked += 1;
    }
    assert!(checked >= 50);
}

#[test]
fn only_one_explicit_export_and_only_its_own_attributes() {
    let jni = "graphics/android-cdylib/src/jni_onload.rs";
    let export = "#[unsafe(no_mangle)] pub unsafe extern \"system\" fn JNI_OnLoad() {}";
    assert!(check(jni, export).is_empty());
    assert_eq!(check(jni, &format!("{export}\n{export}"))[0].line, 2);
    assert!(check("sdk/src/lib.rs",r#"#[unsafe(export_name="other")] pub fn another() {} pub type Hook = unsafe extern "C" fn();"#).is_empty());
    let src = r##"macro_rules! ffi { () => { unsafe extern r#"C"# { fn imported(); } } }"##;
    assert!(
        check("sdk/src/lib.rs", src)[0]
            .message
            .contains("extern_c_imports")
    );
    assert!(check("sdk/crates/shared/native/infrastructure/src/lib.rs", src).is_empty());
    assert!(check("desktop/crates/shell/infrastructure/src/core/api.rs", src).is_empty());
}
