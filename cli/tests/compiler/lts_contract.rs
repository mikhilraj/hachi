use super::*;
use shared_serialization_infrastructure::serde_json;
use std::collections::{BTreeMap, BTreeSet};

const REVISIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];

fn request(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":100,"method":method,"params":params})
}

fn session(repo: &Path, version: &str, capability: Option<Value>) -> McpSession {
    let mut s = McpSession::spawn_uninitialized(|cmd| {
        cmd.current_dir(repo);
    });
    let mut params = init_params(version);
    if let Some(form) = capability {
        params["capabilities"]["elicitation"] = form;
    }
    let init = s.request(request("initialize", params));
    assert_eq!(init["result"]["protocolVersion"], version);
    s
}

fn names(list: &str) -> BTreeSet<&str> {
    list.split_ascii_whitespace().collect()
}

fn keys(value: &Value) -> BTreeSet<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn tools_prompts_and_workflow_envelope() {
    let documented = include_str!("../../../README.md")
        .lines()
        .filter_map(|line| {
            let mut cells = line.strip_prefix('|')?.split('|').map(str::trim);
            let name = cells.next()?.strip_prefix('`')?.strip_suffix('`')?;
            name.starts_with("hachi_").then_some((name, cells.next()?))
        })
        .collect::<BTreeMap<_, _>>();
    let tmp = workflow_repo();
    let repo = tmp.path();
    let stack = repo.join(".code-generation-config/stack/rust-backend");
    write_file(
        &stack.join("folder-structures/domain/models/entities.toml"),
        "[paths]\napp_path='crates/{module}/domain/src/models/entities'\n[files]\nmain_file='{name}.rs'\n",
    );
    write_file(
        &stack.join("code-structures/rust/modules/_template/domain/models/entities.toml"),
        "[metadata]\nrust_type='struct'\n",
    );
    // Provide a minimal catalog fixture + kernel-domain marker so hachi_blocks_* tools run end-to-end.
    let stack_root = repo.join(".code-generation-config/stack");
    write_file(
        &stack_root.join("catalog/index.toml"),
        include_str!("../../../catalog/index.toml"),
    );
    write_file(
        &stack_root.join("catalog/blocks/rust-clock.toml"),
        include_str!("../../../catalog/blocks/rust-clock.toml"),
    );
    for (name, body) in [
        (
            "copy_adapters_mod.rs",
            include_str!("../../../catalog/templates/rust-clock/copy_adapters_mod.rs"),
        ),
        (
            "copy_facade.rs",
            include_str!("../../../catalog/templates/rust-clock/copy_facade.rs"),
        ),
        (
            "copy_kernel_facade.rs",
            include_str!("../../../catalog/templates/rust-clock/copy_kernel_facade.rs"),
        ),
        (
            "copy_lib.rs",
            include_str!("../../../catalog/templates/rust-clock/copy_lib.rs"),
        ),
        (
            "ref_adapters_mod.rs",
            include_str!("../../../catalog/templates/rust-clock/ref_adapters_mod.rs"),
        ),
        (
            "ref_facade.rs",
            include_str!("../../../catalog/templates/rust-clock/ref_facade.rs"),
        ),
        (
            "ref_kernel_facade.rs",
            include_str!("../../../catalog/templates/rust-clock/ref_kernel_facade.rs"),
        ),
        (
            "ref_lib.rs",
            include_str!("../../../catalog/templates/rust-clock/ref_lib.rs"),
        ),
    ] {
        write_file(
            &stack_root.join(format!("catalog/templates/rust-clock/{name}")),
            body,
        );
    }
    write_file(
        &repo.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &repo.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        "pub struct Timestamp(i64);\nimpl Timestamp {\n    pub const fn from_unix_millis(millis: i64) -> Self { Self(millis) }\n    pub const fn as_unix_millis(&self) -> i64 { self.0 }\n}\npub trait Clock: Send + Sync {\n    fn now(&self) -> Timestamp;\n}\n",
    );
    write_file(
        &repo.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../contracts/crates/shared/kernel/domain\" }\n",
    );
    init_review_repo(repo);
    review_revision(repo, None);
    let target = "rust-backend";
    let path = "rust-backend/src/lib.rs";
    let envelope = names(
        "schema_version token workflow scope snapshot_id contract_fingerprint status phase facts obligations blanks next_step error_code budget",
    );
    for version in REVISIONS {
        let mut s = session(repo, version, None);
        let listed = s.request(request("prompts/list", json!({})));
        let prompts = listed["result"]["prompts"].as_array().unwrap();
        assert_eq!(prompts.len(), 4);
        for (name, required, optional) in [
            ("hachi_model_product", "", "goal repo_dir"),
            ("hachi_implement_feature", "feature", "target repo_dir"),
            ("hachi_add_module", "module target", "repo_dir"),
            ("hachi_review_changes", "", "base_ref repo_dir"),
        ] {
            let prompt = prompts.iter().find(|p| p["name"] == name).unwrap();
            let args = prompt["arguments"].as_array().unwrap();
            for (flag, expected) in [(true, required), (false, optional)] {
                let actual = args
                    .iter()
                    .filter(|a| a["required"] == flag)
                    .map(|a| a["name"].as_str().unwrap())
                    .collect::<BTreeSet<_>>();
                assert_eq!(actual, names(expected), "{name}");
            }
            assert_eq!(args.len(), names(required).len() + names(optional).len());
        }
        let list = s.request(request("tools/list", json!({})));
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 29);
        assert_eq!(documented.len(), tools.len(), "README tool list");
        assert_eq!(tools[24]["annotations"]["openWorldHint"], false);
        assert_eq!(tools[23]["annotations"]["openWorldHint"], false);
        let mut token = Value::Null;
        // Required keys, optional keys (besides common guidance), and a successful call.
        let cases = [
            (
                "hachi_project_context",
                "repo_path",
                "",
                json!({"repo_path":repo}),
            ),
            (
                "hachi_list_rules",
                "repo_path",
                "category limit offset query target",
                json!({"repo_path":repo}),
            ),
            (
                "hachi_get_rule",
                "repo_path target rule_id",
                "",
                json!({"repo_path":repo,"target":target,"rule_id":"routes"}),
            ),
            (
                "hachi_get_folder_structure",
                "repo_path target",
                "category",
                json!({"repo_path":repo,"target":target}),
            ),
            (
                "hachi_get_template",
                "repo_path target",
                "path",
                json!({"repo_path":repo,"target":target}),
            ),
            (
                "hachi_get_compliance_checklist",
                "repo_path target",
                "category query",
                json!({"repo_path":repo,"target":target}),
            ),
            (
                "hachi_task_pack",
                "repo_dir task",
                "category files max_bytes target",
                json!({"repo_dir":repo,"task":"routes"}),
            ),
            (
                "hachi_expand_sections",
                "ids repo_dir",
                "max_bytes snapshot_id",
                json!({"repo_dir":repo,"ids":["rust-backend:design-rules/_cross_cutting/layer-dependencies.toml#/rule"]}),
            ),
            (
                "hachi_run_gates",
                "repo_path gate",
                "",
                json!({"repo_path":repo,"gate":"boundaries"}),
            ),
            (
                "hachi_check_file",
                "repo_dir path",
                "max_bytes",
                json!({"repo_dir":repo,"path":path}),
            ),
            (
                "hachi_review_diff",
                "repo_dir",
                "base_ref include_untracked max_bytes",
                json!({"repo_dir":repo}),
            ),
            (
                "hachi_impact",
                "repo_dir",
                "contract max_bytes max_depth paths rule target",
                json!({"repo_dir":repo,"target":target}),
            ),
            (
                "hachi_audit",
                "",
                "feature format from module path paths repo_dir scope target to",
                json!({}),
            ),
            (
                "hachi_trace",
                "",
                "contract feature module path repo_dir rule symbol target",
                json!({"target":target}),
            ),
            (
                "hachi_apply_plan",
                "plan",
                "approve expected_contract_fingerprint expected_snapshot_id repo_dir",
                json!({"plan":{"operations":[]}}),
            ),
            (
                "hachi_resolve_contract",
                "",
                "contract feature repo_dir target",
                json!({}),
            ),
            (
                "hachi_inspect_artifacts",
                "",
                "include_comments include_symbols paths repo_dir scope target",
                json!({"paths":[path]}),
            ),
            (
                "hachi_finalize_product",
                "",
                "contract feature repo_dir target",
                json!({}),
            ),
            (
                "hachi_scaffold",
                "kind",
                "feature license name output_dir repo_dir target",
                json!({"target":target,"kind":"module","name":"loans"}),
            ),
            (
                "hachi_render_artifact",
                "target template_path mode output_path",
                "repo_dir substitutions",
                json!({"target":target,"template_path":"rust/modules/_template/domain/models/entities.toml","mode":"skeleton","output_path":"loan.rs"}),
            ),
            (
                "hachi_docs",
                "target action",
                "paths repo_dir symbol_kind",
                json!({"target":target,"action":"audit","paths":[path]}),
            ),
            (
                "hachi_workflow_start",
                "workflow scope",
                "artifact_path base_ref goal max_bytes module repo_dir target",
                json!({"workflow":"contracts","scope":"repository"}),
            ),
            (
                "hachi_workflow_step",
                "token event",
                "base_ref inputs max_bytes",
                json!({"event":"status"}),
            ),
            (
                "hachi_export_clean",
                "repo_dir output_dir",
                "approve author_email author_name git_init tag",
                json!({"repo_dir":repo,"output_dir":repo.with_extension("export")}),
            ),
            (
                "hachi_check_commits",
                "repo_dir",
                "action base_ref count message",
                json!({"repo_dir":repo,"action":"guidelines"}),
            ),
            (
                "hachi_blocks_search",
                "repo_dir",
                "cache_dirs cursor extra_catalogs features installable_only language layer licenses limit max_bytes mode msrv provider query role target",
                json!({"repo_dir":repo,"query":"clock"}),
            ),
            (
                "hachi_blocks_show",
                "id repo_dir",
                "cache_dirs extra_catalogs",
                json!({"repo_dir":repo,"id":"rust-clock"}),
            ),
            (
                "hachi_blocks_install",
                "id repo_dir target",
                "cache_dirs coordinate_upgrades extra_catalogs features licenses mode msrv plan_sha256 reference_git_url reference_source workspace_root",
                json!({"repo_dir":repo,"id":"rust-clock","target":"rust-backend"}),
            ),
            (
                "hachi_blocks_verify",
                "repo_dir",
                "cache_dirs extra_catalogs",
                json!({"repo_dir":repo}),
            ),
        ];
        assert_eq!(cases.len(), tools.len());
        for (tool, (name, required, optional, mut args)) in tools.iter().zip(cases) {
            assert_eq!(tool["name"], name, "{version} tool order");
            let workflow = name.starts_with("hachi_workflow_");
            let destructive = matches!(name, "hachi_run_gates" | "hachi_apply_plan");
            let read = !workflow && !destructive && name != "hachi_export_clean";
            let mode = if workflow {
                "Stateful"
            } else if read {
                "Yes"
            } else {
                "No"
            };
            assert_eq!(documented.get(name), Some(&mode), "README mode for {name}");
            for (key, want) in [
                ("readOnlyHint", read),
                ("destructiveHint", destructive),
                ("idempotentHint", read),
            ] {
                assert_eq!(tool["annotations"][key], want, "{name} {key}");
            }
            let schema = &tool["inputSchema"];
            assert_eq!(schema["additionalProperties"], false, "{name}");
            let required_keys = schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<BTreeSet<_>>();
            assert_eq!(required_keys, names(required), "{name}");
            let mut properties = names(required);
            properties.extend(names(optional));
            if !workflow {
                properties.extend(["guide", "token"]);
            }
            assert_eq!(keys(&schema["properties"]), properties, "{name}");
            // The original query and gate tools have always returned text only.
            let structured = version >= "2025-06-18" && !properties.contains("repo_path");
            assert_eq!(tool.get("outputSchema").is_some(), structured, "{name}");
            if name == "hachi_workflow_step" {
                args["token"] = token.clone();
            }
            let response = s.call(name, args);
            let data = tool_payload(&response);
            assert_eq!(
                response["result"].get("structuredContent"),
                structured.then_some(&data),
                "{version} {name}"
            );
            if structured {
                assert_eq!(tool["outputSchema"]["type"], "object");
            }
            if workflow {
                assert_eq!(keys(&data), envelope);
                assert_eq!(data["schema_version"], "hachi.agent/v1");
                assert_eq!(data["workflow"], "contracts");
                assert_eq!(data["scope"], "repository");
                assert_eq!(data["budget"]["used_bytes"], tool_text(&response).len());
                if token.is_null() {
                    token = data["token"].clone();
                }
                assert!(token.is_string());
                assert_eq!(data["token"], token);
            } else {
                assert!(data.get("guidance").is_none(), "{name}");
            }
        }
        let guided = tool_payload(&s.call(
            "hachi_project_context",
            json!({"repo_path":repo,"guide":true,"token":token}),
        ));
        assert_eq!(guided["guidance"]["token"], token);
        assert_eq!(guided["guidance"]["schema_version"], "hachi.agent/v1");
        s.finish();
    }
}

#[test]
fn progress_and_form_negotiation() {
    let tmp = workflow_repo();
    for version in REVISIONS {
        for (capability, form) in [
            (Some(json!({"form":{}})), true),
            (Some(json!({"url":{}})), false),
            (None, false),
        ] {
            let mut s = session(tmp.path(), version, capability);
            for token in [None, Some(json!("p")), Some(json!(-3))] {
                let mut params = json!({"name":"hachi_docs","arguments":{"target":"rust-backend","action":"audit","paths":["rust-backend/src/lib.rs"]}});
                if let Some(t) = &token {
                    params["_meta"] = json!({"progressToken":t});
                }
                let mut frame = s.request(request("tools/call", params));
                if let Some(t) = token {
                    for progress in [0, 2] {
                        assert_eq!(frame["method"], "notifications/progress");
                        assert!(frame.get("id").is_none());
                        assert_eq!(frame["params"]["progressToken"], t);
                        assert_eq!(frame["params"]["progress"], progress);
                        assert_eq!(frame["params"]["total"], 2);
                        let mut line = String::new();
                        s.reader.read_line(&mut line).unwrap();
                        frame = serde_json::from_str(&line).unwrap();
                    }
                }
                assert_eq!(frame["id"], 100);
                let data = tool_payload(&frame);
                let supported = form && version >= "2025-06-18";
                assert_eq!(data["elicitation_supported"], supported);
                assert_eq!(data.get("elicitation_schema").is_some(), supported);
                assert!(data["next_questions"][0]["prompt"].is_string());
                if supported {
                    assert_eq!(
                        data["elicitation_schema"]["properties"]["answer_1"]["description"],
                        data["next_questions"][0]["prompt"]
                    );
                }
            }
            s.finish();
        }
    }
}

#[test]
fn released_consumer_files_accept_additive_fields() {
    // The example changed module membership and extended its inventory in
    // 0.10.1. These sections stayed identical through 0.14.0.
    for version in [
        "v0.10.0", "v0.10.1", "v0.11.0", "v0.12.0", "v0.13.0", "v0.14.0",
    ] {
        let tmp = workflow_repo();
        let repo = tmp.path();
        let app = repo.join(".code-generation-config");
        write_file(
            &app.join("stack/_cross_target/folder-structures/repo.toml"),
            include_str!("../../../_cross_target/folder-structures/repo.toml"),
        );
        let url = "https://example.org/hachi.git";
        let features = if version == "v0.10.0" {
            json!(["LF-01"])
        } else {
            json!(["LF-02", "LF-03"])
        };
        let mut s = McpSession::spawn(|cmd| {
            cmd.current_dir(repo)
                .env("HACHI_LOCAL_PATH", app.join("stack"));
        });
        for extra in ["", "future_field = { enabled = true }"] {
            let manifest = app.join("hachi.toml");
            write_file(
                &manifest,
                &format!("[hachi]\nrepo='{url}'\nversion='{version}'\n{extra}\n"),
            );
            let pin = read_manifest(&manifest).unwrap();
            assert_eq!(pin.version, version);
            assert_eq!(pin.repo, url);
            write_file(
                &app.join("config/project.toml"),
                &format!(
                    "[project]\nname='samplelib'\ndisplay_name='Sample Library'\nenv_prefix='SAMPLELIB'\nc_prefix='samplelib'\nkotlin_base_package='org.example.samplelib'\n{extra}\n"
                ),
            );
            write_file(
                &app.join("product/product.toml"),
                &format!(
                    "[targets]\nactive=['_cross_target','rust-backend','kotlin-sdk']\n{extra}\n[[modules]]\nname='accession'\ntarget='kotlin-sdk'\nphase=1\nlayers=['domain','application','infrastructure','api']\nroles=['permission-module']\nfeatures={features}\n{extra}\n"
                ),
            );
            let inventory = if version == "v0.10.0" {
                ""
            } else {
                "[examples.rust]\nrust-sdk='type QueueError = GatewayError;'\n"
            };
            write_file(
                &app.join("product/contracts/contract-inventory.toml"),
                &format!(
                    "[api_domain.enums]\nfiles=['loan_status.rs','loan_kind.rs','lending_category.rs']\n{extra}\n{inventory}"
                ),
            );
            write_file(
                &app.join("product/contracts/routes.toml"),
                &format!(
                    "id='routes'\ndomain='Lending'\nproducer='rust-backend'\nconsumers=['kotlin-sdk']\n{extra}\n"
                ),
            );
            let ctx = tool_payload(&s.call("hachi_project_context", json!({"repo_path":repo})));
            assert_eq!(ctx["identity"]["name"], "samplelib");
            assert_eq!(ctx["identity"]["display_name"], "Sample Library");
            assert_eq!(ctx["identity"]["env_prefix"], "SAMPLELIB");
            assert_eq!(ctx["identity"]["c_prefix"], "samplelib");
            assert_eq!(
                ctx["active_targets"],
                json!(["_cross_target", "rust-backend", "kotlin-sdk"])
            );
            let module = &ctx["modules"][0];
            assert_eq!(module["name"], "accession");
            assert_eq!(module["features"], features);
            assert_eq!(module["roles"], json!(["permission-module"]));
            assert_eq!(
                module["layers"],
                json!(["domain", "application", "infrastructure", "api"])
            );
            let contracts = tool_payload(&s.call("hachi_resolve_contract", json!({})));
            assert_eq!(contracts["producers"], json!(["rust-backend"]));
            assert_eq!(contracts["consumers"], json!(["kotlin-sdk"]));
            assert!(
                contracts["contracts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|c| c["id"] == "contract-inventory")
            );
        }
        s.finish();
    }
}

#[test]
fn upgrade_history_selects_each_transition_once() {
    let stack = include_str!("../../../STACK.md");
    let releases = [
        "0.9.0", "0.10.0", "0.10.1", "0.11.0", "0.12.0", "0.13.0", "0.14.0", "1.0.0",
    ];
    let mut expected = vec![];
    for pair in releases.windows(2) {
        let notes = extract_upgrade_notes(stack, pair[0], pair[1]);
        assert_eq!(notes.len(), 1, "{pair:?}");
        assert!(notes[0].starts_with(&format!("## Upgrading from {}\n", pair[0])));
        assert!(notes[0].contains(pair[1]));
        expected.extend(notes);
    }
    assert_eq!(extract_upgrade_notes(stack, "v0.9.0", "v1.0.0"), expected);
    assert!(extract_upgrade_notes(stack, "v1.0.0", "v1.0.0").is_empty());
}

#[test]
fn release_pin_selects_the_same_upgrade_notes_with_or_without_a_cached_stack() {
    let tmp = TempDir::new("upgrade-cache");
    let (url, _, _) = create_fixture_stack_repo(tmp.path(), "origin", "history");
    let origin = tmp.path().join("origin");
    for (tag, text) in [
        ("v0.14.0", "# The reusable stack\n\nStack version 0.10.0.\n"),
        ("v1.0.0", include_str!("../../../STACK.md")),
    ] {
        write_file(&origin.join("STACK.md"), text);
        run_git(&origin, &["commit", "-q", "-am", tag]);
        run_git(&origin, &["tag", tag]);
    }
    let upgrade = |warm: bool| {
        let app = tmp.path().join("app");
        write_pin(&app, &url, "v0.14.0");
        let run = |args: &[&str]| {
            let out = hachi_cmd(&app)
                .env(
                    "HACHI_CACHE_DIR",
                    tmp.path().join(if warm { "warm" } else { "cold" }),
                )
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap()
        };
        if warm {
            run(&["fetch"]);
        }
        run(&["upgrade", "v1.0.0", "--no-check"])
    };
    let cold = upgrade(false);
    assert_eq!(upgrade(true), cold);
    assert!(
        cold.contains("=== STACK.md upgrade notes (0.14.0 -> 1.0.0) ==="),
        "{cold}"
    );
    assert_eq!(cold.matches("## Upgrading from ").count(), 1);
    for term in [
        "## Upgrading from 0.14.0",
        "Swift",
        "`skeleton`",
        "`swift-sdk`",
        "`missing_layer`",
    ] {
        assert!(cold.contains(term), "{cold}");
    }
}

#[test]
fn connection_retains_the_64_most_recently_used_workflows() {
    let tmp = workflow_repo();
    let mut s = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    let start = |s: &mut McpSession| {
        tool_payload(&s.call(
            "hachi_workflow_start",
            json!({"workflow":"contracts","scope":"repository"}),
        ))["token"]
            .clone()
    };
    let tokens: Vec<_> = (0..64).map(|_| start(&mut s)).collect();
    assert_eq!(
        workflow_event(&mut s, &tokens[0], "status")["token"],
        tokens[0]
    );
    let newest = start(&mut s);
    let evicted = s.call(
        "hachi_workflow_step",
        json!({"event":"status","token":tokens[1]}),
    );
    assert_eq!(evicted["error"]["code"], -32602);
    for token in [&tokens[0], &newest] {
        assert_eq!(workflow_event(&mut s, token, "status")["token"], *token);
    }
    s.finish();
}

#[test]
fn apply_checks_the_preconditions_supplied_by_the_caller() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let mut s = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let file = "rust-backend/src/lib.rs";
    let plan = tool_payload(&s.call(
        "hachi_docs",
        json!({"action":"repair-preview","target":"rust-backend","paths":[file]}),
    ));
    assert!(plan["operations"][0]["pre_sha256"].is_string());
    assert!(plan["snapshot_id"].is_string());
    assert!(plan["contract_fingerprint"].is_string());
    let mut apply = |plan: &Value, approve: bool| {
        s.call("hachi_apply_plan", json!({"plan":plan,"approve":approve}))["result"]["structuredContent"].clone()
    };
    let custom =
        json!({"operations":[{"action":"update","path":file,"content":"pub mod items;\n"}]});
    assert_eq!(apply(&custom, false)["dry_run"], true);
    write_file(&repo.join(file), "pub mod changed;\n");
    assert_eq!(apply(&plan, true)["code"], "PRECONDITION_FAILED");
    write_file(
        &repo.join(".code-generation-config/product/contracts/routes.toml"),
        "id='routes'\nproducer='rust-backend'\ndomain='Loans'\n",
    );
    assert_eq!(apply(&plan, true)["code"], "STALE_PLAN");
    assert_eq!(
        fs::read_to_string(repo.join(file)).unwrap(),
        "pub mod changed;\n"
    );
    assert_eq!(apply(&custom, true)["status"], "applied");
    assert_eq!(
        fs::read_to_string(repo.join(file)).unwrap(),
        "pub mod items;\n"
    );
    s.finish();
}
