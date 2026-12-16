use super::*;
use sha2::{Digest, Sha256};

const TARGETS: [&str; 5] = [
    "_cross_target",
    "rust-backend",
    "rust-sdk",
    "kotlin-sdk",
    "kotlin-app",
];

fn preview(session: &mut McpSession, repo: &Path, name: &str, args: Value) -> Value {
    let call = |s: &mut McpSession| tool_payload(&s.call(name, args.clone()));
    let plan = call(session);
    assert_eq!(plan, call(session), "nondeterministic {name}");
    assert_eq!(plan["schema_version"], "hachi.change_plan/v1");
    assert_eq!(plan["idempotent"], true);
    let ops = plan["operations"].as_array().unwrap();
    assert!(
        ops.windows(2)
            .all(|ops| ops[0]["path"].as_str() < ops[1]["path"].as_str())
    );
    for op in ops {
        let dest = repo.join(op["path"].as_str().unwrap());
        let hash = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
        let prior = fs::read(&dest).ok();
        assert_eq!(op["pre_sha256"], json!(prior.as_deref().map(hash)));
        let text = op["content"].as_str().unwrap();
        assert_eq!(op["post_sha256"], hash(text.as_bytes()));
        assert!(!op["provenance"].as_array().unwrap().is_empty());
        if op["action"] != "noop" {
            assert!(op["diff"].as_str().unwrap().starts_with("--- "));
            write_file(&dest, text);
        }
        if dest.extension().is_some_and(|ext| ext == "toml") {
            text.parse::<toml::Value>().unwrap();
        }
    }
    let repeated = call(session);
    assert_eq!(repeated["summary"]["create"], 0);
    assert_eq!(repeated["summary"]["update"], 0);
    assert!(
        repeated["operations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|op| op["action"] == "noop" && op["diff"] == "")
    );
    plan
}

#[test]
fn library_lf_02() {
    let tmp = TempDir::new("library");
    for dir in TARGETS.into_iter().chain(["examples/library"]) {
        copy_dir_recursive(&real_stack_root().join(dir), &tmp.path().join(dir));
    }
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(&repo);
    });
    let filter = json!({"repo_dir":repo,"feature":"LF-02"});
    let resolution = tool_payload(&session.call("hachi_resolve_contract", filter.clone()));
    assert_eq!(resolution["conflicts"], json!([]));
    assert!(
        resolution["contracts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "kotlin-app-modules")
    );
    assert!(
        resolution["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["target"] == "rust-backend" && b["module"] == "dueback")
    );
    for target in TARGETS {
        assert!(
            resolution["owners"]
                .as_array()
                .unwrap()
                .contains(&json!(target)),
            "{target} {:?}",
            resolution["owners"]
        );
        assert!(
            resolution["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["target"] == target && b["provenance"] != "Unresolved")
        );
    }
    assert!(!resolution["consumers"].as_array().unwrap().is_empty());
    assert!(!resolution["producers"].as_array().unwrap().is_empty());
    let finalized = preview(&mut session, &repo, "hachi_finalize_product", filter);
    assert_eq!(finalized["next_questions"], json!([]));
    // The arbiter ships layouts but no code templates. Exercise its product overlay.
    write_file(
        &repo.join("product/overrides/_cross_target/code-structures/loan.toml"),
        "[metadata]\nrust_type='struct'\n[template]\nname_pattern='{EntityName}'\nvisibility='pub'\n",
    );
    for (target, template) in TARGETS.into_iter().zip([
        "loan.toml",
        "rust/modules/_template/domain/models/entities.toml",
        "rust/modules/_template/domain/models/entities.toml",
        "kotlin/modules/_template/domain/specifications.toml",
        "kotlin/features/_template/presentation/screens.toml",
    ]) {
        let plan = preview(
            &mut session,
            &repo,
            "hachi_scaffold",
            json!({"target":target,"kind":"feature","name":"Borrow","feature":"LF-02"}),
        );
        assert!(plan["summary"]["create"].as_u64().unwrap() > 0, "{target}");
        for mode in ["skeleton", "stub", "complete"] {
            let ext = if target.starts_with("kotlin") {
                "kt"
            } else {
                "rs"
            };
            let args = json!({"target":target,"template_path":template,"mode":mode,"output_path":format!("out/{target}/{mode}.{ext}"),
                "substitutions":{"EntityName":"Loan","Name":"Loan","Screen":"Loan","EntityId":"u32","Module":"Loan","Candidate":"Loan"}});
            let plan = preview(&mut session, &repo, "hachi_render_artifact", args);
            assert!(
                plan["operations"][0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("Loan")
            );
        }
    }
    let file = "backend/crates/dueback/application/src/transformation/mappers/loan.rs";
    let code =
        "pub fn borrow(item: Item, member: Member) -> Result<Loan, Error> {\n    todo!()\n}\n";
    write_file(
        &repo.join(file),
        &format!(
            "/// Purpose: Lend an item.\n/// @param obsolete removed\n/// @returns void\n{code}"
        ),
    );
    let mut args = json!({"target":"rust-backend","paths":[file]});
    let inspection = tool_payload(&session.call("hachi_inspect_artifacts", args.clone()));
    assert_eq!(
        inspection["files"][0]["symbols"][0]["parameters"],
        json!(["item", "member"])
    );
    assert_eq!(inspection["coverage"]["matched"], 1);
    for action in ["schema", "render", "audit"] {
        args["action"] = json!(action);
        let report = tool_payload(&session.call("hachi_docs", args.clone()));
        assert!(!report["schemas"].as_array().unwrap().is_empty());
        if action == "render" {
            assert!(
                report["renderings"][0]["comment"]
                    .as_str()
                    .unwrap()
                    .contains("member")
            );
        }
        if action == "audit" {
            for code in [
                "missing_parameter",
                "unknown_parameter",
                "return_drift",
                "error_drift",
                "missing_section",
            ] {
                assert!(
                    report["findings"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|f| f["code"] == code),
                    "{code}"
                );
            }
        }
    }
    args["action"] = json!("repair-preview");
    let plan = preview(&mut session, &repo, "hachi_docs", args.clone());
    assert_eq!(plan["summary"]["update"], 1);
    let repaired = fs::read_to_string(repo.join(file)).unwrap();
    assert!(repaired.ends_with(code) && repaired.contains("Lend an item."));
    args["action"] = json!("audit");
    let audit = tool_payload(&session.call("hachi_docs", args));
    assert_eq!(audit["findings"], json!([]), "{repaired}");
    session.finish();
}

#[test]
fn contract_diagnostics_and_lossless_completion() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product/contracts");
    let contract = dir.join("routes.toml");
    write_file(
        &contract,
        "# retain\n[contract]\nid='routes'\ndomain='Loans'\n",
    );
    write_file(
        &tmp.path().join(".code-generation-config/stack/stack.toml"),
        "[targets.rust-backend]\nproduces=['routes']\n[targets._cross_target]\nconsumes=['routes']\n",
    );
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let plan = preview(
        &mut session,
        tmp.path(),
        "hachi_finalize_product",
        json!({"contract":"routes"}),
    );
    assert_eq!(plan["summary"]["update"], 1);
    let content = fs::read_to_string(&contract).unwrap();
    assert!(content.starts_with("# retain") && content.contains("rust-backend"));
    write_file(
        &dir.join("other.toml"),
        "id='routes'\nowners=['rust-backend','_cross_target']\nconsumers=['absent']\n",
    );
    write_file(&dir.join("orphan.toml"), "id='alone'\n");
    let r = tool_payload(&session.call("hachi_resolve_contract", json!({})));
    for code in [
        "duplicate_contract",
        "conflicting_owners",
        "undeclared_target",
        "orphan_contract",
        "missing_domain",
        "missing_binding",
    ] {
        assert!(
            r["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["code"] == code),
            "{code} {r}"
        );
    }
    session.finish();
}

#[test]
fn protocol_and_token_validation() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    write_file(
        &repo.join(".code-generation-config/stack/rust-backend/code-structures/a.toml"),
        "[template]\nbody='pub struct {Name};'\n",
    );
    let stack = repo.join(".code-generation-config/stack/rust-backend");
    write_file(
        &stack.join("folder-structures/domain/models/entities.toml"),
        "[paths]\napp_path='crates/{module}/domain/src/models/entities'\n[files]\nmain_file='{name}.rs'\n",
    );
    write_file(
        &stack.join("code-structures/rust/modules/_template/domain/models/entities.toml"),
        "[metadata]\nrust_type='struct'\n",
    );
    for version in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"] {
        let mut session = McpSession::spawn_uninitialized(|c| {
            c.current_dir(repo);
        });
        let request = |method: &str, params: Value| json!({"jsonrpc":"2.0","id":0,"method":method,"params":params});
        session.request(request("initialize", init_params(version)));
        let structured = version >= "2025-06-18";
        let list = session.request(request("tools/list", json!({})));
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 19);
        assert_eq!(
            session.request(request("prompts/list", json!({})))["result"]["prompts"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        let target = "rust-backend";
        let start = tool_payload(&session.call(
            "hachi_workflow_start",
            json!({"workflow":"contracts","scope":"repository"}),
        ));
        let cases = [
            ("hachi_resolve_contract", json!({})),
            ("hachi_finalize_product", json!({})),
            (
                "hachi_inspect_artifacts",
                json!({"paths":["rust-backend/src/lib.rs"]}),
            ),
            ("hachi_docs", json!({"target":target,"action":"schema"})),
            (
                "hachi_render_artifact",
                json!({"target":target,"template_path":"a.toml","mode":"complete","output_path":"new.rs"}),
            ),
            (
                "hachi_scaffold",
                json!({"target":target,"kind":"module","name":"loans"}),
            ),
        ];
        for (name, mut args) in cases.clone() {
            let tool = tools.iter().find(|t| t["name"] == name).unwrap();
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
            assert_eq!(tool.get("outputSchema").is_some(), structured);
            args["guide"] = json!(true);
            args["token"] = start["token"].clone();
            let response = session.call(name, args);
            let data = tool_payload(&response);
            assert_eq!(data["guidance"]["schema_version"], "hachi.agent/v1");
            assert_eq!(
                response["result"].get("structuredContent").is_some(),
                structured
            );
            if structured {
                assert_eq!(data, response["result"]["structuredContent"]);
            }
            assert_eq!(
                session.call(name, json!({"unexpected":true}))["error"]["code"],
                -32602
            );
        }
        for (name, args) in [
            ("hachi_docs", json!({"target":target,"action":"write"})),
            ("hachi_render_artifact", json!({})),
            (
                "hachi_scaffold",
                json!({"target":target,"name":"x","kind":"invalid"}),
            ),
            ("hachi_inspect_artifacts", json!({"paths":["../bad.rs"]})),
        ] {
            assert_eq!(session.call(name, args)["error"]["code"], -32602);
        }
        write_file(
            &repo.join(".code-generation-config/product/contracts/routes.toml"),
            &format!("id='routes'\nversion='{version}'\n"),
        );
        for (name, mut args) in cases {
            args["token"] = start["token"].clone();
            let response = session.call(name, args);
            assert!(
                tool_text(&response).contains("STALE_CONTRACT"),
                "{name} {response}"
            );
        }
        session.finish();
    }
}

#[test]
fn bounded_previews_refuse_unsafe_files() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut session = McpSession::spawn(|c| {
        c.current_dir(repo);
    });
    write_file(
        &repo.join(".code-generation-config/stack/rust-backend/code-structures/model.toml"),
        "[template]\nbody='struct {Name};'\n",
    );
    let render = |file: &str| json!({"target":"rust-backend","mode":"skeleton","template_path":"model.toml","output_path":file});
    for path in [
        "../x.rs",
        "/tmp/x.rs",
        "a\\..\\b",
        "C:\\x.rs",
        "a\0b",
        ".git/config",
    ] {
        assert_eq!(
            session.call("hachi_render_artifact", render(path))["error"]["code"],
            -32602
        );
    }
    let plan = tool_payload(&session.call("hachi_render_artifact", render("./src\\item.rs")));
    assert_eq!(plan["operations"][0]["path"], "src/item.rs");
    assert_eq!(plan["next_questions"][0]["prompt"], "Name");
    assert!(!repo.join("src/item.rs").exists());
    let oversized = " ".repeat(2 * 1024 * 1024 + 1);
    write_file(&repo.join("too_big.rs"), &oversized);
    assert_eq!(
        session.call("hachi_inspect_artifacts", json!({"paths":["too_big.rs"]}))["result"]["isError"],
        true
    );
    assert_eq!(
        session.call("hachi_render_artifact", render("too_big.rs"))["result"]["isError"],
        true
    );
    let mut paths = vec![];
    for i in 0..5 {
        let path = format!("many/{i}.rs");
        write_file(&repo.join(&path), &oversized[1..]);
        paths.push(path);
    }
    assert_eq!(
        session.call("hachi_inspect_artifacts", json!({"paths":paths}))["result"]["isError"],
        true
    );
    #[cfg(unix)]
    {
        let other = TempDir::new("outside");
        write_file(&other.path().join("test.rs"), "pub fn external() {}");
        std::os::unix::fs::symlink(other.path(), repo.join("escape")).unwrap();
        std::os::unix::fs::symlink(other.path().join("test.rs"), repo.join("external.rs")).unwrap();
        for file in ["escape/test.rs", "external.rs"] {
            assert_eq!(
                session.call("hachi_inspect_artifacts", json!({"paths":[file]}))["result"]["isError"],
                true
            );
            assert_eq!(
                session.call("hachi_render_artifact", render(file))["result"]["isError"],
                true
            );
        }
    }
    session.finish();
}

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
        assert!(
            output.contains(unchanged) && output.contains("Parameters:"),
            "{output}"
        );
        if file == "a.rs" {
            assert!(output.starts_with("//! Module notes") && output.contains("keep this detail"));
        }
        if file == "a.py" {
            assert!(output.contains("Display the item."));
        }
        args["action"] = json!("audit");
        let report = tool_payload(&session.call("hachi_docs", args));
        assert_eq!(report["findings"], json!([]), "{output}");
    }
    session.finish();
}
