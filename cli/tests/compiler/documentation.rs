use super::*;
use shared_serialization_infrastructure::toml;

#[test]
fn comment_repairs_preserve_signatures_attributes_and_literals() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|c| {
        c.current_dir(repo);
    });
    for (file, source, unchanged) in [
        (
            "a.rs",
            "//! Module notes\n/// @param item keep this detail\n#[inline]\npub fn show(item: u8, n: u8) -> bool { n == item }\n",
            "#[inline]\npub fn show(item: u8, n: u8) -> bool { n == item }",
        ),
        (
            "a.kt",
            "/** @param old value */\nfun show(item: Int): Boolean = true\n",
            "fun show(item: Int): Boolean = true",
        ),
        (
            "a.py",
            "def show(item: int) -> bool:\n    \"\"\"Display the item.\"\"\"\n    return True\n",
            "    return True",
        ),
        (
            "a.swift",
            "public func show(_ item: Int) throws -> Bool { true }\n",
            "public func show(_ item: Int) throws -> Bool { true }",
        ),
        (
            "a.tsx",
            "export function show(item: number): boolean { return true }\n",
            "export function show(item: number): boolean { return true }",
        ),
        (
            "a.cpp",
            "int show(const int item) { return item; }\n",
            "int show(const int item) { return item; }",
        ),
    ] {
        write_file(&repo.join(file), source);
        let mut args = json!({"paths":[file],"target":"rust-backend","action":"repair-preview"});
        let plan = preview(&mut session, repo, "hachi_docs", args.clone());
        let output = plan["operations"][0]["content"].as_str().unwrap();
        assert!(output.contains(unchanged), "{output}");
        if file == "a.rs" {
            assert!(output.starts_with(
                "//! Module notes\n/// @param item keep this detail\n/// @param n [description]\n"
            ));
        } else if file == "a.kt" {
            assert!(output.contains("@param item [description]") && !output.contains("@param old"));
        } else {
            assert!(output.contains("Parameters:"), "{output}");
        }
        if file == "a.py" {
            assert!(output.contains("Display the item."));
        }
        args["action"] = json!("audit");
        let report = tool_payload(&session.call("hachi_docs", args));
        let findings = report["findings"].as_array().unwrap();
        assert!(
            !findings.is_empty() && findings.iter().all(|v| v["code"] == "placeholder"),
            "{output} {findings:?}"
        );
    }
    session.finish();
}

#[test]
fn discovery_honors_file_roots_and_nested_target_ownership() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let settings = "android/settings.gradle.kts";
    let plugin = "android/build-logic/convention/src/main/kotlin/sdk/Plugin.kt";
    write_file(&repo.join(settings), "fun settings() {}\n");
    write_file(&repo.join(plugin), "class Plugin\n");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (target, path) in [("_cross_target", settings), ("kotlin-sdk", plugin)] {
        let report =
            tool_payload(&session.call("hachi_inspect_artifacts", json!({"target":target})));
        assert_eq!(report["coverage"]["files"], 1, "{report}");
        assert_eq!(report["files"][0]["path"], path);
    }
    let wrong = session.call(
        "hachi_inspect_artifacts",
        json!({"target":"_cross_target","paths":[plugin]}),
    );
    assert_eq!(wrong["result"]["isError"], true, "{wrong}");
    assert!(tool_text(&wrong).contains("path outside selected target"));
    session.finish();
}

#[test]
fn repair_only_changes_inconsistent_entries_and_audit_requires_real_answers() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let human =
        "/// Returns: The number of live loans.\n/// Errors: Fails only when storage is offline.\n";
    let function = "pub fn total(id: u64) -> Result<u32, E> { todo!() }\n";
    let file = repo.join("loans.rs");
    write_file(&file, &format!("{human}{function}"));
    let mut args = json!({"target":"rust-backend","action":"repair-preview","paths":["loans.rs"]});
    let plan = preview(&mut session, repo, "hachi_docs", args.clone());
    let fixed = fs::read_to_string(&file).unwrap();
    assert_eq!(
        fixed,
        format!("{human}/// Parameters:\n/// - `id`: [description]\n{function}")
    );
    assert_eq!(plan["next_questions"][0]["kind"], "placeholder");
    args["action"] = json!("audit");
    for (description, unresolved) in [
        ("[description]", true),
        ("[borrow]", true),
        ("The loan identifier.", false),
    ] {
        write_file(&file, &fixed.replace("[description]", description));
        let report = tool_payload(&session.call("hachi_docs", args.clone()));
        assert_eq!(
            report["findings"].as_array().unwrap().len(),
            usize::from(unresolved),
            "{report}"
        );
        assert_eq!(
            report["next_questions"].as_array().unwrap().len(),
            usize::from(unresolved)
        );
    }
    session.finish();
}

fn check_python_docstrings(repo: &Path, file: &str, validate: &str) {
    let check = Command::new("python3")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .current_dir(repo)
        .args(["-B", "-c", validate, file])
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "{}\n{}",
        fs::read_to_string(repo.join(file)).unwrap(),
        String::from_utf8_lossy(&check.stderr)
    );
}

#[test]
fn python_repairs_insert_real_docstrings_for_class_and_method() {
    let tmp = schema_repo("python-worker", SERVICE_METHOD);
    let repo = tmp.path();
    let file = "workers/library/application/services/loans.py";
    write_file(
        &repo.join(file),
        "# Class notes\nclass Loans:\n    # Method notes\n    async def start(self, n: int) -> tuple[\n        int,\n        int,\n    ]:\n        # Implementation notes\n        return (n, n)\n\ndef size(n): return n\n",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let mut args = json!({"target":"python-worker","action":"audit","paths":[file]});
    let before = tool_payload(&session.call("hachi_docs", args.clone()));
    assert_eq!(before["coverage"]["documented"], 0);
    assert_eq!(before["files"][0]["symbols"][1]["schema"], SERVICE_METHOD);
    args["action"] = json!("repair-preview");
    let plan = preview(&mut session, repo, "hachi_docs", args.clone());
    let code = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        code.starts_with("# Class notes\nclass Loans:\n    # Method notes\n    \"\"\""),
        "{code}"
    );
    assert!(
        code.contains("# Implementation notes\n        \"\"\""),
        "{code}"
    );
    assert!(code.contains("        return (n, n)\n\ndef size(n):\n    \"\"\""));
    assert!(code.ends_with("    return n\n"));
    let validate = "import ast, pathlib, sys\ncls, fn = ast.parse(pathlib.Path(sys.argv[1]).read_text()).body\nassert all(ast.get_docstring(node) for node in (cls, cls.body[1], fn))";
    check_python_docstrings(repo, file, validate);
    args["action"] = json!("audit");
    let after = tool_payload(&session.call("hachi_docs", args));
    assert_eq!(after["coverage"]["documented"], 3);
    assert!(
        after["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["code"] != "missing_comment")
    );
    session.finish();
}

#[test]
fn python_docstring_literals_preserve_the_return_annotation() {
    let tmp = schema_repo("python-worker", SERVICE_METHOD);
    let repo = tmp.path();
    let file = "workers/library/application/services/loans.py";
    write_file(
        &repo.join(file),
        r#"from typing import Literal

class Loans:
    def path(self) -> Literal[r"C:\Users\loans"]:
        pass
    def label(self) -> Literal["""open"""]:
        pass
    def raw_label(self) -> Literal["""open"""]:
        r"""Look up the loan label."""
        pass
    def status(self) -> Literal['''ready''']:
        '''Return the loan status.
        Returns: `str`'''
        pass
    def home(self) -> Literal[r"C:\Users\borrower"]:
        r"""Look up the home directory."""
        pass
"#,
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"python-worker","action":"repair-preview","paths":[file],"symbol_kind":"method"}),
    );
    assert_eq!(plan["coverage"]["matched"], 5);
    assert!(
        plan["next_questions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|q| q["kind"] != "return_drift")
    );
    let validate = r#"import ast, pathlib, sys
source = pathlib.Path(sys.argv[1]).read_text()
for method in ast.parse(source).body[1].body:
    annotation = ast.get_source_segment(source, method.returns)
    assert f"Returns: `{annotation}`" in ast.get_docstring(method), method.name
"#;
    check_python_docstrings(repo, file, validate);
    session.finish();
}

#[test]
fn python_exception_list_and_handling_policy_are_independent() {
    let tmp = schema_repo("python-worker", SERVICE_METHOD);
    let repo = tmp.path();
    let file = "workers/library/application/services/loans.py";
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let args =
        json!({"target":"python-worker","action":"audit","paths":[file],"symbol_kind":"method"});
    let policy = "Storage failures cause the service to roll back the transaction and release all reservations before reporting the reason to the caller for a later retry.";
    for (raises, handling, expected) in [
        ("None", "", Some(("missing_section", "Error Handling"))),
        (
            "None",
            "Too short.",
            Some(("invalid_section", "Error Handling")),
        ),
        ("Bad", policy, Some(("invalid_section", "Raises"))),
        ("None", policy, None),
        (
            "\n            LookupError: The loan is missing.",
            policy,
            None,
        ),
    ] {
        let handling = if handling.is_empty() {
            String::new()
        } else {
            format!("\n        Error Handling: {handling}")
        };
        write_file(
            &repo.join(file),
            &format!(
                "class Loans:\n    def start(self):\n        \"\"\"Starts the selected loan.\n        Raises: {raises}{handling}\n        Visibility:\n            Public: the router's start endpoint calls it as part of the service's use-case surface.\n        \"\"\"\n        pass\n"
            ),
        );
        let report = tool_payload(&session.call("hachi_docs", args.clone()));
        assert_eq!(report["coverage"]["matched"], 1);
        let issues: Vec<_> = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| {
                let label = f["detail"].as_str().unwrap();
                f["code"] == "error_drift"
                    || label.starts_with("Raises")
                    || label.starts_with("Error Handling")
                    || label.starts_with("Visibility")
            })
            .collect();
        if let Some((code, label)) = expected {
            assert_eq!(issues.len(), 1, "{issues:?}");
            assert_eq!(issues[0]["code"], code);
            assert!(issues[0]["detail"].as_str().unwrap().starts_with(label));
        } else {
            assert!(issues.is_empty(), "{issues:?}");
        }
    }
    session.finish();
}

#[test]
fn mapper_repair_preserves_parameter_continuations_and_renders_multiline_types() {
    let tmp = schema_repo(
        "rust-backend",
        "rust-backend/comment-structures/modules/_template/application/transformation/mappers/function.toml",
    );
    let repo = tmp.path();
    let file = "backend/crates/loans/application/src/transformation/mappers/items.rs";
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let prose = "/// Parameters:\n/// - `item`: Loan item reference.\n///   for example: a digital loan or a print copy.\n///   note: `item` can be borrowed.\n";
    let code = "pub fn borrow(item: u32) -> Result<\n    u32,\n    String,\n> { Ok(item) }\n";
    write_file(&repo.join(file), &format!("{prose}{code}"));
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"action":"repair-preview","target":"rust-backend","paths":[file]}),
    );
    assert_eq!(plan["coverage"]["matched"], 1);
    assert!(
        plan["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["code"] != "unknown_parameter" && f["code"] != "missing_parameter")
    );
    let repaired = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        repaired.starts_with(prose) && repaired.ends_with(code),
        "{repaired}"
    );
    assert!(repaired.contains("Return Value: `Result<u32, String>`"));
    session.finish();
}

#[test]
fn composable_audit_groups_wrapped_entries_and_flags_metadata_tokens() {
    let tmp = schema_repo(
        "kotlin-app",
        "kotlin-app/comment-structures/features/_template/presentation/screens/composable.toml",
    );
    let repo = tmp.path();
    let file = "android/feature/loans/presentation/screens/BorrowScreen.kt";
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let text = r#"/**
 * Purpose: {purpose}
 * Parameters:
 * - `onEvent: (RenewalDetailUiEvent) -> Unit`: the single intent channel, stable because the Route
 *   remembers it
 * - `modifier: Modifier`: the caller's layout modifier, applied to the root surface last
 * Recomposition:
 * Skippable: the state is @Immutable with ImmutableList fields and the callback is stable.
 * The hold progress is a deferred read, so the indicator redraws without recomposing the screen.
 * Created_by: {developer.name}
 * Created_on: {DD-MMM-YYYY}
 */
internal @Composable fun BorrowScreen(onEvent: (RenewalDetailUiEvent) -> Unit, modifier: Modifier) {}
"#;
    let args =
        json!({"action":"audit","target":"kotlin-app","paths":[file],"symbol_kind":"composable"});
    write_file(&repo.join(file), text);
    let report = tool_payload(&session.call("hachi_docs", args.clone()));
    assert_eq!(report["coverage"]["matched"], 1);
    let findings = report["findings"].as_array().unwrap();
    for label in ["Created_by", "Created_on", "Purpose"] {
        assert!(
            findings
                .iter()
                .any(|f| f["code"] == "placeholder" && f["detail"] == label),
            "{findings:?}"
        );
    }
    assert!(
        findings.iter().all(|f| f["code"] != "invalid_section"
            && f["code"] != "unknown_parameter"
            && f["code"] != "missing_parameter"),
        "{findings:?}"
    );
    for marker in ["-", "*", "+"] {
        write_file(
            &repo.join(file),
            &text.replace(
                "- `modifier: Modifier`: the caller's layout modifier, applied to the root surface last",
                &format!("{marker} `modifier`: the actual item to be removed from storage today"),
            ),
        );
        let report = tool_payload(&session.call("hachi_docs", args.clone()));
        assert!(
            report["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "invalid_section"
                    && f["detail"].as_str().unwrap().starts_with("Parameters"))
        );
    }
    session.finish();
}

#[test]
fn parameter_repair_removes_obsolete_blocks_and_keeps_flush_left_notes() {
    let tmp = schema_repo(
        "rust-backend",
        "rust-backend/comment-structures/modules/_template/application/transformation/mappers/function.toml",
    );
    let repo = tmp.path();
    let file = "backend/crates/loans/application/src/transformation/mappers/items.rs";
    let current = "/// - `item`: Loan ID.\n/// `None` means the loan was closed.\n/// note: keep the receipt.\n";
    let obsolete = "/// - `old`: Loan reference.\n///   note: this was populated by old clients.\n///   A second line.\n";
    write_file(
        &repo.join(file),
        &format!("/// Parameters:\n{obsolete}{current}pub fn count(item: u8) -> u8 {{ item }}\n"),
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","action":"repair-preview","paths":[file]}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        output.starts_with(&format!("/// Parameters:\n{current}")),
        "{output}"
    );
    assert!(!output.contains("old") && !output.contains("second line"));

    let plain = "/// Parameters:\n/// item: Loan ID.\n/// count: Loan count.\n/// note: keep the receipt.\n";
    write_file(
        &repo.join(file),
        &format!("{plain}pub fn count(item: u8, count: u8) -> u8 {{ item + count }}\n"),
    );
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"rust-backend","action":"repair-preview","paths":[file]}),
    );
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        output.starts_with(plain) && !output.contains("`count`:"),
        "{output}"
    );
    session.finish();
}

#[test]
fn parameter_repair_keeps_notes_after_removed_entries_and_finds_bare_obsolete_names() {
    let tmp = schema_repo(
        "rust-backend",
        "rust-backend/comment-structures/modules/_template/application/transformation/mappers/function.toml",
    );
    let repo = tmp.path();
    let file = "backend/crates/loans/application/src/transformation/mappers/items.rs";
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let note = "/// note: keep this customer policy.\n///   billing: keep secondary policy.\n/// https://example.test/loans\n";
    for (before, after) in [
        (
            "/// item: See [policy].\n/// [policy]: https://example.test/customer-policy\n/// old: Obsolete.\n".to_owned(),
            "/// item: See [policy].\n/// [policy]: https://example.test/customer-policy\n".to_owned(),
        ),
        (
            format!("/// - `old`: Loan reference.\n{note}/// - `item`: Loan ID.\n"),
            format!("{note}/// - `item`: Loan ID.\n"),
        ),
        (
            format!("/// item: Loan ID.\n/// old: Obsolete argument.\n{note}"),
            format!("/// item: Loan ID.\n{note}"),
        ),
        (
            format!("/// old: Obsolete argument.\n{note}/// item: Loan ID.\n"),
            format!("{note}/// item: Loan ID.\n"),
        ),
    ] {
        write_file(
            &repo.join(file),
            &format!("/// Parameters:\n{before}pub fn count(item: u8) -> u8 {{ item }}\n"),
        );
        let plan = preview(
            &mut session,
            repo,
            "hachi_docs",
            json!({"target":"rust-backend","action":"repair-preview","paths":[file]}),
        );
        let output = plan["operations"][0]["content"].as_str().unwrap();
        assert!(
            output.starts_with(&format!("/// Parameters:\n{after}")),
            "{output}"
        );
        assert!(!output.contains("old"));
    }
    session.finish();
}

#[test]
fn doxygen_status_codes_are_valid_for_host_and_native_functions() {
    for schema in [
        "c-lib/comment-structures/modules/_template/examples/hosts/function.toml",
        "c-lib/comment-structures/modules/_template/native/headers/function.toml",
    ] {
        let tmp = schema_repo("c-lib", schema);
        let repo = tmp.path();
        let doc: toml::Value = fs::read_to_string(real_stack_root().join(schema))
            .unwrap()
            .parse()
            .unwrap();
        let source = doc["examples"]["complete"]
            .as_str()
            .unwrap()
            .replace("{PROJECT}", "LIBRARY")
            .replace("{example}", "loan_host")
            .replace("{c_prefix}", "loans")
            .replace("{C_PREFIX}", "LOANS")
            .replace("{feature}", "scan")
            .replace("{sdk_version}", "1.0");
        write_file(&repo.join("loans.h"), &source);
        let mut session = McpSession::spawn(|cmd| {
            cmd.current_dir(repo);
        });
        let report = tool_payload(&session.call(
            "hachi_docs",
            json!({"target":"c-lib","action":"audit","paths":["loans.h"]}),
        ));
        assert_eq!(report["coverage"]["matched"], 1, "{schema}: {report}");
        assert_eq!(report["findings"], json!([]), "{schema}");
        session.finish();
    }
}

#[test]
fn output_only_doxygen_parameters_do_not_create_an_input_section() {
    let tmp = schema_repo(
        "c-lib",
        "c-lib/comment-structures/modules/_template/native/headers/function.toml",
    );
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let param = "@param[out] state Filled with a valid initial state.";
    write_file(
        &repo.join("loans.h"),
        &format!("/**\n * {param}\n */\nvoid state_init(void *state);\n"),
    );
    let plan = preview(
        &mut session,
        repo,
        "hachi_docs",
        json!({"target":"c-lib","action":"repair-preview","paths":["loans.h"]}),
    );
    assert_eq!(plan["coverage"]["matched"], 1);
    let content = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        content.contains(param) && !content.contains("Parameters:"),
        "{content}"
    );
    session.finish();
}

#[test]
fn doxygen_directions_and_callback_sections_survive_repair() {
    let schema = "c-lib/comment-structures/modules/_template/abi/callbacks/typedef.toml";
    let tmp = schema_repo("c-lib", schema);
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let args = json!({"target":"c-lib","action":"repair-preview","paths":["loans.h"]});
    let params = " * @param [in] name Borrower name used for the printed receipt.\n * @param [out] count Number of active loans.\n * @param [in,out] total Running total.\n * @param[in] id Library ID.\n";
    write_file(
        &repo.join("loans.h"),
        &format!("/**\n{params} */\nint run(const char*name, int*count, int*total, int id);\n"),
    );
    let plan = preview(&mut session, repo, "hachi_docs", args.clone());
    let output = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        output.contains(params) && !output.contains("[description]"),
        "{output}"
    );

    let schema: toml::Value = fs::read_to_string(real_stack_root().join(schema))
        .unwrap()
        .parse()
        .unwrap();
    for example in ["report_only", "request_response"] {
        let source = schema["examples"][example]
            .as_str()
            .unwrap()
            .replace("{c_prefix}", "loans")
            .replace("{C_PREFIX}", "LOANS")
            .replace("{sdk_version}", "1.0");
        write_file(&repo.join("loans.h"), &source);
        let plan = preview(&mut session, repo, "hachi_docs", args.clone());
        assert_eq!(plan["coverage"]["matched"], 1);
        assert_eq!(plan["findings"], json!([]), "{example}");
        assert_eq!(plan["operations"][0]["action"], "noop");
    }
    session.finish();
}

#[test]
fn audit_distinguishes_route_parameters_from_template_fields() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let args = json!({"target":"rust-backend","action":"audit","paths":["loans.rs"]});
    for (purpose, expected) in [
        ("Handles requests to (GET /loans/{id}).", false),
        ("See PATCH /loans/{loan_id}/items/{id} for {purpose}.", true),
        ("Handles requests to `GET /loans/{id}`.", false),
        ("See `https://example.test/loans/{id}?page={page}`.", false),
        ("Handles `/loans/{id}` for {developer.name}.", true),
    ] {
        write_file(
            &repo.join("loans.rs"),
            &format!("/// Purpose: {purpose}\npub fn show() {{}}\n"),
        );
        let report = tool_payload(&session.call("hachi_docs", args.clone()));
        assert_eq!(
            report["findings"].as_array().unwrap().len(),
            usize::from(expected),
            "{report}"
        );
        if expected {
            assert_eq!(report["findings"][0]["code"], "placeholder");
        }
    }
    session.finish();
}
