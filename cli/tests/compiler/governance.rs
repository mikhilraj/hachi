use super::*;

const FILE: &str = "backend/crates/loans/domain/src/models/loan.rs";
const CONTRACT: &str = ".code-generation-config/product/contracts/routes.toml";
const RULE: &str = "rust-backend/design-rules/domain/loan.toml";
const LAYOUT: &str = "rust-backend/folder-structures/domain/models.toml";
const TEMPLATE: &str = "rust-backend/code-structures/rust/loan.toml";

fn repo() -> TempDir {
    let tmp = TempDir::new("governance");
    let root = tmp.path();
    write_legacy_app(root, &[("check_boundaries.sh", "#!/bin/sh\nexit 0\n")]);
    let app = root.join(".code-generation-config");
    let stack = app.join("stack");
    write_file(
        &stack.join("_cross_target/folder-structures/repo.toml"),
        "[targets._cross_target]\nstatus='active'\n[targets.rust-backend]\nroots=['backend/']\n[targets.rust-sdk]\nroots=['sdk/']\n",
    );
    write_file(
        &stack.join(RULE),
        "[metadata]\nrule_id='loan'\nlayer='domain'\n[policy]\nstrict=true\n",
    );
    write_file(
        &stack.join(LAYOUT),
        "[paths]\napp_path='crates/{module}/domain/src/models'\n[files]\nmain_file='{entity}.rs'\n",
    );
    write_file(
        &app.join("product/product.toml"),
        "[targets]\nactive=['rust-backend','rust-sdk']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nphase=1\nlayers=['domain']\nfeatures=['LF-02']\n",
    );
    write_file(
        &app.join("product/features/feature-scope.toml"),
        "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\nname='Borrow'\n[features.owners]\nbackend='loans'\n",
    );
    write_file(
        &root.join(CONTRACT),
        "id='routes'\ndomain='Lending'\nproducer='rust-backend'\nconsumers=['rust-sdk']\nfeature='LF-02'\n",
    );
    write_file(&root.join(FILE), "pub fn borrow(id: u32) {}\n");
    tmp
}

fn call(session: &mut McpSession, root: &Path, tool: &str, mut args: Value) -> Value {
    args["repo_dir"] = json!(root);
    tool_payload(&session.call(tool, args))
}

fn has(report: &Value, code: &str) -> bool {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["code"] == code)
}

#[test]
fn audit_scopes_and_documentation_are_deterministic() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let mut audit = |args| call(&mut s, root, "hachi_audit", args);
    for args in [
        json!({}),
        json!({"scope":"target","target":"rust-backend"}),
        json!({"scope":"module","module":"loans"}),
        json!({"scope":"feature","feature":"LF-02"}),
        json!({"scope":"path","paths":[FILE]}),
    ] {
        let result = audit(args.clone());
        assert_eq!(result, audit(args));
        assert_eq!(
            result["summary"]["by_category"]["documentation"], 2,
            "{result}"
        );
        assert_eq!(result["status"], "drift");
        assert!(has(&result, "missing_comment"));
    }
    let report = audit(json!({"scope":"target","target":"rust-sdk"}));
    assert_eq!(report["summary"]["by_category"]["documentation"], 0);
    let file = "backend/crates/loans/domain/src/other/bad name.rs";
    write_file(&root.join(file), "pub fn other() {}");
    let local = audit(json!({"scope":"path","path":file}));
    assert!(has(&local, "undeclared_file"));
    assert!(
        local["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["path"] == file)
    );
    let sarif = audit(json!({"scope":"path","path":file,"format":"sarif","guide":true}));
    assert_eq!(sarif["version"], "2.1.0");
    let run = &sarif["runs"][0];
    assert_eq!(run["tool"]["driver"]["name"], "hachi");
    assert!(run["properties"]["guidance"].is_object());
    assert_eq!(
        run["results"].as_array().unwrap().len(),
        local["findings"].as_array().unwrap().len()
    );
    for result in run["results"].as_array().unwrap() {
        assert!(result["ruleId"].is_string());
        assert_eq!(result["level"], "warning");
        assert!(
            result["locations"][0]["physicalLocation"]["artifactLocation"]["uri"]
                .as_str()
                .unwrap()
                .ends_with("bad%20name.rs")
        );
    }
    s.finish();
}

#[test]
fn audit_reports_layout_binding_phase_and_override_drift() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    write_file(
        &app.join("product/overrides").join(RULE),
        "[metadata]\nrule_id='former'\n[obsolete]\nvalue=1\n",
    );
    write_file(
        &app.join("product/overrides/rust-backend/design-rules/removed.toml"),
        "[metadata]\noverrides='retired'\n",
    );
    write_file(
        &root.join(CONTRACT),
        "id='routes'\nowners=['rust-backend','rust-sdk']\nconsumers=['missing']\nfeature='unknown'\n",
    );
    write_file(
        &app.join("product/features/feature-scope.toml"),
        "[phases]\nphase_1=[]\nphase_2=['LF-02']\n[[features]]\nid='LF-02'\nphase=2\n",
    );
    write_file(
        &app.join("product/product.toml"),
        "[targets]\nactive=['rust-backend','rust-sdk']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nlayers=['domain','application']\nfeatures=['LF-02']\n[[modules]]\nname='other'\ntarget='rust-sdk'\nlayers=['domain']\n",
    );
    let mut s = McpSession::spawn(|_| {});
    let result = call(&mut s, root, "hachi_audit", json!({}));
    for code in [
        "missing_module",
        "missing_layer",
        "conflicting_owners",
        "undeclared_target",
        "phase_mismatch",
        "stale_feature_binding",
        "missing_stack_rule",
        "stale_override",
        "stale_section",
    ] {
        assert!(has(&result, code), "{code} {result}");
    }
    s.finish();
}

#[test]
fn cli_audit_exit_codes_and_formats() {
    let tmp = repo();
    let root = tmp.path();
    let audit = |args: &[&str], code| {
        let out = hachi_cmd(root).arg("audit").args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?} {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let args = ["--scope", "path", "--path", FILE];
    assert!(audit(&args, 0).contains("missing_comment"));
    assert!(
        audit(
            &[&args[..], &["--format", "text", "--fail-on", "warning"]].concat(),
            1
        )
        .contains("Architecture audit")
    );
    assert!(audit(&["--scope", "module"], 2).is_empty());
    assert!(audit(&["--scope", "target", "--target", "inactive"], 2).is_empty());
    fs::remove_dir_all(root.join("backend")).unwrap();
    let result: Value = serde_json::from_str(&audit(&["--format", "sarif"], 1)).unwrap();
    assert_eq!(result["version"], "2.1.0");
    audit(&["--fail-on", "none"], 0);
    write_file(&root.join(FILE), "");
    let clean: Value = serde_json::from_str(&audit(&args, 0)).unwrap();
    assert_eq!(clean["status"], "clean");
}

#[test]
fn local_trees_and_tags_plan_the_same_ordered_migrations() {
    let tmp = repo();
    let root = tmp.path();
    let old = [(RULE, "old"), (LAYOUT, "old")];
    let new = [(LAYOUT, "new"), (TEMPLATE, "new")];
    run_git(root, &["init", "-q"]);
    run_git(root, &["config", "user.email", "ci@example.invalid"]);
    run_git(root, &["config", "user.name", "Hachi Test"]);
    for (tag, dir, files) in [("before", "old", old), ("after", "new", new)] {
        for (path, text) in files {
            write_file(&root.join(dir).join(path), text);
        }
        tag_tree(root, tag, &files);
    }
    let mut s = McpSession::spawn(|_| {});
    for (from, to) in [("before", "after"), ("old", "new"), ("before", "new")] {
        let args = json!({"scope":"stack-upgrade","from":from,"to":to});
        let report = call(&mut s, root, "hachi_audit", args.clone());
        assert_eq!(report, call(&mut s, root, "hachi_audit", args));
        assert_eq!(
            report["summary"]["by_category"]["stack-upgrade"], 3,
            "{report}"
        );
        let tasks = report["migration_tasks"].as_array().unwrap();
        for (i, (path, change)) in [(RULE, "removed"), (LAYOUT, "changed"), (TEMPLATE, "added")]
            .into_iter()
            .enumerate()
        {
            assert_eq!(tasks[i]["order"], i + 1);
            assert_eq!(tasks[i]["path"], path);
            assert_eq!(tasks[i]["change"], change);
            assert_eq!(tasks[i]["provenance"]["from"], from);
            assert_eq!(tasks[i]["impacted_files"], json!([FILE]));
            assert_eq!(tasks[i]["impacted_modules"][0]["name"], "loans");
        }
    }
    assert_eq!(
        s.call(
            "hachi_audit",
            json!({"repo_dir":root,"scope":"stack-upgrade","from":"--help","to":"after"})
        )["result"]["isError"],
        true
    );
    s.finish();
}

#[test]
fn trace_and_impact_read_live_sources_with_contract_consumers() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let test = "backend/crates/loans/domain/tests/loan.rs";
    let doc = "backend/crates/loans/README.md";
    write_file(&root.join(test), "fn test_borrow() {}");
    write_file(&root.join(doc), "Loans");
    for args in [
        json!({"rule":"loan"}),
        json!({"rule":RULE}),
        json!({"contract":"routes"}),
        json!({"target":"rust-backend"}),
        json!({"module":"loans"}),
        json!({"feature":"LF-02"}),
    ] {
        let result = call(&mut s, root, "hachi_trace", args);
        assert_eq!(result["tests"], json!([test]), "{result}");
        assert_eq!(result["docs"], json!([doc]));
        assert_eq!(result["symbols"][0]["name"], "borrow");
    }
    let back = call(
        &mut s,
        root,
        "hachi_trace",
        json!({"path":FILE,"symbol":"borrow"}),
    );
    assert_eq!(back["files"][0]["layer"], "domain");
    assert_eq!(back["modules"][0]["name"], "loans");
    assert_eq!(back["features"], json!(["LF-02"]));
    assert_eq!(back["consumers"], json!(["rust-sdk"]));
    assert_eq!(back["rules"][0]["path"], RULE);
    assert_eq!(back["contracts"][0]["id"], "routes");
    write_file(&root.join(FILE), "pub fn renew() {}");
    let impact = call(&mut s, root, "hachi_impact", json!({"contract":"routes"}));
    assert_eq!(impact["traced_files"].as_array().unwrap().len(), 3);
    assert_eq!(impact["traced_symbols"][0]["name"], "renew");
    assert_eq!(impact["snapshot_id"], back["snapshot_id"]);
    s.finish();
}

fn failure(resp: Value, code: &str) -> Value {
    assert_eq!(resp["result"]["isError"], true, "{resp}");
    let data: Value = serde_json::from_str(tool_text(&resp)).unwrap();
    assert_eq!(data["code"], code, "{data}");
    assert_eq!(resp["result"]["structuredContent"], data);
    data
}

#[test]
fn approval_and_replay_preserve_preconditions() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let dest = root.join("new/deep/file");
    let mut args = json!({"repo_dir":root,"plan":{"operations":[{"path":"new/deep/file","action":"create","content":"abc"},{"path":"ignored","action":"noop"}]}});
    for _ in 0..2 {
        let result = tool_payload(&s.call("hachi_apply_plan", args.clone()));
        assert_eq!(result["dry_run"], true);
        assert_eq!(result["summary"]["create"], 1);
        assert!(!root.join("new").exists());
        args["approve"] = json!(false);
    }
    args["approve"] = json!(true);
    assert_eq!(
        tool_payload(&s.call("hachi_apply_plan", args.clone()))["status"],
        "applied"
    );
    assert_eq!(fs::read(&dest).unwrap(), b"abc");
    assert_eq!(
        tool_payload(&s.call("hachi_apply_plan", args))["summary"]["noop"],
        2
    );
    let mut plan = json!({"operations":[{"path":"another","action":"create","content":"x"},{"path":"new/deep/file","action":"update","content":"def","expected_sha256":"bad"}]});
    let apply = |s: &mut McpSession, plan: &Value| {
        s.call(
            "hachi_apply_plan",
            json!({"repo_dir":root,"plan":plan,"approve":true}),
        )
    };
    failure(apply(&mut s, &plan), "PRECONDITION_FAILED");
    assert!(!root.join("another").exists());
    plan["operations"][1] = json!({"action":"create","path":"new/deep/file","content":"different"});
    failure(apply(&mut s, &plan), "PRECONDITION_FAILED");
    assert!(!root.join("another").exists());
    let hash = format!("{:x}", Sha256::digest(b"abc"));
    plan["operations"][1] =
        json!({"action":"update","path":"new/deep/file","content":"def","expected_sha256":hash});
    tool_payload(&apply(&mut s, &plan));
    assert_eq!(fs::read(&dest).unwrap(), b"def");
    plan =
        json!({"operations":[{"path":"new/deep/file","action":"delete","expected_sha256":hash}]});
    failure(apply(&mut s, &plan), "PRECONDITION_FAILED");
    assert!(dest.exists());
    plan["operations"][0]["expected_sha256"] = json!(format!("{:x}", Sha256::digest(b"def")));
    tool_payload(&apply(&mut s, &plan));
    assert!(!dest.exists());
    s.finish();
}

#[test]
fn approved_previews_reject_changed_contracts_and_sources() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let report = call(&mut s, root, "hachi_audit", json!({}));
    let docs = call(
        &mut s,
        root,
        "hachi_docs",
        json!({"target":"rust-backend","action":"repair-preview","paths":[FILE]}),
    );
    let op = &docs["operations"][0];
    assert_eq!(op["action"], "update");
    assert_eq!(op["base_sha256"], op["pre_sha256"]);
    let original = fs::read(root.join(FILE)).unwrap();
    let apply = |s: &mut McpSession, plan: &Value| {
        s.call(
            "hachi_apply_plan",
            json!({"repo_dir":root,"approve":true,"plan":plan}),
        )
    };
    for key in ["expected_snapshot_id", "expected_contract_fingerprint"] {
        let mut plan = docs.clone();
        plan[key] = json!("stale");
        failure(apply(&mut s, &plan), "STALE_PLAN");
    }
    write_file(&root.join(FILE), "changed");
    failure(apply(&mut s, &docs), "PRECONDITION_FAILED");
    fs::write(root.join(FILE), &original).unwrap();
    let result = tool_payload(&apply(&mut s, &report["change_plan"]));
    assert_eq!(result["summary"]["update"], 1);
    failure(apply(&mut s, &docs), "STALE_PLAN");
    assert_eq!(fs::read(root.join(FILE)).unwrap(), original);
    let fresh = call(
        &mut s,
        root,
        "hachi_docs",
        json!({"target":"rust-backend","action":"repair-preview","paths":[FILE]}),
    );
    tool_payload(&apply(&mut s, &fresh));
    assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), op["content"]);
    s.finish();
}

#[test]
fn unsafe_paths_and_conflicting_destinations_fail_before_writes() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    for path in [
        "/tmp/out",
        "../escape",
        r"..\escape",
        "C:/outside",
        ".git",
        ".GIT/config",
        "sub/.git/config",
        "backend",
        "a/b",
        "A",
    ] {
        let plan = json!({"operations":[{"action":"create","path":"a","content":"first"},{"action":"create","path":path,"content":"second"}]});
        failure(
            s.call(
                "hachi_apply_plan",
                json!({"repo_dir":root,"approve":true,"plan":plan}),
            ),
            "PRECONDITION_FAILED",
        );
        assert!(!root.join("a").exists());
    }
    s.finish();
}

#[cfg(unix)]
#[test]
fn symlinks_and_special_files_are_never_followed() {
    let tmp = repo();
    let root = tmp.path();
    let outside = TempDir::new("outside");
    // Bind before moving into the fixture to stay within sockaddr_un.
    let socket = std::env::temp_dir().join(format!("hachi-socket-{}", std::process::id()));
    let _socket = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    fs::rename(socket, root.join("socket")).unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("file"), root.join("dest")).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(root.join("fifo"))
            .status()
            .unwrap()
            .success()
    );
    let mut s = McpSession::spawn(|_| {});
    for path in ["link/file", "dest", "socket", "fifo"] {
        let plan = json!({"operations":[{"action":"create","path":path,"content":"x"}]});
        for approve in [false, true] {
            failure(
                s.call(
                    "hachi_apply_plan",
                    json!({"repo_dir":root,"approve":approve,"plan":plan}),
                ),
                "PRECONDITION_FAILED",
            );
        }
    }
    assert!(!outside.path().join("file").exists());
    s.finish();
}

#[cfg(unix)]
#[test]
fn publication_failure_rolls_back_updates_deletes_and_new_directories() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = repo();
    let root = tmp.path();
    let locked = root.join("locked");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
    if fs::write(locked.join("probe"), "").is_ok() {
        return;
    }
    let mut s = McpSession::spawn(|_| {});
    let original = fs::read(root.join(FILE)).unwrap();
    write_file(&root.join("delete"), "keep");
    let plan = json!({"operations":[
        {"path":FILE,"action":"update","content":"edit"},
        {"path":"new/nested/file","action":"create","content":"new"},
        {"path":"delete","action":"delete"},
        {"path":"locked/file","action":"create","content":"fail"}
    ]});
    let result = failure(
        s.call(
            "hachi_apply_plan",
            json!({"repo_dir":root,"approve":true,"plan":plan}),
        ),
        "APPLY_FAILED",
    );
    assert_eq!(result["rollback"], "succeeded");
    assert_eq!(fs::read(root.join(FILE)).unwrap(), original);
    assert_eq!(fs::read(root.join("delete")).unwrap(), b"keep");
    assert!(!root.join("new").exists());
    s.finish();
}

#[test]
fn schemas_guidance_and_elicitation_follow_negotiation() {
    let tmp = repo();
    let root = tmp.path();
    for version in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"] {
        for advertised in [true, false] {
            let mut init = init_params(version);
            if advertised {
                init["capabilities"]["elicitation"] = json!({});
            }
            let mut s = McpSession::spawn_uninitialized(|_| {});
            s.request(json!({"jsonrpc":"2.0","method":"initialize","id":0,"params":init}));
            let structured = version >= "2025-06-18";
            let listed = s.request(json!({"jsonrpc":"2.0","method":"tools/list","id":1}));
            let tools = listed["result"]["tools"].as_array().unwrap();
            assert_eq!(tools.len(), 22);
            let start = call(
                &mut s,
                root,
                "hachi_workflow_start",
                json!({"workflow":"contracts","scope":"repository"}),
            );
            for (name, mut args) in [
                ("hachi_audit", json!({})),
                ("hachi_trace", json!({"module":"loans"})),
                ("hachi_apply_plan", json!({"plan":{"operations":[]}})),
            ] {
                let tool = tools.iter().find(|t| t["name"] == name).unwrap();
                assert_eq!(tool["outputSchema"].is_object(), structured);
                args["guide"] = json!(true);
                args["token"] = start["token"].clone();
                let resp = s.call(name, args);
                let data = tool_payload(&resp);
                assert_eq!(data["guidance"]["token"], start["token"]);
                assert_eq!(resp["result"]["structuredContent"].is_object(), structured);
                if structured {
                    assert_eq!(resp["result"]["structuredContent"], data);
                    for key in data.as_object().unwrap().keys() {
                        assert!(
                            tool["outputSchema"]["properties"].get(key).is_some(),
                            "{name} {key}"
                        );
                    }
                }
            }
            let data = call(
                &mut s,
                root,
                "hachi_docs",
                json!({"target":"rust-backend","action":"audit","paths":[FILE]}),
            );
            assert!(!data["next_questions"].as_array().unwrap().is_empty());
            assert_eq!(data["elicitation_supported"], advertised && structured);
            if advertised && structured {
                assert_eq!(
                    data["elicitation_schema"]["properties"]["answer_1"]["description"],
                    data["next_questions"][0]["prompt"]
                );
            } else {
                assert!(data.get("elicitation_schema").is_none());
            }
            assert!(
                s.request(json!({"jsonrpc":"2.0","method":"ping","id":90}))["result"].is_object()
            );
            s.finish();
        }
    }
}

#[test]
fn progress_frames_are_opt_in_and_preserve_tokens() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    for (name, args) in [
        ("hachi_audit", json!({"repo_dir":root})),
        (
            "hachi_docs",
            json!({"repo_dir":root,"target":"rust-backend","action":"audit"}),
        ),
        (
            "hachi_apply_plan",
            json!({"repo_dir":root,"plan":{"operations":[]}}),
        ),
        (
            "hachi_scaffold",
            json!({"repo_dir":root,"target":"rust-backend","kind":"module","name":"loans"}),
        ),
        (
            "hachi_run_gates",
            json!({"repo_path":root,"gate":"boundaries"}),
        ),
    ] {
        assert_eq!(s.call(name, args.clone())["id"], s.next_id - 1);
        for token in [json!(-7), json!("progress")] {
            let request = json!({"jsonrpc":"2.0","id":77,"method":"tools/call","params":{"name":name,"arguments":args,"_meta":{"progressToken":token}}});
            let mut frame = s.request(request);
            for progress in [0, 2] {
                assert_eq!(frame["method"], "notifications/progress", "{frame}");
                assert!(frame.get("id").is_none());
                assert_eq!(frame["params"]["progressToken"], token);
                assert_eq!(frame["params"]["progress"], progress);
                assert_eq!(frame["params"]["total"], 2);
                assert!(frame["params"]["message"].is_string());
                let mut line = String::new();
                s.reader.read_line(&mut line).unwrap();
                frame = serde_json::from_str(&line).unwrap();
            }
            assert_eq!(frame["id"], 77);
        }
    }
    s.finish();
}

#[test]
fn competing_approved_updates_serialize_and_progress_frames_stay_distinct() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let hash = format!("{:x}", Sha256::digest(fs::read(root.join(FILE)).unwrap()));
    let stdin = s.child.stdin.as_mut().unwrap();
    for id in [1, 2] {
        let plan = json!({"operations":[{"action":"update","path":FILE,"content":format!("writer {id}"),"expected_sha256":hash}]});
        let frame = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
            "name":"hachi_apply_plan","_meta":{"progressToken":id},"arguments":{"repo_dir":root,"approve":true,"plan":plan}
        }});
        writeln!(stdin, "{frame}").unwrap();
    }
    stdin.flush().unwrap();
    let mut progress = [vec![], vec![]];
    let mut writer = None;
    for _ in 0..6 {
        let mut line = String::new();
        s.reader.read_line(&mut line).unwrap();
        let frame: Value = serde_json::from_str(&line).unwrap();
        if let Some(id) = frame["id"].as_u64() {
            assert_eq!(progress[id as usize - 1], vec![0, 2]);
            if frame["result"]["isError"] == false {
                assert!(writer.replace(id).is_none());
            } else {
                failure(frame, "PRECONDITION_FAILED");
            }
        } else {
            assert_eq!(frame["method"], "notifications/progress");
            let params = &frame["params"];
            progress[params["progressToken"].as_u64().unwrap() as usize - 1]
                .push(params["progress"].as_u64().unwrap());
        }
    }
    assert_eq!(
        fs::read_to_string(root.join(FILE)).unwrap(),
        format!("writer {}", writer.unwrap())
    );
    s.finish();
}

#[test]
fn large_plans_do_not_retain_a_descriptor_per_file_or_directory() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let ops: Vec<_> = (0..300)
        .map(|i| json!({"action":"create","path":format!("tree/{i}/深/file"),"content":"new"}))
        .collect();
    let args = json!({"repo_dir":root,"approve":true,"plan":{"operations":ops}});
    assert_eq!(
        tool_payload(&s.call("hachi_apply_plan", args.clone()))["summary"]["create"],
        300
    );
    assert_eq!(
        tool_payload(&s.call("hachi_apply_plan", args))["summary"]["noop"],
        300
    );
    s.finish();
}
