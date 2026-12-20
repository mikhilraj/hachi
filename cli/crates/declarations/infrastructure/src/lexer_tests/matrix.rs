//! DeclarationLexerTests shared with BoundaryLexerTests. The input groups
//! also feed the repository reader, which checks the import itself.
use super::*;

const NAME: &str = "UndeclaredBogusType";
const IMPORT: &str = r#"import("../../../../backend/src")"#;
const REGEX: &str = r#"import("..\/..\/..\/..\/backend\/src")"#;

fn check(text: &str, context: &str) {
    let uses = sites(snippet("typescript", text), Sources::new());
    assert!(!uses.iter().any(|(n, _, _)| n == "FakeRegexType"), "{text}");
    if !context.is_empty() {
        let name = if text.contains(NAME) {
            NAME
        } else {
            "RealType"
        };
        let line = text[..text.find(name).unwrap()].matches('\n').count();
        assert!(
            uses.contains(&(name.into(), line, context.into())),
            "{text}: {uses:?}"
        );
    }
}
#[test]
fn division_casts_and_regex_literals() {
    let mut group = "";
    let mut count = 0;
    for line in include_str!("../../../../../../scripts/tests/boundary_lexer.cases").lines() {
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            group = section;
            continue;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let src = line.replace(r"\n", "\n");
        match group {
            // test_check_19_after_assertions_bindings_and_for_headers
            "import-prefix" | "js-import-prefix" => {
                let sep = if src.ends_with(';') { " " } else { "\n" };
                check(&format!("{src}{sep}const y: {NAME} = 1"), "type");
                if src.contains("/ 2;") {
                    check(
                        &src.replace("/ 2;", "/ UndeclaredBogusType.size() / 2;"),
                        "receiver",
                    );
                    count += 1;
                }
            }
            // test_check_19_at_runtime_import_sites
            "ts-source" => check(&src.replace(IMPORT, "1 as UndeclaredBogusType"), "cast"),
            // test_check_19_hides_receivers_in_typescript_regexes and
            // test_typescript_regex_masks_fake_declarations_only
            "ts-local" => {
                assert!(src.contains(REGEX));
                check(&src.replace(REGEX, "FakeRegexType.size()"), "");
                let mut example = src.replace(REGEX, "const z: FakeRegexType = 1");
                example.push_str("\nconst y: RealType = 1;");
                check(&example, "type");
                count += 1;
            }
            _ => continue,
        }
        count += 1;
    }
    assert_eq!(count, 1357);
}
