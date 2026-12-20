//! Exercise public reports from immutable, in-memory stack snapshots. No interpreter,
//! repository checkout or generated product is needed for these fixtures.
use declarations_infrastructure::{Input, Report, prepare, scan};
use shared_serialization_infrastructure::toml_edit::ImDocument;
use std::collections::BTreeMap;

const ALLOW: &str = "scripts/declarations_allow.toml";
const EDGES: &str = "_cross_target/design-rules/dependencies.toml";
const INVENTORY: &str = "examples/library/product/contracts/contract-inventory.toml";

fn inspect(language: &str, targets: &[&str], sources: &[(&str, &str)]) -> Report {
    let registry = targets
        .iter()
        .map(|t| format!("[targets.{t}]\nstatus = \"active\"\nlanguages = [\"{language}\"]\n"))
        .collect::<String>();
    let mut files = BTreeMap::from([
        (
            "_cross_target/folder-structures/repo.toml",
            registry.as_str(),
        ),
        (ALLOW, ""),
    ]);
    files.extend(sources.iter().copied());
    let docs = files
        .iter()
        .filter_map(|(&k, &v)| ImDocument::parse(v.to_owned()).ok().map(|d| (k, d)))
        .collect::<BTreeMap<_, _>>();
    let targets = targets.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    scan(
        &Input {
            files,
            toml: docs.iter().map(|(&k, v)| (k, v)).collect(),
            targets: &targets,
        },
        true,
    )
}

fn example(lang: &str, code: &str) -> Report {
    let path = format!("source/code-structures/{lang}/sample.toml");
    inspect(
        lang,
        &["source"],
        &[(&path, &format!("example = '''\n{code}\n'''"))],
    )
}

#[test]
fn all_languages_check_syntactic_type_positions() {
    for (lang, code) in [
        ("c", "struct Box { Missing value; };"),
        (
            "cpp",
            "struct Box { std::vector<std::optional<Missing>> value; };",
        ),
        ("goose", "fn make() -> Missing {}"),
        ("rust", "struct Box { value: Option<Missing> }"),
        ("kotlin", "fun show(item: Missing) {}"),
        ("swift", "func show(_ item: Missing) {}"),
        ("typescript", "interface Box { read?(): Missing; }"),
        ("python", "value: 'Missing'"),
    ] {
        let report = example(lang, code);
        assert_eq!(report.failures.len(), 1, "{lang} {:?}", report.failures);
        assert!(
            report.failures[0].contains(":2: K1 undeclared type `Missing`"),
            "{lang} {:?}",
            report.failures
        );
    }
}

#[test]
fn quoted_annotations_preserve_physical_lines_and_deferred_scope() {
    let report = example(
        "python",
        r#"field: """tuple[\
    FirstMissing,
    SecondMissing]"""
def build() -> 'Record':
    return Record()
class Record:
    pass"#,
    );
    assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
    assert!(report.failures[0].contains(":3: K1 undeclared type `FirstMissing`"));
    assert!(report.failures[1].contains(":4: K1 undeclared type `SecondMissing`"));
}

#[test]
fn swift_private_nested_type_does_not_shadow_allow_list() {
    for modifier in ["private", "fileprivate"] {
        let sdk = format!(
            "example = '''\nclass Owner {{\n {modifier} struct State {{ let value: Int }}\n func make() -> State {{ State(value: 1) }}\n}}\n'''"
        );
        let report = inspect(
            "swift",
            &["sdk", "app"],
            &[
                (EDGES, "[dependency_flow.edges]\napp = [\"sdk\"]"),
                (
                    ALLOW,
                    "[target.app.swiftui]\nreason = \"property wrappers\"\nnames = [\"State\"]",
                ),
                ("sdk/code-structures/swift/owner.toml", &sdk),
                (
                    "app/code-structures/swift/client.toml",
                    "example = '''\nlet local = State(initialValue: 0)\nfunc read(_ item: Owner.State) { _ = item.wrappedValue }\n'''",
                ),
            ],
        );
        assert_eq!(
            report.failures,
            ["app/code-structures/swift/client.toml:3: K1 undeclared type `Owner.State` (type)"]
        );
        assert!(
            report
                .notes
                .iter()
                .any(|s| s.contains("app State/swift <- allow target.app.swiftui"))
        );
        assert!(
            report
                .notes
                .iter()
                .any(|s| s.contains("sdk State/swift <- template"))
        );
    }
}

#[test]
fn kotlin_inherited_methods_and_properties_are_distinct() {
    let report = example(
        "kotlin",
        "interface Reader { val size: Int; fun read() }\ninterface Child : Reader\nclass Bad : Child { fun size() {}; val read: Int = 0 }",
    );
    assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
    assert!(report.failures[0].ends_with("does not implement method `read`"));
    assert!(report.failures[1].ends_with("does not implement property `size`"));
}

#[test]
fn kotlin_constructor_property_belongs_to_its_class() {
    let report = example(
        "kotlin",
        "class Record(val code: Int)\nclass Holder @Inject constructor(private val rec: Record) { fun run() { rec.missing } }\nval rec = Record(wrong = 1)",
    );
    assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
    assert!(report.failures[0].contains(":3: K3 rec.missing (Record)"));
    assert!(report.failures[1].contains(":4: K3 Record(wrong:)"));
}

#[test]
fn excerpts_exempt_only_conformance() {
    let report = example(
        "swift",
        "// excerpt\nprotocol Reader { func read() }\nstruct Record: Reader { let code: Int }\nlet item: Record = Record(wrong: 0)\nitem.absent",
    );
    assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
    assert!(report.failures[0].contains(":5: K3 Record(wrong:)"));
    assert!(report.failures[1].contains(":6: K3 item.absent (Record)"));
}

#[test]
fn typescript_reexports_preserve_namespace_and_callable_evidence() {
    let report = inspect(
        "typescript",
        &["source"],
        &[
            (
                "source/code-structures/typescript/api.toml",
                "example = 'export interface Reader { read(): void; } export function run() {}'",
            ),
            (
                "source/code-structures/typescript/barrel.toml",
                r#"example = 'import * as Lib from "./api"; export { Lib as Api };'"#,
            ),
            (
                "source/code-structures/typescript/client.toml",
                r#"example = """
import { Api } from "./barrel";
class Good implements Api.Reader { read = Api.run; }
class Bad implements Api.Reader { read = 1; }
let missing: Api.Hidden;
""""#,
            ),
        ],
    );
    assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
    assert!(report.failures[0].contains(":5: K1 undeclared type `Api.Hidden`"));
    assert!(
        report.failures[1]
            .contains(":4: K2 Bad conforms to Reader does not implement method `read`")
    );
}

#[test]
fn typescript_static_ancestry_and_rest_are_value_sensitive() {
    let report = example(
        "typescript",
        "class Parent { static run() {} read() {} }\nconst registry = { Base: Parent };\nconst { ...rest } = Parent;\ninterface Reader { read(): void; }\nclass Good extends registry.Base implements Reader {}\nclass Bad implements Reader { read = rest.run; }",
    );
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert!(
        report.failures[0]
            .contains(":7: K2 Bad conforms to Reader does not implement method `read`")
    );
}

#[test]
fn worked_inventory_is_target_local_and_data_is_credited() {
    let report = inspect(
        "rust",
        &["rust-sdk", "desktop"],
        &[
            (EDGES, "[dependency_flow.edges]\ndesktop = [\"rust-sdk\"]"),
            (
                INVENTORY,
                "[holds]\nkernel_ids = [\"ReaderId\"]\n[examples.rust]\nrust-sdk = 'pub struct LocalRecord { key: ReaderId }'",
            ),
            (
                "desktop/code-structures/rust/a.toml",
                "example = 'fn receive(input: Option<LocalRecord>) {}'",
            ),
            (
                "rust-sdk/code-structures/rust/a.toml",
                "example = 'fn receive(input: Option<LocalRecord>) {}'",
            ),
        ],
    );
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert!(report.failures[0].starts_with("desktop/"));
    assert!(
        report
            .notes
            .iter()
            .any(|s| s.contains("rust-sdk ReaderId/rust <- data "))
    );
}

#[test]
fn skip_wrong_examples_and_count_placeholders_in_fences() {
    let report = inspect(
        "rust",
        &["source"],
        &[(
            "source/design-rules/examples.toml",
            "[examples.wrong]\ncode = 'fn f(x: Bogus) {}'\n[examples.good]\ncode = '''\n```rust\nfn f(x: {Project}Model, y: Missing) {}\n```\n'''",
        )],
    );
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert!(report.failures[0].contains(":6: K1 undeclared type `Missing`"));
    assert!(
        report
            .notes
            .iter()
            .any(|n| n.contains("1 placeholder token expanded"))
    );
}

#[test]
fn malformed_documents_return_diagnostics() {
    let report = inspect(
        "rust",
        &["source"],
        &[
            (ALLOW, "["),
            ("source/design-rules/incomplete.toml", "example = ["),
        ],
    );
    assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
    assert!(
        report
            .failures
            .iter()
            .any(|s| s.contains("cannot read or decode"))
    );
    assert!(
        report
            .failures
            .iter()
            .any(|s| s.contains("does not parse as TOML"))
    );
}

#[test]
fn prepared_scan_outlives_the_source_documents() {
    let ready = {
        let registry = "_cross_target/folder-structures/repo.toml";
        let path = "source/code-structures/python/sample.toml";
        let example = format!(
            "example = '''\n{}value: 'Missing'\n'''",
            "# 🦀\n".repeat(1024)
        );
        let files = BTreeMap::from([
            (
                registry,
                "[targets.source]\nstatus='active'\nlanguages=['python']",
            ),
            (ALLOW, ""),
            (path, example.as_str()),
        ]);
        let doc = ImDocument::parse(example.clone()).unwrap();
        let registry_doc = ImDocument::parse(files[registry].to_string()).unwrap();
        let allow = ImDocument::parse(String::new()).unwrap();
        prepare(&Input {
            files,
            toml: BTreeMap::from([(registry, &registry_doc), (path, &doc), (ALLOW, &allow)]),
            targets: &["source".into()],
        })
    };
    let report = ready.check(false);
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert!(
        report.failures[0].contains(":1026: K1 undeclared type `Missing`"),
        "{:?}",
        report.failures
    );
}

#[test]
fn repeated_python_helpers_leave_room_for_following_calls() {
    // Expanding this call tree would require millions of body visits. A
    // fresh collection can be reset repeatedly until its identity escapes.
    let mut code = String::from("def step0(): global items; items = []; items.append(1)\n");
    for level in 1..=24 {
        let prev = level - 1;
        code.push_str(&format!("def step{level}(): step{prev}(); step{prev}()\n"));
    }
    code.push_str("step24()\ndef install(): global Factory; Factory = int\ninstall()\nFactory()");
    let report = example("python", &code);
    assert!(report.failures.is_empty(), "{:?}", report.failures);
}

#[test]
fn deferred_iterators_resume_only_as_far_as_the_consumer() {
    for iterator in ["outer()", "(x for x in inner())"] {
        let code = format!(
            "def inner(): global Factory; yield 1; Factory = int; yield 2\n\
             def outer(): yield from inner()\n\
             stream = {iterator}\nnext(stream)\nFactory()\nnext(stream)\nFactory()"
        );
        let report = example("python", &code);
        assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
        assert!(
            report.failures[0].contains(":6: K1 undeclared type `Factory`"),
            "{:?}",
            report.failures
        );
    }
}

#[test]
fn python_collection_lengths_do_not_expand_large_sequences() {
    let code = "items = [1] * 0\n[(Empty := int) for _ in items]\nEmpty()\n\
                many = 1000000000 * [1]\n[(Present := int) for _ in many]\nPresent()";
    let report = example("python", code);
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert!(
        report.failures[0].contains("K1 undeclared type `Empty`"),
        "{:?}",
        report.failures
    );
}

// Source attribution and cross-file cases from DeclarationLexerTests and
// DeclarationVisibilityTests in scripts/tests/test_declaration_lexer.py.
#[test]
fn check_19_accepts_ecmascript_numeric_globals() {
    const REGISTRY: &str = "_cross_target/folder-structures/repo.toml";
    let registry = include_str!("../../../../../_cross_target/folder-structures/repo.toml");
    let doc = ImDocument::parse(registry.to_owned()).unwrap();
    let active = doc["targets"]
        .as_table()
        .unwrap()
        .iter()
        .filter_map(|(name, row)| (row["status"].as_str() == Some("active")).then_some(name))
        .collect::<Vec<_>>();
    let report = inspect(
        "typescript",
        &active,
        &[
            (REGISTRY, registry),
            (
                ALLOW,
                include_str!("../../../../../scripts/declarations_allow.toml"),
            ),
            (
                "react-web/code-structures/typescript/globals.toml",
                "body = 'let x = Infinity; let y = NaN;'",
            ),
        ],
    );
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    for name in ["Infinity", "NaN"] {
        assert!(report.notes.contains(&format!("source: react-web {name}/typescript <- allow language.typescript.typescript-stdlib (1 uses)")),"{:?}",report.notes);
    }
}

#[test]
fn rust_use_aliases_preserve_uniffi_declaration_sources() {
    let report = inspect(
        "rust",
        &["rust-sdk", "kotlin-sdk"],
        &[
            (
                "_cross_target/folder-structures/repo.toml",
                "[targets.rust-sdk]\nstatus='active'\nlanguages=['rust']\n[targets.kotlin-sdk]\nstatus='active'\nlanguages=['kotlin']",
            ),
            (EDGES, "[dependency_flow.edges]\nkotlin-sdk=['rust-sdk']"),
            (
                "rust-sdk/code-structures/rust/presentation/cabi.toml",
                "body = '''\nstruct InternalError;\nuse crate::InternalError as BeforeError;\n'''",
            ),
            (
                "rust-sdk/code-structures/rust/presentation/errors.toml",
                "body = '''\npub enum BeforeError { Closed }\npub enum AfterError { Busy }\npub use crate::InternalError as AliasOnlyError;\n'''",
            ),
            (
                "rust-sdk/code-structures/rust/presentation/helpers.toml",
                "body = 'use crate::InternalError as AfterError;'",
            ),
            (
                "kotlin-sdk/code-structures/kotlin/api.toml",
                "body = '''\nval a: BeforeException = TODO()\nval b: AfterException = TODO()\nval c: AliasOnlyException = TODO()\n'''",
            ),
        ],
    );
    assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
    assert!(report.failures[0].contains("K1 undeclared type `AliasOnlyException`"));
    for name in ["BeforeException", "AfterException"] {
        assert!(report.notes.iter().any(|n|n.starts_with(&format!("source: kotlin-sdk {name}/kotlin <- template rust-sdk/code-structures/rust/presentation/errors.toml:"))),"{:?}",report.notes);
    }
}

fn python_generic(setup: &str, base: &str) {
    for key in ["Code", "\"Code\""] {
        let provider =
            format!("example = '''\n{setup}\nclass Code: pass\nRecord = {base}[{key}]\n'''");
        let report = inspect(
            "python",
            &["source"],
            &[
                ("source/code-structures/python/example-0.toml", &provider),
                (
                    "source/code-structures/python/example-1.toml",
                    "example = '''\nfrom schema import Record\ndef read(value: Record): pass\n'''",
                ),
            ],
        );
        assert!(
            report.failures.is_empty(),
            "{provider}: {:?}",
            report.failures
        );
    }
    let code = format!("{setup}\n{base}[Missing]\nclass Missing: pass\n{base}[Missing]");
    let report = example("python", &code);
    assert_eq!(
        report.failures,
        [format!(
            "source/code-structures/python/sample.toml:{}: K1 undeclared type `Missing` (type)",
            setup.lines().count() + 2
        )],
        "{code}"
    );
}
#[test]
fn python_imported_member_writes_stay_with_their_origin() {
    for parent in ["xml", "..xml", ".other"] {
        python_generic(
            &format!("from .xml import etree as a\nfrom {parent} import etree as b\na.Box = {{}}"),
            "b.Box",
        );
    }
}
#[test]
fn python_lowercase_standard_library_generics() {
    for (module, name) in [
        ("collections", "deque"),
        ("collections", "defaultdict"),
        ("weakref", "ref"),
    ] {
        python_generic(&format!("from {module} import {name}"), name);
        python_generic(&format!("from {module} import {name} as seq"), "seq");
        python_generic(&format!("import {module}"), &format!("{module}.{name}"));
        python_generic(&format!("import {module} as lib"), &format!("lib.{name}"));
    }
}

#[test]
fn self_closing_jsx_does_not_hide_the_following_close_tag() {
    let code = r#"function Page() {
  const Heading = headingTag ?? "h1";
  return (<section><Heading>{title ?? <Label {...props} />}</Heading></section>);
}"#;
    let report = example("typescript", code);
    assert_eq!(
        report.failures,
        ["source/code-structures/typescript/sample.toml:4: K1 undeclared type `Label` (jsx)"]
    );
}

#[test]
fn uncertain_paths_preserve_references_without_installing_bindings() {
    for code in [
        "[Missing.make() for _ in values]",
        "False and Missing.make()",
        "Missing.make() if flag else pass_through()",
        "[Missing.make() for _ in []]",
    ] {
        let report = example("python", code);
        assert!(
            report
                .failures
                .iter()
                .any(|v| v.contains("K1 undeclared type `Missing` (receiver)")),
            "{code}: {:?}",
            report.failures
        );
    }
}

#[test]
fn typescript_only_visible_modules_shadow_export_fallback() {
    let mut sources = vec![
        (EDGES, "[dependency_flow.edges]\napp = ['sdk']"),
        (
            "app/code-structures/typescript/client.toml",
            r#"example = 'import { Reader } from "./api";'"#,
        ),
        (
            "hidden/code-structures/typescript/api.toml",
            "example = 'export interface Reader {}'",
        ),
        (
            "sdk/code-structures/typescript/other.toml",
            "example = 'export interface Reader {}'",
        ),
    ];
    let targets = ["app", "sdk", "hidden"];
    let fallback = inspect("typescript", &targets, &sources);
    assert!(fallback.failures.is_empty(), "{:?}", fallback.failures);
    assert!(fallback.notes.iter().any(|note| note.contains(
        "app Reader/typescript <- template sdk/code-structures/typescript/other.toml:1"
    )));

    sources.push((
        "sdk/code-structures/typescript/api.toml",
        "example = 'export interface Different {}'",
    ));
    let matched = inspect("typescript", &targets, &sources);
    assert_eq!(
        matched.failures,
        ["app/code-structures/typescript/client.toml:1: K1 undeclared type `Reader` (import)"]
    );
}
