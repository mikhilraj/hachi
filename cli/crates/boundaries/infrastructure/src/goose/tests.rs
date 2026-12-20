use super::*;

#[test]
fn shared_imports_and_composition_roots() {
    for target in ["goose-sdk", "goose-runtime", "goose-backend"] {
        let path = format!("{target}/modules/shared/core/application/run.goose");
        let entry = if target == "goose-sdk" { "sdk" } else { "main" };
        let root = format!("{target}/{entry}.goose");
        let text = format!(
            r#"import modules.shared.types.domain.id;
import modules.books.domain.id;
import .{entry};
import {entry};
/* /* nested */ import modules.shared.core.infrastructure.bad; */
let docs = """import modules.books.domain.id;""";"#
        );
        let results = check([(&path[..], &text[..]), (&root, "")]);
        assert_eq!(
            results.iter().map(|(_, f)| f.line).collect::<Vec<_>>(),
            [2, 4]
        );
    }
}

#[test]
fn all_layers_are_read_from_their_declared_slot() {
    let results = check([
        (
            "goose-sdk/modules/books/api/get.goose",
            "import modules.books.application.domain.dto;\nimport\n modules.books./*inner*/domain.kernel.id;",
        ),
        (
            "goose-sdk/modules/books/application/read.goose",
            "import modules.books.domain.id; import modules.loans.domain.id;",
        ),
        (
            "goose-sdk/kernel/identity.goose",
            "import modules.shared.core.domain.id;",
        ),
        (
            "goose-runtime/modules/books/presentation/view.goose",
            "import modules.books.application.query; import modules.books.domain.model;",
        ),
    ]);
    assert_eq!(results.len(), 4, "{results:?}");
    assert!(
        results
            .iter()
            .any(|(_, f)| f.line == 2 && f.message.contains("api -> domain"))
    );
}

#[test]
fn binds_the_exported_symbol_and_library() {
    let results = check([
        (
            "goose-sdk/modules/books/infrastructure/client.goose",
            r#"extern fn curl_alias() = "local";
extern fn client() = "\x63url_version";
extern "libsqlite3.so.0" { fn sqlite3_open(); fn sqlite3_close(); }
extern fn encode() = """
    yyjson_write
    """;"#,
        ),
        (
            "goose-runtime/modules/shared/storage/infrastructure/driver.build",
            r#"c_libs = ["sqlite3"]; dylibs_macos = ["wire=libuv.dylib"];"#,
        ),
        ("goose-sdk/sdk.build", r#"c_libs = ["curl"];"#),
    ]);
    assert_eq!(results.len(), 4, "{results:?}");
    assert_eq!(
        results.iter().map(|(_, f)| f.line).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
}

#[test]
fn pure_layers_reject_ffi_and_program_wide_os_calls() {
    let mut files = vec![
        (
            "goose-runtime/modules/shared/gateway/infrastructure/bridge.goose",
            "import os;",
        ),
        (
            "goose-runtime/modules/books/domain/item.goose",
            "fn time_ns() {}\nread_file(path); obj.time_ns();\nhardware_threads();",
        ),
        ("goose-sdk/kernel/key.goose", "extern fn service();"),
        ("goose-sdk/kernel/key.build", ""),
    ];
    assert_eq!(check(files.clone()).len(), 4);
    files.push(("goose-runtime/os.goose", ""));
    assert_eq!(check(files).len(), 3);
}
