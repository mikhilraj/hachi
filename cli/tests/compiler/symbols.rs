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
