use super::*;

fn inspect(session: &mut McpSession, file: &str) -> Value {
    let result = tool_payload(&session.call("hachi_inspect_artifacts", json!({"paths":[file]})));
    result["files"][0]["symbols"].clone()
}

#[test]
fn generic_bounds_scopes_and_annotated_declarations() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|c| {
        c.current_dir(repo);
    });
    write_file(
        &repo.join("loan.rs"),
        "pub fn apply<F: Fn(u32) -> u32>(f: F, x: u32) -> u32 { f(x) }\n\
         impl<T> Loans<T>\nwhere\n    T: Clone,\n{\n    pub fn get(&self, key: u32) ->\n        Option<T> { None }\n}\n\
         pub fn finish() {}\n",
    );
    let symbols = inspect(&mut session, "loan.rs");
    assert_eq!(symbols[0]["parameters"], json!(["f", "x"]));
    assert_eq!(symbols[0]["return_type"], "u32");
    assert_eq!(symbols[1]["kind"], "method");
    assert_eq!(symbols[1]["parameters"], json!(["key"]));
    assert_eq!(symbols[1]["return_type"], "Option<T>");
    assert_eq!(symbols[2]["kind"], "function");

    write_file(
        &repo.join("loan.swift"),
        "@MainActor public func load(_ key: Int) async throws -> Bool { true }\n",
    );
    let symbols = inspect(&mut session, "loan.swift");
    assert_eq!(symbols[0]["annotations"], json!(["MainActor"]));
    assert_eq!(symbols[0]["parameters"], json!(["key"]));
    assert_eq!(symbols[0]["throws"], true);
    assert_eq!(symbols[0]["return_type"], "Bool");

    write_file(
        &repo.join("save.rs"),
        "/// Save the current loan.\n#[inline] pub fn save() {}\npub fn next() {}\n",
    );
    let symbols = inspect(&mut session, "save.rs");
    assert_eq!(symbols[0]["name"], "save");
    assert_eq!(symbols[0]["annotations"], json!(["inline"]));
    assert_eq!(symbols[0]["comment"], "/// Save the current loan.\n");
    assert_eq!(symbols[1]["name"], "next");
    assert_eq!(symbols[1]["comment"], "");
    preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","action":"repair-preview","paths":["save.rs"]}),
    );
    let output = fs::read_to_string(repo.join("save.rs")).unwrap();
    assert!(
        output.starts_with("/// Save the current loan.\n#[inline] pub fn save() {}\n///"),
        "{output}"
    );
    assert!(output.ends_with("pub fn next() {}\n"));
    session.finish();
}

#[test]
fn literal_annotations_survive_inspection_and_doc_repairs() {
    let tmp = schema_repo("python-worker", SERVICE_METHOD);
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let file = "workers/library/application/services/loans.py";
    write_file(
        &repo.join(file),
        r#"class Loans:
    def get(self) -> "Loan":
        pass
    def pair(self) -> tuple[
        "Loan",  # current
        "Loan",
    ]:
        pass
    def state(self) -> Literal["borrowed", "overdue"]:
        pass
    def label(self) -> Literal[
        "loan:  open",
        "loan:  closed",
    ]:
        pass
"#,
    );
    let symbols = inspect(&mut session, file);
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"python-worker","action":"repair-preview","paths":[file]}),
    );
    let code = plan["operations"][0]["content"].as_str().unwrap();
    for (i, ty) in [
        r#""Loan""#,
        r#"tuple["Loan", "Loan"]"#,
        r#"Literal["borrowed", "overdue"]"#,
        r#"Literal["loan:  open", "loan:  closed"]"#,
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(symbols[i + 1]["return_type"], *ty);
        assert!(code.contains(&format!("Returns: `{ty}`")), "{code}");
    }

    write_file(
        &repo.join("loan.ts"),
        r#"export function state(): "open" | "closed" { return "open"; }
const current: () => "open" | "closed" = () => "closed";
const next = (): "open" => "open";
function status(): "open" { return "open"; }
function info(): /* shape */ { id: number } { return { id: 1 }; }
"#,
    );
    let symbols = inspect(&mut session, "loan.ts");
    assert_eq!(symbols[0]["return_type"], r#""open" | "closed""#);
    assert_eq!(symbols[1]["return_type"], r#""open" | "closed""#);
    assert_eq!(symbols[2]["return_type"], r#""open""#);
    assert_eq!(symbols[3]["return_type"], r#""open""#);
    assert_eq!(symbols[4]["return_type"], "{ id: number }");
    session.finish();
}

#[test]
fn wrapped_declarations_keep_their_names_and_parameters() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    write_file(
        &repo.join("loan.h"),
        "typedef int loan_id;\ntypedef void (*loan_callback_t)\n    (int id, void *ctx);\n",
    );
    let symbols = inspect(&mut session, "loan.h");
    assert_eq!(symbols.as_array().unwrap().len(), 1, "{symbols}");
    assert_eq!(symbols[0]["name"], "loan_callback_t");
    assert_eq!(symbols[0]["kind"], "typedef");
    assert_eq!(symbols[0]["line"], 2);
    assert_eq!(symbols[0]["parameters"], json!(["id", "ctx"]));
    assert_eq!(symbols[0]["return_type"], "void");

    write_file(
        &repo.join("loan.ts"),
        "const loan = {\n    id: 1\n}\nexport const wrapped: (n: number) => number =\n    n => n * 2;\n",
    );
    let symbols = inspect(&mut session, "loan.ts");
    assert_eq!(symbols.as_array().unwrap().len(), 1, "{symbols}");
    assert_eq!(symbols[0]["name"], "wrapped");
    assert_eq!(symbols[0]["parameters"], json!(["n"]));
    assert_eq!(symbols[0]["return_type"], "number");
    session.finish();
}

#[test]
fn arrow_types_can_wrap_before_the_result_or_inside_parameters() {
    let tmp = workflow_repo();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    write_file(
        &tmp.path().join("loan.ts"),
        r#"export const wrapped: (n: number) =>
    number = n => n * 2;
export const twice: (
    value: number
) => number = actual => actual * 2;
const obj = {
    id: 1
}
const after = (x: string): string => x;
"#,
    );
    let symbols = inspect(&mut session, "loan.ts");
    assert_eq!(symbols.as_array().unwrap().len(), 3, "{symbols}");
    for (i, (name, param, ty)) in [
        ("wrapped", "n", "number"),
        ("twice", "actual", "number"),
        ("after", "x", "string"),
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(symbols[i]["name"], *name);
        assert_eq!(symbols[i]["parameters"], json!([param]));
        assert_eq!(symbols[i]["return_type"], *ty);
    }
    session.finish();
}

#[test]
fn literal_union_returns_continue_across_lines() {
    let tmp = workflow_repo();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    write_file(
        &tmp.path().join("loan.ts"),
        r#"export function state(): "open" |
    "closed" { return "open"; }
const current: () => "open"
    | "closed" = () => "closed";
const next = (): "open" | // includes past loans
    "closed" => "open";
"#,
    );
    let symbols = inspect(&mut session, "loan.ts");
    assert_eq!(symbols.as_array().unwrap().len(), 3, "{symbols}");
    for symbol in symbols.as_array().unwrap() {
        assert_eq!(symbol["return_type"], r#""open" | "closed""#);
    }
    session.finish();
}

#[test]
fn native_function_declarations_start_on_the_return_type_line() {
    let tmp = workflow_repo();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    write_file(
        &tmp.path().join("loan.h"),
        "/** Find peaks. */\nLOANS_NATIVE_NODISCARD loans_native_status_t\nloans_native_scan_peaks(void *state, loans_native_i16_span_t input,\n                        loans_native_f32_span_t *out);\n",
    );
    let symbols = inspect(&mut session, "loan.h");
    assert_eq!(symbols.as_array().unwrap().len(), 1, "{symbols}");
    assert_eq!(symbols[0]["name"], "loans_native_scan_peaks");
    assert_eq!(symbols[0]["line"], 2);
    assert_eq!(symbols[0]["comment"], "/** Find peaks. */\n");
    assert_eq!(symbols[0]["parameters"], json!(["state", "input", "out"]));
    assert_eq!(
        symbols[0]["return_type"],
        "LOANS_NATIVE_NODISCARD loans_native_status_t"
    );
    session.finish();
}

#[test]
fn swift_constraints_are_excluded_from_typed_throws_results() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    write_file(
        &repo.join("loan.swift"),
        "func borrow<T>(_ item: T) async throws(LoanError) -> Bool where T: Equatable { true }\n\
         func renew<T>(_ item: T) async throws(LoanError) -> Bool\n    where T: Equatable { true }\n",
    );
    let symbols = inspect(&mut session, "loan.swift");
    assert_eq!(symbols.as_array().unwrap().len(), 2, "{symbols}");
    for symbol in symbols.as_array().unwrap() {
        assert_eq!(symbol["throws"], true);
        assert_eq!(symbol["return_type"], "Bool");
    }
    session.finish();
}

#[test]
fn callbacks_do_not_mask_or_invent_declarations() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|c| {
        c.current_dir(repo);
    });
    let calls = "setTimeout(() => tick(), 100);\nconst id = (setTimeout(() => tick(), 100));\n";
    write_file(
        &repo.join("loan.ts"),
        &format!("{calls}export const lend = (n: number): number => n;\n"),
    );
    let symbols = inspect(&mut session, "loan.ts");
    assert_eq!(symbols.as_array().unwrap().len(), 1, "{symbols}");
    assert_eq!(symbols[0]["name"], "lend");
    assert_eq!(symbols[0]["return_type"], "number");
    preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","action":"repair-preview","paths":["loan.ts"]}),
    );
    let output = fs::read_to_string(repo.join("loan.ts")).unwrap();
    assert!(output.starts_with(calls), "{output}");

    write_file(
        &repo.join("loan.h"),
        "struct Loan;\nstruct Loan *find(int id);\nint run(void (*cb)(int), int i);\n",
    );
    let symbols = inspect(&mut session, "loan.h");
    assert_eq!(symbols.as_array().unwrap().len(), 3, "{symbols}");
    assert_eq!(symbols[0]["kind"], "struct");
    assert_eq!(symbols[1]["kind"], "function");
    assert_eq!(symbols[1]["name"], "find");
    assert_eq!(symbols[1]["return_type"], "struct Loan *");
    assert_eq!(symbols[1]["parameters"], json!(["id"]));
    assert_eq!(symbols[2]["name"], "run");
    assert_eq!(symbols[2]["parameters"], json!(["cb", "i"]));
    session.finish();
}

#[test]
fn callback_repair_preserves_doxygen_parameters() {
    let tmp = schema_repo(
        "c-lib",
        "c-lib/comment-structures/modules/_template/abi/callbacks/typedef.toml",
    );
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let callback = "/**\n * @param id Loan identifier.\n * @param ctx Context supplied by the caller.\n */\ntypedef void (*loan_callback_t)(int id, void *ctx);\n";
    write_file(&repo.join("loan.h"), callback);
    let repair = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"c-lib","action":"repair-preview","paths":["loan.h"]}),
    );
    assert_eq!(repair["coverage"]["matched"], 1);
    assert_eq!(repair["files"][0]["symbols"][0]["kind"], "typedef");
    let content = repair["operations"][0]["content"].as_str().unwrap();
    assert!(
        content
            .contains("@param id Loan identifier.\n * @param ctx Context supplied by the caller.")
    );
    assert!(!content.contains("@param loan_callback_t"));
    session.finish();
}

#[test]
fn gradle_and_plugin_headers_use_independent_file_requirements() {
    let tmp = schema_repo(
        "kotlin-sdk",
        "kotlin-sdk/comment-structures/composition_root/file.toml",
    );
    let repo = tmp.path();
    let plugin = "android/build-logic/convention/src/main/kotlin/sdk/LibrarySdkJvmPlugin.kt";
    let build = "android/sdk/accession/domain/build.gradle.kts";
    write_file(&repo.join(plugin), "package sdk\n");
    write_file(
        &repo.join(build),
        "plugins {\n    id(\"library.sdk.jvm\")\n}\n",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let args = json!({"target":"kotlin-sdk","paths":[build,plugin],"symbol_kind":"file","action":"repair-preview"});
    let plan = preview(&mut session, repo, "hachi_docs", args);
    assert_eq!(plan["coverage"]["matched"], 2);
    let output = |path| {
        plan["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["path"] == path)
            .unwrap()["content"]
            .as_str()
            .unwrap()
    };
    let kt = output(plugin);
    assert!(kt.starts_with("/*\n# ") && kt.contains("\n## Architecture Layer:"));
    assert!(kt.contains("## Provides") && !kt.contains("## Plugins"));
    let script = output(build);
    assert!(script.starts_with("// # ") && script.contains("// ## Plugins"));
    assert!(!script.contains("## Provides"));
    assert!(script.ends_with("plugins {\n    id(\"library.sdk.jvm\")\n}\n"));
    let header = format!(
        "/*\n# Plugin: library.sdk.jvm\n{}\n## Architecture Layer: Composition Root\n## Bounded Context: library\n## Gradle Project: :build-logic:convention\n## Team: Library Team\nCreated_on: 22nd-Oct-2026\nCreated_by: Library Team\nUpdated_on: N/A\nUpdated_by: N/A\nReviewed_by: Tech Lead\nReview_date: N/A\nDomain_expert: Product Owner\nRelated_tickets: N/A\n*/\npackage sdk\n",
        "Builds the library. ".repeat(30)
    );
    write_file(&repo.join(plugin), &header);
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"kotlin-sdk","paths":[plugin],"symbol_kind":"file","action":"audit"}),
    ));
    assert!(
        audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "missing_section" && f["detail"] == "Provides"),
        "{audit}"
    );
    session.finish();
}

#[test]
fn c_raw_strings_and_direct_initializers_do_not_create_or_mutate_declarations() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let raw = "constexpr char sample[] = R\"cpp(// 5\" panel\nint draw(int n);\n)cpp\";\nstatic_assert(sizeof(sample) == 30, \"literal changed\");\nint run(int id);\n";
    write_file(&repo.join("loan.cpp"), raw);
    let symbols = inspect(&mut session, "loan.cpp");
    assert!(
        symbols
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["name"] != "draw"),
        "{symbols}"
    );
    assert!(
        symbols
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "run"),
        "{symbols}"
    );
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","paths":["loan.cpp"],"action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        output.contains("R\"cpp(// 5\" panel\nint draw(int n);\n)cpp\""),
        "{output}"
    );
    assert!(
        output.contains("static_assert(sizeof(sample) == 30, \"literal changed\");"),
        "{output}"
    );

    let direct = "void process() {\n    int count(32);\n}\n";
    write_file(&repo.join("init.cpp"), direct);
    let symbols = inspect(&mut session, "init.cpp");
    assert_eq!(
        symbols
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["process"]
    );
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","paths":["init.cpp"],"action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(output.contains(direct), "{output}");
    session.finish();
}

#[test]
fn rust_path_prose_and_kotlin_backtick_parameters_survive_docs_repair() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let rust = "/// Parameters:\n/// - `id`: ID of the loan.\n/// - `Loan::Closed` is rejected for renewals.\npub fn renew(id: u32) {}\n";
    write_file(&repo.join("loans.rs"), rust);
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"rust-backend","paths":["loans.rs"],"action":"audit"}),
    ));
    assert!(
        !audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "unknown_parameter"),
        "{audit}"
    );
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","paths":["loans.rs"],"action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        output.contains("`Loan::Closed` is rejected for renewals."),
        "{output}"
    );
    assert!(!output.contains("/// - `Loan`"), "{output}");

    let kotlin = "/**\n * @param [when] Date to close the loan.\n * @return `Int`\n */\nfun close(`when`: Int) = `when`\n";
    write_file(&repo.join("close.kt"), kotlin);
    let symbols = inspect(&mut session, "close.kt");
    assert_eq!(symbols[0]["parameters"], json!(["when"]), "{symbols}");
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"rust-backend","paths":["close.kt"],"action":"audit"}),
    ));
    assert_eq!(audit["findings"], json!([]), "{audit}");
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","paths":["close.kt"],"action":"repair-preview"}),
    );
    assert_eq!(plan["operations"][0]["content"], kotlin);

    let tmp = schema_repo(
        "rust-backend",
        "rust-backend/comment-structures/modules/_template/application/transformation/mappers/function.toml",
    );
    let repo = tmp.path();
    let file = "backend/crates/loans/application/src/transformation/mappers/items.rs";
    write_file(&repo.join(file), rust);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"rust-backend","paths":[file],"action":"audit"}),
    ));
    assert!(
        !audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "unknown_parameter"),
        "{audit}"
    );
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","paths":[file],"action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        output.contains("`Loan::Closed` is rejected for renewals."),
        "{output}"
    );
    session.finish();
}

#[test]
fn destructured_parameters_and_multiline_type_headers_classify_members() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let tsx = "export function TakeoverButton({ loan, pending, disabled, onTakeOver }: TakeoverButtonProps): ReactElement {\n  return <button />;\n}\n";
    write_file(&repo.join("TakeoverButton.tsx"), tsx);
    let symbols = inspect(&mut session, "TakeoverButton.tsx");
    assert_eq!(symbols[0]["parameters"], json!([]), "{symbols}");
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","paths":["TakeoverButton.tsx"],"action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(!output.contains("`}`"), "{output}");

    write_file(
        &repo.join("pair.rs"),
        "pub fn pair((a, b): (u8, u8)) -> u8 { a + b }\n",
    );
    let symbols = inspect(&mut session, "pair.rs");
    assert_eq!(symbols[0]["parameters"], json!([]), "{symbols}");

    let kotlin = "class DataStorePrefs @Inject constructor(\n    private val store: DataStore,\n) : PrefsRepo {\n    override suspend fun setTheme(mode: String) {}\n}\nclass Multi :\n    RepoA,\n    RepoB {\n    override fun run() {}\n}\nclass Loan(val id: String) : Predicate<String>,\n    Runnable {\n    override fun test(input: String): Boolean = true\n}\n";
    write_file(&repo.join("Store.kt"), kotlin);
    let symbols = inspect(&mut session, "Store.kt");
    for name in ["setTheme", "run", "test"] {
        let symbol = symbols
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {symbols}"));
        assert_eq!(symbol["kind"], "method", "{name} {symbols}");
    }
    let rust = "pub trait LoanRepo<T>\nwhere\n    T: Send + Sync,\n{\n    fn save(&self, item: T) -> Result<(), Error>;\n}\n";
    write_file(&repo.join("repo.rs"), rust);
    let symbols = inspect(&mut session, "repo.rs");
    assert_eq!(symbols[1]["name"], "save");
    assert_eq!(symbols[1]["kind"], "method", "{symbols}");
    let swift = "public protocol Store<T>\nwhere T: Sendable {\n    func save(_ item: T) async throws -> Bool\n}\n";
    write_file(&repo.join("store.swift"), swift);
    let symbols = inspect(&mut session, "store.swift");
    assert_eq!(symbols[1]["name"], "save");
    assert_eq!(symbols[1]["kind"], "method", "{symbols}");
    session.finish();
}

#[test]
fn allow_na_absent_explanations_and_kdoc_formatting_follow_schema() {
    let tmp = schema_repo(
        "kotlin-app",
        "kotlin-app/comment-structures/composition_root/file.toml",
    );
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let clock = "android/core/preferences/src/main/kotlin/example/JvmClock.kt";
    write_file(
        &repo.join(clock),
        "/*\n# JvmClock\nPurpose: A technical clock adapter.\nImplements: KernelClock.\nThreading: Any thread.\n## Field Mapping: N/A\n## Architecture Layer: Composition Root (example)\n## Bounded Context: core\n## Team: Library Team\n*/\npackage example\n",
    );
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"kotlin-app","paths":[clock],"symbol_kind":"file","action":"audit"}),
    ));
    assert!(
        !audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "invalid_section"
                && f["detail"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("Field Mapping")),
        "{audit}"
    );

    let tmp = schema_repo(
        "kotlin-sdk",
        "kotlin-sdk/comment-structures/composition_root/class.toml",
    );
    let repo = tmp.path();
    let plugin = "android/sdk/accession/domain/src/main/kotlin/example/Helper.kt";
    write_file(
        &repo.join(plugin),
        "/** A quoted string whose delimiter is explicit. */\ninternal class Helper\n",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"kotlin-sdk","paths":[plugin],"symbol_kind":"class","action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        output.starts_with("/**\n * A quoted string whose delimiter is explicit.\n"),
        "{output}"
    );
    assert!(!output.contains(" *  "), "{output}");
    assert!(
        output
            .contains("\n *\n * Purpose: [description]\n *\n * Responsibilities: [description]\n"),
        "{output}"
    );
    session.finish();
}

#[test]
fn baseline_profile_files_require_only_a_title() {
    let tmp = schema_repo(
        "kotlin-app",
        "kotlin-app/comment-structures/composition_root/file.toml",
    );
    let repo = tmp.path();
    let path = "android/baselineprofile/src/main/kotlin/example/StartupBenchmark.kt";
    let content = "/*\n# StartupBenchmark\n*/\npackage example\n";
    write_file(&repo.join(path), content);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"kotlin-app","paths":[path],"symbol_kind":"file","action":"audit"}),
    ));
    assert_eq!(audit["findings"], json!([]), "{audit}");
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"kotlin-app","paths":[path],"symbol_kind":"file","action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert_eq!(output, content);
    assert!(!output.contains("Created_on"));
    let build = "android/baselineprofile/build.gradle.kts";
    write_file(&repo.join(build), "// # Baseline\nplugins {}\n");
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"kotlin-app","paths":[build],"symbol_kind":"file","action":"audit"}),
    ));
    assert!(
        audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "missing_section"),
        "{audit}"
    );
    session.finish();
}

#[test]
fn kotlin_error_helpers_and_absent_sections_clear_drift() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let file = "helpers.kt";
    let source = "/**\n * Returns: Unit; nothing is collected.\n * Exceptions: IllegalArgumentException for an invalid value.\n */\ninternal fun validate(n: Int) {\n    require(n > 0)\n}\n/**\n * Returns: True when equal.\n * Exceptions: None: string comparisons cannot fail.\n */\ninternal fun same(a: String, b: String): Boolean = a == b\n";
    write_file(&repo.join(file), source);
    let symbols = inspect(&mut session, file);
    assert_eq!(symbols[0]["throws"], true, "{symbols}");
    assert_eq!(symbols[1]["throws"], false, "{symbols}");
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"rust-backend","paths":[file],"action":"audit"}),
    ));
    assert!(
        !audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| matches!(f["code"].as_str(), Some("return_drift" | "error_drift"))),
        "{audit}"
    );
    session.finish();
}

#[test]
fn line_comment_globs_and_bare_block_bullets_survive_repair() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let glob = "/// Matches paths under `src/**/*.rs` cleanly.\npub fn glob(id: u32) {}\n";
    write_file(&repo.join("glob.rs"), glob);
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","paths":["glob.rs"],"action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        output.starts_with("/// Matches paths under `src/**/*.rs` cleanly.\n"),
        "{output}"
    );
    assert!(output.contains("`id`"), "{output}");

    let tmp = schema_repo(
        "kotlin-sdk",
        "kotlin-sdk/comment-structures/composition_root/file.toml",
    );
    let repo = tmp.path();
    let file = "android/build-logic/convention/src/main/kotlin/sdk/SamplelibSdkJvmPlugin.kt";
    let header = "/*\n# SamplelibSdkJvmPlugin\nPurpose: Builds the plugin. * Implements KernelClock.\n* Implements KernelClock.\n## Architecture Layer: Composition Root\n## Bounded Context: sdk (convention)\n## Gradle Project: :build-logic:convention\n## Team: Library Team\nCreated_on: 22nd-Oct-2026\nCreated_by: Library Team\nUpdated_on: N/A\nUpdated_by: N/A\nReviewed_by: Tech Lead\nReview_date: N/A\nDomain_expert: Product Owner\nRelated_tickets: N/A\n*/\npackage sdk\n";
    write_file(&repo.join(file), header);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"kotlin-sdk","paths":[file],"symbol_kind":"file","action":"repair-preview"}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(output.contains("\n* Implements KernelClock.\n"), "{output}");
    session.finish();
}

#[test]
fn repair_preserves_raw_delimiters_spliced_comments_and_nested_templates() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    for (path, protected, declaration) in [
        (
            "separated.cpp",
            "constexpr auto n = 1'000;\nconstexpr auto code = R\"(It's a demo:\nint draw(int n);\n)\";\n",
            "int actual(int n);",
        ),
        (
            "regex.ts",
            "const apostrophe = /'/g;\nconst sample = `It's\nfunction draw(n: number): void {}\n`;\n",
            "function actual() {}",
        ),
        (
            "children.tsx",
            "const View = <><code>\nfunction test()\n</code><p>The students' grades in the '90s</p></>;\n",
            "function actual(n: number): void {}",
        ),
        (
            "literal.cpp",
            "constexpr auto code = R\"x\"z(\nint draw(int n);\n)x\"z\";\n",
            "int actual(int n);",
        ),
        (
            "continued.cpp",
            "// hidden \\\r\nint draw(int n);\\\r\nint draw_again(int n);\r\n",
            "int actual(int n);",
        ),
        (
            "nested.ts",
            "const sample = `outer ${`nested ${1}\nfunction draw(n: number): void {}\n`}`;\n",
            "function actual(n: number): void {}",
        ),
    ] {
        write_file(&repo.join(path), &format!("{protected}{declaration}\n"));
        let symbols = inspect(&mut session, path);
        assert_eq!(symbols.as_array().unwrap().len(), 1, "{symbols}");
        assert_eq!(symbols[0]["name"], "actual");
        let plan = preview(
            &mut session,
            repo,
            "hachi_docs",
            json!({"action":"repair-preview","paths":[path],"target":"rust-backend"}),
        );
        let output = plan["operations"][0]["content"].as_str().unwrap();
        assert!(
            output.starts_with(protected) && output.ends_with(&format!("{declaration}\n")),
            "{output}"
        );
    }
    session.finish();
}

#[test]
fn inline_docs_escaped_names_and_binding_descriptions_survive_repairs() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    for (file, text, keep) in [
        (
            "inline.kt",
            "/** Inline doc. */ fun alpha(x: Int) {}\n    /** Helper. */ private fun beta() {}\n",
            &["Inline doc.", "Helper."][..],
        ),
        (
            "names.kt",
            "fun `doesn't crash`() {}\n/**\n * Doesn't lose names.\n * @param [first name] Full given name.\n */\nfun take(`first name`: String, @Query(value = \"q\") term: String) {}\nfun `when`() {}\n",
            &["Doesn't lose names.", "Full given name.", "@param term"][..],
        ),
        (
            "attributes.rs",
            "/// Parameters:\n/// - `key`: Already documented key.\n/// - `query`: Filter.\npub fn list(#[allow(unused_variables)] key: u64, query: u64) -> u64 { query }\n",
            &["Already documented key.", "Filter."][..],
        ),
        (
            "patterns.rs",
            "/// Parameters:\n/// - `user`: the user whose id is shown\npub fn display(User { id }: User) {}\n/// Parameters:\n/// - `pair`: the pair of values\npub fn add((a, b): (u8, u8)) {}\n",
            &["the user whose id is shown", "the pair of values"][..],
        ),
        (
            "params.rs",
            "/// Parameters:\n/// - `state`: shared state\n/// - `query`: filters\n///   Loan::Closed is rejected.\npub async fn list(State(state): State<AppState>, Query(query): Query<Filter>, n: u8) {}\n",
            &["shared state", "filters", "Loan::Closed is rejected."][..],
        ),
        (
            "destructure.ts",
            "/**\n * @param props The original properties.\n * @param props.id The item identifier.\n */\nfunction id({ id }: { id: string }): string { return id; }\n",
            &[
                "@param props The original properties.",
                "@param props.id The item identifier.",
            ][..],
        ),
    ] {
        write_file(&repo.join(file), text);
        let inspected = tool_payload(&session.call(
            "hachi_inspect_artifacts",
            json!({"paths":[file],"include_comments":true}),
        ));
        let symbols = &inspected["files"][0]["symbols"];
        match file {
            "inline.kt" => {
                for (i, description) in keep.iter().enumerate() {
                    assert!(
                        symbols[i]["comment"]
                            .as_str()
                            .unwrap()
                            .contains(description),
                        "{symbols}"
                    );
                }
            }
            "names.kt" => {
                assert_eq!(symbols[0]["name"], "doesn't crash");
                assert_eq!(symbols[1]["parameters"], json!(["first name", "term"]));
                assert_eq!(symbols[2]["name"], "when");
            }
            "attributes.rs" => assert_eq!(symbols[0]["parameters"], json!(["key", "query"])),
            "params.rs" => assert_eq!(symbols[0]["parameters"], json!(["state", "query", "n"])),
            _ => {}
        }
        let plan = preview(
            &mut session,
            repo,
            "hachi_docs",
            json!({"target":"rust-backend","paths":[file],"action":"repair-preview"}),
        );
        let output = plan["operations"][0]["content"].as_str().unwrap();
        for description in keep {
            assert_eq!(output.matches(description).count(), 1, "{output}");
        }
        if file == "inline.kt" {
            assert_eq!(output.matches("/**").count(), 2, "{output}");
        }
    }
    session.finish();
}

#[test]
fn multiline_doc_values_are_repaired_once_and_keep_their_prose() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|c| {
        c.current_dir(repo);
    });
    for (file, source, expected) in [
        (
            "check.rs",
            "/// Return Value:\n/// None.\n/// Never returns early.\n/// Errors:\n/// None.\n/// The caller checks the input.\npub fn check() -> Result<(), ()> { Ok(()) }\n",
            &[
                "`Result<(), ()>`",
                "Never returns early.",
                "[error conditions]",
                "The caller checks the input.",
            ][..],
        ),
        (
            "get.kt",
            "/**\n * Returns:\n * `Map<String,\n *   Int>`\n */\nprivate fun get(): Int = 1\n",
            &["`Int`"][..],
        ),
    ] {
        write_file(&repo.join(file), source);
        let plan = preview(
            &mut session,
            repo,
            "hachi_docs",
            json!({"paths":[file],"target":"rust-backend","action":"repair-preview"}),
        );
        let output = plan["operations"][0]["content"].as_str().unwrap();
        for text in expected {
            assert!(output.contains(text), "{output}");
        }
        assert!(
            !output.contains("Map<String,") && !output.contains("Int>`"),
            "{output}"
        );
        let audit = tool_payload(&session.call(
            "hachi_docs",
            json!({"paths":[file],"target":"rust-backend","action":"audit"}),
        ));
        for issue in audit["findings"].as_array().unwrap() {
            assert!(
                !matches!(issue["code"].as_str(), Some("return_drift" | "error_drift")),
                "{issue}"
            );
        }
    }
    session.finish();
}
