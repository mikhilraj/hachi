use super::*;

#[test]
fn library_lf_02() {
    let tmp = library_repo();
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
        if target == "kotlin-app" {
            for suffix in ["Route", "Screen"] {
                let name = format!("Borrow{suffix}");
                let package = "org.example.samplelib.feature.shelving.presentation.screens";
                let file = format!(
                    "android/feature/shelving/src/main/kotlin/{}/{name}.kt",
                    package.replace('.', "/")
                );
                let text = fs::read_to_string(repo.join(&file)).unwrap();
                assert_eq!(
                    text,
                    format!(
                        "package {package}\n\nimport androidx.compose.runtime.Composable\n\n@Composable\ninternal fun {name}() {{\n\n}}\n"
                    )
                );
                let inspection = tool_payload(&session.call(
                    "hachi_inspect_artifacts",
                    json!({"target":target,"paths":[file]}),
                ));
                assert_eq!(inspection["coverage"]["matched"], 2);
                let symbols = inspection["files"][0]["symbols"].as_array().unwrap();
                assert_eq!(symbols[0]["kind"], "file");
                assert!(
                    symbols[0]["schema"]
                        .as_str()
                        .unwrap()
                        .ends_with("screens/file.toml")
                );
                assert_eq!(symbols[1]["annotations"], json!(["Composable"]));
                let audit = tool_payload(&session.call("hachi_docs", json!({"action":"audit","target":target,"paths":[file],"symbol_kind":"composable"})));
                assert_eq!(audit["coverage"]["symbols"], 1);
                assert_eq!(audit["files"][0]["symbols"][0]["name"], name);
                assert!(
                    audit["schemas"][0]["path"]
                        .as_str()
                        .unwrap()
                        .ends_with("screens/composable.toml")
                );
                assert!(audit["coverage"]["drift"].as_u64().unwrap() > 0);
            }
        }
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
    assert!(!repaired.contains("obsolete"));
    assert!(
        plan["next_questions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["prompt"].as_str().unwrap().contains("Created_by"))
    );
    args["action"] = json!("audit");
    let audit = tool_payload(&session.call("hachi_docs", args));
    assert!(
        audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| matches!(f["code"].as_str(), Some("invalid_section" | "placeholder"))),
        "{repaired} {audit}"
    );
    assert!(
        audit["next_questions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["kind"] == "invalid_section"
                && q["prompt"].as_str().unwrap().contains("Purpose"))
    );
    for section in ["Parameters", "Error Handling", "Created_on", "Created_by"] {
        assert!(
            audit["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "placeholder" && f["detail"] == section),
            "{section} {repaired}"
        );
    }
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
        assert_eq!(tools.len(), 25);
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
            for token in [json!(false), json!(1.5), json!([]), json!({}), Value::Null] {
                let params = json!({"name":name,"arguments":args,"_meta":{"progressToken":token}});
                let response = session.request(request("tools/call", params));
                assert_eq!(
                    response["error"]["code"], -32602,
                    "{version} {name} {token}"
                );
            }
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
        for token in [json!("progress"), json!(0), json!(-3)] {
            let params = json!({"name":"hachi_resolve_contract","_meta":{"progressToken":token}});
            assert!(session.request(request("tools/call", params))["result"].is_object());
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
