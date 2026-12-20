use super::*;
use crate::inspect::{CONTRACTS, LEGACY, artifact_mode};

fn owner(path: &str) -> Option<&'static str> {
    match path.split('/').next()? {
        "c" => Some("c-lib"),
        "backend" => Some("rust-backend"),
        "sdk" => Some("rust-sdk"),
        "cpp-sdk" => Some("cpp-sdk"),
        "cpp-runtime" => Some("cpp-runtime"),
        "c-backend" => Some("c-backend"),
        "c-sdk" => Some("c-sdk"),
        "c-runtime" => Some("c-runtime"),
        "cpp-backend" => Some("cpp-backend"),
        _ => None,
    }
}

fn scan<'a>(files: &[(&'a str, &'a str)]) -> Vec<(&'a str, Finding)> {
    let tracked = files.iter().map(|(path, _)| path.to_string()).collect();
    let docs = files
        .iter()
        .map(|(p, s)| (p.to_string(), s.to_string()))
        .collect();
    check(
        files.iter().copied(),
        artifact_mode(&tracked, &docs).unwrap(),
        &tracked,
        "/repo",
        owner,
        |_, _| false,
    )
}

#[test]
fn layer_and_peer_edges_match_literal_links() {
    for target in [
        "cpp-sdk",
        "cpp-backend",
        "cpp-runtime",
        "c-sdk",
        "c-backend",
        "c-runtime",
    ] {
        let file = format!("{target}/modules/books/application/reader.h");
        let links = format!("{target}/CMakeLists.txt");
        let results = scan(&[
            (
                &file,
                "#include \"../domain/book.h\"\n#include \"../../loans/domain/loan.h\"",
            ),
            (
                &links,
                r#"
                target_link_libraries(books_application PRIVATE shared_core_domain books_domain)
                target_link_libraries(books_application PRIVATE "loans_domain")
                #[=[ target_link_libraries(books_application PRIVATE books_infrastructure) ]=]
                message("target_link_libraries(books_domain PRIVATE books_application)")"#,
            ),
        ]);
        assert_eq!(results.len(), 2, "{target} {results:?}");
        assert!(
            results
                .iter()
                .all(|(_, f)| f.message.contains("books -> loans"))
        );
        let shared = format!("{target}/modules/shared/core/application/reader.h");
        let errors = scan(&[(&shared, "#include <modules/books/domain/a.h>")]);
        assert_eq!(errors.len(), 1, "{target} {errors:?}");
    }
}

#[test]
fn physical_resolution_and_portability() {
    let results = scan(&[
        (
            "cpp-runtime/modules/orders/presentation/src/run.cpp",
            "#include <demo/shared/books/domain/item.hpp>\n#include \"demo/shared/books/domain/item.hpp\"",
        ),
        (
            "cpp-runtime/modules/orders/presentation/src/demo/shared/books/domain/item.hpp",
            "",
        ),
        (
            "cpp-runtime/modules/shared/books/domain/include/demo/shared/books/domain/item.hpp",
            "",
        ),
        (
            "c-runtime/modules/books/application/time.h",
            "#include <time.h>",
        ),
        (
            "c-backend/modules/shared/web/presentation/http.h",
            "#include <h2o.h>",
        ),
        (
            "cpp-sdk/modules/shared/core/application/parse.hh",
            "#include <simdjson.h>",
        ),
    ]);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(
        results
            .iter()
            .any(|(_, f)| f.message.contains("presentation -> domain") && f.line == 1)
    );
    assert!(
        results
            .iter()
            .any(|(_, f)| f.message.contains("external or I/O"))
    );
    assert!(
        results
            .iter()
            .any(|(_, f)| f.message.contains("host OS/runtime"))
    );
}

#[test]
fn c_lib_features_and_abi() {
    let results = scan(&[
        (
            "c/src/books/demo_native_books_state.c",
            r#"#include "../common/demo_native_checked.h"
#include "../loans/demo_native_loans.h"
#include <demo_core.h>
#include "books/demo_native_books.h""#,
        ),
        (
            "c/src/common/demo_native_checked.h",
            "#include \"demo_native_compiler.h\"",
        ),
        ("c/examples/main.c", "#include <demo_core.h>"),
    ]);
    assert_eq!(results.len(), 2, "{results:?}");
    assert_eq!(results[0].1.line, 2);
    assert_eq!(results[1].1.line, 3);
}

#[test]
fn directives_ignore_inert_bytes_and_respect_local_quote_shadow() {
    let source = r####"/* #include "backend/header.h" */
auto txt = R"a"b(
#include <backend/a.h>
)a"b";
#include "backend/header.h"
#include /* heading */ <backend//other.h>
#include <sdk/include/a.h>
#include \
  <backend/src.h>
"####;
    let results = scan(&[
        ("c/tests/check.cpp", source),
        ("c/tests/backend/header.h", ""),
    ]);
    assert_eq!(
        results.iter().map(|(_, f)| f.line).collect::<Vec<_>>(),
        [6, 7, 8]
    );
    assert!(results[1].1.message.contains("artefact-only"));
    let results = scan(&[("c/tests/check.c", "\u{feff}#incl\0ude <backend/crates/a.h>")]);
    assert_eq!(results.len(), 1);
}

#[test]
fn canonical_paths_and_artifact_mode() {
    for control in [CONTRACTS, LEGACY, "contracts.lock.json"] {
        let results = scan(&[
            (control, "mode = 'artifact'"),
            (
                "c/tests/check.c",
                "#include <sys/stat.h>\n#include <../../../outside/a.h>\n#include </repo/backend/include/a.h>",
            ),
        ]);
        assert_eq!(results.len(), 2, "{results:?}");
        assert!(results[0].1.message.contains("outside the repository"));
        assert!(results[1].1.message.contains("c-lib -> rust-backend"));
    }
}
