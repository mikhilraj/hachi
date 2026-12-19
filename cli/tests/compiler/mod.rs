use super::*;
use sha2::{Digest, Sha256};

mod contracts;
mod lts_contract;
mod parity;
mod release;
mod render;
mod scaffold;
mod symbols;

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
        assert!(!op["provenance"].as_array().unwrap().is_empty());
        if op["action"] == "noop" {
            if let Some(text) = op["content"].as_str() {
                assert_eq!(op["post_sha256"], hash(text.as_bytes()));
            } else {
                assert_eq!(op["pre_sha256"], op["post_sha256"]);
            }
        } else {
            let text = op["content"].as_str().unwrap();
            assert_eq!(op["post_sha256"], hash(text.as_bytes()));
            assert!(op["diff"].as_str().unwrap().starts_with("--- "));
            write_file(&dest, text);
            if dest.extension().is_some_and(|ext| ext == "toml") {
                text.parse::<toml::Value>().unwrap();
            }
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

fn library_repo() -> TempDir {
    let tmp = TempDir::new("library");
    for dir in TARGETS.into_iter().chain(["examples/library"]) {
        copy_dir_recursive(&real_stack_root().join(dir), &tmp.path().join(dir));
    }
    tmp
}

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
fn render_compilable_newtype_and_entry_point_and_resolve_elisions() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (template, path, kind, expected, values) in [
        (
            "rust/modules/_template/domain/models/types/identifiers.toml",
            "loan.rs",
            "lib",
            "pub struct LoanId([u8; 16]);",
            json!({"Name":"Loan"}),
        ),
        (
            "rust/composition_root/main.toml",
            "main.rs",
            "bin",
            "fn main() {\n    todo!()\n}",
            json!({}),
        ),
    ] {
        let args = json!({"target":"rust-backend","template_path":template,"mode":"stub","output_path":path,"substitutions":values});
        let plan = preview(&mut session, &repo, "hachi_render_artifact", args);
        assert_eq!(plan["next_questions"], json!([]));
        assert!(
            plan["operations"][0]["content"]
                .as_str()
                .unwrap()
                .contains(expected)
        );
        let result = Command::new("rustc")
            .current_dir(&repo)
            .args([
                "--edition=2024",
                "-D",
                "warnings",
                "--emit=metadata",
                "--crate-type",
                kind,
                path,
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    for template in [
        "rust/composition_root/bootstrap/mod.toml",
        "rust/shared/_template/dependency_owner/tier1_facade.toml",
    ] {
        let result = session.call(
            "hachi_render_artifact",
            json!({"target":"rust-backend","template_path":template,"mode":"stub","output_path":"lib.rs",
                   "substitutions":{"capability":"time","layer":"domain"}}),
        );
        assert_eq!(result["result"]["isError"], true, "{result}");
        assert!(
            tool_text(&result).contains("unsupported Rust template"),
            "{result}"
        );
    }

    for mode in ["complete", "stub"] {
        let mut args = json!({"target":"kotlin-sdk","template_path":"kotlin/modules/_template/application/orchestration/handlers.toml","mode":mode,"output_path":format!("out/{mode}/Handler.kt"),
        "substitutions":{"Verb":"Get","Noun":"Loan","module":"dueback","call":"get","core":"core","CoreContract":"Core","gate":"gate","GateContract":"Gate","mapper":"mapper","Dto":"LoanDto"}});
        let plan = tool_payload(&session.call("hachi_render_artifact", args.clone()));
        for (i, answer) in ["command", "command.id"].iter().enumerate() {
            let key = format!("expression_{}", i + 1);
            assert_eq!(plan["next_questions"][i]["prompt"], key);
            args["substitutions"][&key] = json!(answer);
        }
        let plan = preview(&mut session, &repo, "hachi_render_artifact", args);
        assert_eq!(plan["next_questions"], json!([]));
        let output = plan["operations"][0]["content"].as_str().unwrap();
        assert!(
            output.contains("gate.check(command)")
                && output.contains("core.get(command.id)")
                && !output.contains("...")
        );
    }
    session.finish();
}

#[test]
fn render_preserves_swift_ranges_and_typescript_spread_and_interpolation() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let config = repo.join(".code-generation-config");
    write_file(
        &config.join("stack/_cross_target/folder-structures/repo.toml"),
        "[targets.swift-app]\nstatus='active'\n[targets.react-web]\nstatus='active'\n",
    );
    write_file(
        &config.join("product/product.toml"),
        "[targets]\nactive=['swift-app','react-web']\n",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    for (target, template, output) in [
        (
            "swift-app",
            "swift/core/_template/common/platform.toml",
            "AppInfo.swift",
        ),
        (
            "react-web",
            "typescript/i18n/_template/format_timestamp.toml",
            "formatTimestamp.ts",
        ),
    ] {
        let source = format!("{target}/code-structures/{template}");
        let text = fs::read_to_string(real_stack_root().join(&source)).unwrap();
        write_file(&config.join("stack").join(&source), &text);
        let doc: toml::Value = text.parse().unwrap();
        let plan = preview(
            &mut session,
            repo,
            "hachi_render_artifact",
            json!({"target":target,"template_path":template,"mode":"complete","output_path":output}),
        );
        assert_eq!(plan["next_questions"], json!([]));
        assert_eq!(
            plan["operations"][0]["content"],
            doc["template"]["body"].as_str().unwrap()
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

fn schema_repo(target: &str, schema: &str) -> TempDir {
    let tmp = workflow_repo();
    let config = tmp.path().join(".code-generation-config");
    write_file(
        &config.join("product/product.toml"),
        &format!("[targets]\nactive=['{target}']\n"),
    );
    for path in [
        "_cross_target/folder-structures/repo.toml",
        "_cross_target/comment-structures/_stakeholder_metadata.toml",
        schema,
    ] {
        write_file(
            &config.join("stack").join(path),
            &fs::read_to_string(real_stack_root().join(path)).unwrap(),
        );
    }
    tmp
}

const SERVICE_METHOD: &str =
    "python-worker/comment-structures/python/modules/_template/application/services/method.toml";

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
mod governance;
