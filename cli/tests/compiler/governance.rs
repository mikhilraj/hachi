use super::*;
use shared_serialization_infrastructure::{serde_json, toml};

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
fn sdk_host_sources_share_module_rules_without_replacing_primary_layers() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    let product = app.join("product/product.toml");
    let mut manifest = fs::read_to_string(&product).unwrap();
    manifest.push_str("\n[[modules]]\nname='books'\ntarget='rust-sdk'\nphase=1\nlayers=['domain','infrastructure']\nfeatures=['LF-02']\n");
    write_file(&product, &manifest);
    write_file(
        &app.join("stack/rust-sdk/folder-structures/infrastructure/adapters.toml"),
        "[paths]\napp_path='crates/{module}/infrastructure/src/adapters'\n[files]\nmain_file='{name}.rs'\n",
    );
    let core = "sdk/crates/books/infrastructure/src/adapters/reader.rs";
    let adapter = "sdk/host/crates/books/infrastructure/src/adapters/local.rs";
    for path in [core, adapter, "sdk/crates/books/domain/src/lib.rs"] {
        write_file(&root.join(path), "");
    }
    let mut s = McpSession::spawn(|_| {});
    let audit = |s: &mut McpSession, args| call(s, root, "hachi_audit", args);
    for args in [
        json!({"scope":"target","target":"rust-sdk"}),
        json!({"scope":"module","module":"books"}),
        json!({"scope":"path","paths":[adapter]}),
    ] {
        let report = audit(&mut s, args);
        assert_eq!(
            report["summary"]["by_category"]["structural"], 0,
            "{report}"
        );
    }
    let trace = call(&mut s, root, "hachi_trace", json!({"module":"books"}));
    for file in [core, adapter] {
        assert!(
            trace["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["path"] == file),
            "{trace}"
        );
    }
    for (path, code) in [
        (
            "sdk/host/crates/books/presentation/src/main.rs",
            "undeclared_layer",
        ),
        (
            "sdk/host/crates/other/domain/src/lib.rs",
            "undeclared_module",
        ),
        (
            "sdk/host/crates/books/infrastructure/src/other/bad.rs",
            "undeclared_file",
        ),
        (
            "sdk/alternate/crates/books/infrastructure/src/adapters/local.rs",
            "misplaced_module",
        ),
    ] {
        write_file(&root.join(path), "");
        let report = audit(&mut s, json!({"scope":"target","target":"rust-sdk"}));
        assert!(
            report["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["path"] == path && f["code"] == code),
            "{report}"
        );
    }
    fs::rename(root.join("sdk/crates/books"), root.join("detached-books")).unwrap();
    assert!(has(
        &audit(&mut s, json!({"scope":"target","target":"rust-sdk"})),
        "missing_module"
    ));
    s.finish();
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
        "[metadata]\nrule_id='product-loan'\noverrides='former'\n[obsolete]\nvalue=1\n",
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
    for (scope, flag) in [("module", "--module"), ("feature", "--feature")] {
        for blank in ["", " ", "\t"] {
            assert!(audit(&["--scope", scope, flag, blank], 2).is_empty());
        }
    }
    for invalid in ["inactive", " rust-backend ", " ", ""] {
        assert!(audit(&["--scope", "target", "--target", invalid], 2).is_empty());
    }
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
    let hash = sha256_hex(b"abc");
    plan["operations"][1] =
        json!({"action":"update","path":"new/deep/file","content":"def","expected_sha256":hash});
    tool_payload(&apply(&mut s, &plan));
    assert_eq!(fs::read(&dest).unwrap(), b"def");
    plan =
        json!({"operations":[{"path":"new/deep/file","action":"delete","expected_sha256":hash}]});
    failure(apply(&mut s, &plan), "PRECONDITION_FAILED");
    assert!(dest.exists());
    plan["operations"][0]["expected_sha256"] = json!(sha256_hex(b"def"));
    tool_payload(&apply(&mut s, &plan));
    assert!(!dest.exists());
    failure(apply(&mut s, &plan), "PRECONDITION_FAILED");
    plan["idempotent"] = json!(true);
    assert_eq!(tool_payload(&apply(&mut s, &plan))["summary"]["noop"], 1);
    write_file(&dest, "unrelated");
    failure(apply(&mut s, &plan), "PRECONDITION_FAILED");
    assert_eq!(fs::read(&dest).unwrap(), b"unrelated");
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
    let repaired = fs::read(root.join(CONTRACT)).unwrap();
    for approve in [false, true] {
        let result = call(
            &mut s,
            root,
            "hachi_apply_plan",
            json!({"plan":report["change_plan"],"approve":approve}),
        );
        assert_eq!(result["summary"]["noop"], 1);
        assert_eq!(result["summary"]["update"], 0);
        assert_ne!(result["snapshot_id"], report["snapshot_id"]);
        assert_eq!(fs::read(root.join(CONTRACT)).unwrap(), repaired);
    }
    let mut partial = report["change_plan"].clone();
    partial["operations"]
        .as_array_mut()
        .unwrap()
        .push(json!({"action":"create","path":"extra","content":"x"}));
    failure(apply(&mut s, &partial), "STALE_PLAN");
    assert!(!root.join("extra").exists());
    failure(apply(&mut s, &docs), "STALE_PLAN");
    assert_eq!(fs::read(root.join(FILE)).unwrap(), original);
    let fresh = call(
        &mut s,
        root,
        "hachi_docs",
        json!({"target":"rust-backend","action":"repair-preview","paths":[FILE]}),
    );
    tool_payload(&apply(&mut s, &fresh));
    for approve in [false, true] {
        let replay = call(
            &mut s,
            root,
            "hachi_apply_plan",
            json!({"approve":approve,"plan":fresh}),
        );
        assert_eq!(replay["summary"]["noop"], 1);
    }
    let mut corrupt = fresh.clone();
    corrupt["operations"][0]["post_sha256"] = json!(sha256_hex(b"different"));
    failure(apply(&mut s, &corrupt), "PRECONDITION_FAILED");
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
        ".g\u{200c}it/hooks/pre-commit",
        "sub/\u{feff}.git/config",
        ".gi\u{200d}t/config",
        "GIT~1/config",
        "nested/git~123/hooks",
        "nested/.git./config",
        "nested/.git   /config",
        "nested/GiT~2. /config",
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
        for (capability, advertised) in [
            (json!({}), true),
            (json!({"form":{}, "url":{}}), true),
            (json!({"url":{}}), false),
            (json!({"form":true}), false),
            (Value::Null, false),
        ] {
            let mut init = init_params(version);
            if !capability.is_null() {
                init["capabilities"]["elicitation"] = capability;
            }
            let mut s = McpSession::spawn_uninitialized(|_| {});
            s.request(json!({"jsonrpc":"2.0","method":"initialize","id":0,"params":init}));
            let structured = version >= "2025-06-18";
            let listed = s.request(json!({"jsonrpc":"2.0","method":"tools/list","id":1}));
            let tools = listed["result"]["tools"].as_array().unwrap();
            assert_eq!(tools.len(), 25);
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
                if name == "hachi_apply_plan" {
                    assert_eq!(tool["annotations"]["destructiveHint"], true);
                    let operation = &tool["inputSchema"]["properties"]["plan"]["properties"]["operations"]
                        ["items"];
                    assert_eq!(operation["properties"]["diff"]["type"], "string");
                    assert!(
                        !operation["required"]
                            .as_array()
                            .unwrap()
                            .contains(&json!("diff"))
                    );
                }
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
    let hash = sha256_hex(fs::read(root.join(FILE)).unwrap());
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

#[test]
fn overrides_distinguish_product_identity_from_explicit_stack_references() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    write_file(&app.join("stack").join(RULE), "[policy]\nstrict=true\n");
    let overrides = app.join("product/overrides/rust-backend/design-rules/domain");
    write_file(
        &overrides.join("loan.toml"),
        "[metadata]\nrule_id='product-loan'\n[policy]\nstrict=false\n",
    );
    write_file(
        &overrides.join("audit.toml"),
        "[metadata]\nrule_id='product-audit-log'\n[rule]\nname='Audit log'\n",
    );
    write_file(
        &overrides.join("other.toml"),
        "[metadata]\nrule_id='other'\noverrides='loan'\nsection='policy'\n",
    );
    write_file(
        &app.join("product/compliance/rust-backend.md"),
        "| Rule ID | Description | Compliance Scan Prompt |\n|---|---|---|\n| product-audit-log | Log | Verify logging |\n| product-loan | Policy | Verify policy |\n| other | Other | Verify loans |\n",
    );
    let mut s = McpSession::spawn(|_| {});
    let report = call(
        &mut s,
        root,
        "hachi_audit",
        json!({"scope":"target","target":"rust-backend"}),
    );
    assert_eq!(report["summary"]["by_category"]["override"], 0, "{report}");
    write_file(&overrides.join("bad.toml"), "[broken toml ===");
    let report = call(&mut s, root, "hachi_audit", json!({}));
    assert!(has(&report, "invalid_override"), "{report}");
    let out = hachi_cmd(root)
        .args(["audit", "--fail-on", "none"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "invalid_override"
                && f["severity"] == "error"
                && f["path"].as_str().unwrap().ends_with("/bad.toml"))
    );
    s.finish();
}

#[test]
fn feature_and_manifest_audits_include_unresolved_owners_without_source_roots() {
    let tmp = repo();
    let root = tmp.path();
    let product = ".code-generation-config/product/product.toml";
    let features = ".code-generation-config/product/features/feature-scope.toml";
    let orphan = ".code-generation-config/product/contracts/orphan.toml";
    let project = ".code-generation-config/config/project.toml";
    write_file(&root.join(project), "[project]\nname='sample'\n");
    write_file(
        &root.join(features),
        "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\n[features.owners]\nbackend='loans'\nrust_sdk='missing_mod'\n",
    );
    write_file(&root.join(orphan), "feature='LF-02'\nowners=['missing']\n");
    let mut s = McpSession::spawn(|_| {});
    for path in [product, features, project, orphan] {
        let audit = call(
            &mut s,
            root,
            "hachi_audit",
            json!({"scope":"path","path":path}),
        );
        assert!(!has(&audit, "unowned_path"), "{audit}");
        if path == orphan {
            for code in ["missing_binding", "missing_owner", "undeclared_target"] {
                assert!(has(&audit, code), "{audit}");
            }
        }
        if path == features {
            assert!(has(&audit, "missing_binding"));
        }
    }
    for modules in [1, 0] {
        if modules == 0 {
            write_file(
                &root.join(product),
                "[targets]\nactive=['rust-backend','rust-sdk']\n",
            );
        }
        let audit = call(
            &mut s,
            root,
            "hachi_audit",
            json!({"scope":"feature","feature":"LF-02"}),
        );
        let findings = audit["findings"].as_array().unwrap();
        assert!(
            findings.iter().any(|f| f["code"] == "missing_binding"
                && f["path"] == features
                && f["message"].as_str().unwrap().contains("rust-sdk")),
            "{audit}"
        );
        assert!(
            findings
                .iter()
                .any(|f| f["path"] == orphan && f["code"] == "missing_owner"),
            "{audit}"
        );
    }
    write_file(
        &root.join(product),
        "[targets]\nactive=['rust-backennd']\n[[modules]]\nname='loans'\ntarget='rust-backennd'\nlayers=['domain']\n",
    );
    let report = call(&mut s, root, "hachi_audit", json!({}));
    assert!(
        has(&report, "unregistered_target") && has(&report, "inactive_module"),
        "{report}"
    );
    s.finish();
}

#[test]
fn shipped_feature_and_application_layouts_resolve_both_directions() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    let stack = app.join("stack");
    let registry = "_cross_target/folder-structures/repo.toml";
    fs::copy(real_stack_root().join(registry), stack.join(registry)).unwrap();
    let rows = [
        (
            "react-web",
            "loans",
            "features",
            "components",
            "web/apps/staff/src/features/loans/components/BorrowButton.tsx",
            "export function borrow() {}",
        ),
        (
            "react-web",
            "web",
            "app",
            "errors",
            "web/apps/web/src/app/errors/RootErrorBoundary.tsx",
            "export function borrow() {}",
        ),
        (
            "swift-app",
            "Shelving",
            "presentation",
            "screens",
            "ios/swift-app/Sources/AcmeFeatureShelving/Screens/DetailRoute.swift",
            "func borrow() {}",
        ),
        (
            "macos-app",
            "Browsing",
            "presentation",
            "windows",
            "macos/macos-app/Sources/AcmeFeatureBrowsing/Windows/DetailRoute.swift",
            "func borrow() {}",
        ),
        (
            "kotlin-app",
            "loans",
            "presentation",
            "navigation",
            "android/feature/loans/src/main/kotlin/com/acme/feature/loans/presentation/navigation/LoansNavigation.kt",
            "fun borrow() {}",
        ),
        (
            "wear-app",
            "waiting",
            "presentation",
            "navigation",
            "android/wear/feature/waiting/src/main/kotlin/com/acme/wear/feature/waiting/presentation/navigation/WaitingWearNavigation.kt",
            "fun borrow() {}",
        ),
    ];
    let mut manifest = "[targets]\nactive=['react-web','browser-extension','graphics','swift-app','macos-app','wear-app','kotlin-app']\n[[targets.exemptions]]\ntarget='graphics'\nreason='Shared rendering crates'\n".to_string();
    for (target, module, layer, category, source, text) in rows {
        manifest.push_str(&format!("[[modules]]\ntarget='{target}'\nname='{module}'\nlayers=['{layer}']\nfeatures=['LF-02']\n"));
        let layout = format!("{target}/folder-structures/{layer}/{category}.toml");
        write_file(
            &stack.join(&layout),
            &fs::read_to_string(real_stack_root().join(layout)).unwrap(),
        );
        write_file(&root.join(source), text);
    }
    write_file(&app.join("product/product.toml"), &manifest);
    for (index, names) in [
        (1, &["ErrorFallback.tsx", "logDevelopment.ts"][..]),
        (4, &["LoansKey.kt", "LoansCallbacks.kt"][..]),
    ] {
        for name in names {
            write_file(&root.join(rows[index].4).with_file_name(name), "");
        }
    }
    write_file(
        &root.join("graphics/crates/vulkan/infrastructure/src/vk/device.rs"),
        "pub fn draw() {}",
    );
    let nested = "web/extensions/browser-extension/src/module.ts";
    write_file(&root.join(nested), "export function extension() {}");
    let mut s = McpSession::spawn(|_| {});
    let report = call(&mut s, root, "hachi_audit", json!({}));
    assert_eq!(
        report["summary"]["by_category"]["structural"], 0,
        "{}",
        report["findings"]
    );
    let web = call(
        &mut s,
        root,
        "hachi_audit",
        json!({"scope":"path","path":"web"}),
    );
    assert!(
        web["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == nested && f["code"] == "missing_comment"),
        "{web}"
    );
    let feature = call(&mut s, root, "hachi_trace", json!({"feature":"LF-02"}));
    for (target, module, layer, _, source, _) in rows {
        let reverse = call(
            &mut s,
            root,
            "hachi_trace",
            json!({"path":source,"symbol":"borrow"}),
        );
        assert_eq!(reverse["files"][0]["module"], module, "{reverse}");
        assert_eq!(reverse["files"][0]["layer"], layer);
        let forward = call(
            &mut s,
            root,
            "hachi_trace",
            json!({"module":module,"target":target}),
        );
        for trace in [&feature, &forward] {
            assert!(
                trace["files"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["path"] == source),
                "{trace}"
            );
        }
        let bad = root.join(source).with_file_name(format!(
            "other/Unexpected.{}",
            source.rsplit_once('.').unwrap().1
        ));
        write_file(&bad, "");
        let audit = call(
            &mut s,
            root,
            "hachi_audit",
            json!({"scope":"path","path":bad.strip_prefix(root).unwrap()}),
        );
        assert!(has(&audit, "undeclared_file"), "{target} {audit}");
    }
    s.finish();
}

#[test]
fn migrations_use_both_compared_revisions_and_stack_relative_sarif() {
    let tmp = repo();
    let root = tmp.path();
    let shared = "_cross_target/design-rules/shared/loan.toml";
    let moved = "_cross_target/design-rules/shared/moved.toml";
    let backend = "[metadata]\nbinds=['rust-backend']\nlayer='domain'\n";
    let sdk = "[metadata]\nbinds=['rust-sdk']\n";
    write_file(
        &root.join(".code-generation-config/stack").join(shared),
        sdk,
    );
    run_git(root, &["init", "-q"]);
    run_git(root, &["config", "user.email", "ci@example.invalid"]);
    run_git(root, &["config", "user.name", "Hachi Test"]);
    for (tag, dir, files) in [
        ("before", "old", [(shared, backend), (moved, backend)]),
        (
            "after",
            "new stack",
            [
                (shared, "[metadata]\nbinds=['rust-backend']\nversion='2'\n"),
                (moved, sdk),
            ],
        ),
    ] {
        for (file, text) in files {
            write_file(&root.join(dir).join(file), text);
        }
        tag_tree(root, tag, &files);
    }
    let mut s = McpSession::spawn(|_| {});
    for (from, to) in [
        ("old", "new stack"),
        ("before", "after"),
        ("old", "after"),
        ("before", "new stack"),
    ] {
        let mut args = json!({"scope":"stack-upgrade","from":from,"to":to});
        let report = call(&mut s, root, "hachi_audit", args.clone());
        let tasks = report["migration_tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 2, "{report}");
        assert_eq!(tasks[0]["impacted_targets"], json!(["rust-backend"]));
        assert_eq!(tasks[0]["impacted_modules"][0]["name"], "loans");
        assert_eq!(tasks[0]["impacted_files"], json!([FILE]));
        assert_eq!(
            tasks[1]["impacted_targets"],
            json!(["rust-backend", "rust-sdk"])
        );
        args["target"] = json!("rust-sdk");
        let report = call(&mut s, root, "hachi_audit", args.clone());
        assert_eq!(report["migration_tasks"].as_array().unwrap().len(), 1);
        assert_eq!(report["migration_tasks"][0]["path"], moved);
        args["target"] = json!("rust-backend");
        args["format"] = json!("sarif");
        let sarif = call(&mut s, root, "hachi_audit", args);
        let run = &sarif["runs"][0];
        let uri = run["originalUriBaseIds"]["STACK_ROOT"]["uri"]
            .as_str()
            .unwrap();
        assert!(uri.starts_with("file:///") && uri.ends_with('/'));
        if to == "new stack" {
            assert!(uri.ends_with("/new%20stack/"));
        }
        assert_eq!(run["results"].as_array().unwrap().len(), 2);
        for item in run["results"].as_array().unwrap() {
            let location = &item["locations"][0]["physicalLocation"]["artifactLocation"];
            assert_eq!(location["uriBaseId"], "STACK_ROOT");
            assert!(
                location["uri"]
                    .as_str()
                    .unwrap()
                    .starts_with("_cross_target/")
            );
        }
    }
    let cli = hachi_cmd(root)
        .args([
            "audit",
            "--scope",
            "stack-upgrade",
            "--target",
            "rust-backend",
            "--from",
            "old",
            "--to",
            "new stack",
            "--format",
            "sarif",
            "--fail-on",
            "warning",
        ])
        .output()
        .unwrap();
    assert_eq!(cli.status.code(), Some(1));
    let sarif: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert!(sarif["runs"][0]["originalUriBaseIds"]["STACK_ROOT"]["uri"].is_string());
    s.finish();
}

#[test]
fn trace_and_audit_use_git_selection_and_stream_large_sources() {
    let tmp = repo();
    let root = tmp.path();
    run_git(root, &["init", "-q"]);
    write_file(&root.join(".gitignore"), ".build/\nbuild/\ntarget/\n");
    let ignored = "backend/.build/checkouts/dep/src/lib.rs";
    write_file(&root.join(ignored), "pub fn dependency() {}");
    let dir = "backend/crates/loans/domain/src/models";
    let mut s = McpSession::spawn(|_| {});
    for name in ["target", "build"] {
        let file = format!("{dir}/{name}/mod.rs");
        write_file(&root.join(&file), "pub fn ship() {}");
        run_git(root, &["add", "-f", &file]);
        let report = call(
            &mut s,
            root,
            "hachi_audit",
            json!({"scope":"path","path":file}),
        );
        assert!(has(&report, "missing_comment"));
        let trace = call(
            &mut s,
            root,
            "hachi_trace",
            json!({"path":file,"symbol":"ship"}),
        );
        assert_eq!(trace["files"][0]["path"], file);
    }
    for i in 0..5 {
        let file = format!("{dir}/large{i}.rs");
        write_file(
            &root.join(&file),
            &format!(
                "// {}\n/// A documented item.\npub fn large{i}() {{}}\n",
                "x".repeat(1_900_000)
            ),
        );
        run_git(root, &["add", &file]);
    }
    let report = call(&mut s, root, "hachi_audit", json!({}));
    assert!(
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["path"] != ignored)
    );
    let trace = call(
        &mut s,
        root,
        "hachi_trace",
        json!({"target":"rust-backend"}),
    );
    assert_eq!(trace["files"].as_array().unwrap().len(), 8);
    let symbols = trace["symbols"].as_array().unwrap();
    assert_eq!(symbols.iter().filter(|s| s["name"] == "ship").count(), 2);
    assert!(symbols.iter().any(|s| s["name"] == "large4"));
    assert!(symbols.iter().all(|s| s["name"] != "dependency"));
    let ops: Vec<_> = (0..5)
        .map(|i| json!({"path":format!("{dir}/large{i}.rs"),"action":"update","content":"small"}))
        .collect();
    for approve in [false, true] {
        let result = call(
            &mut s,
            root,
            "hachi_apply_plan",
            json!({"approve":approve,"plan":{"operations":ops}}),
        );
        assert_eq!(result["summary"]["update"], 5);
    }
    s.finish();
}

#[test]
fn oversized_diffs_are_optional_and_previews_fit_an_apply_frame() {
    let tmp = repo();
    let root = tmp.path();
    write_file(
        &root.join(".code-generation-config/stack").join(TEMPLATE),
        "[template]\nbody='{Body}'\n",
    );
    let mut s = McpSession::spawn(|_| {});
    let output = "backend/notes.ts";
    write_file(&root.join(output), &"a".repeat(1_500_000));
    let plan = call(
        &mut s,
        root,
        "hachi_render_artifact",
        json!({"target":"rust-backend","mode":"skeleton","template_path":"rust/loan.toml","output_path":output,"substitutions":{"Body":"b".repeat(1_500_000)}}),
    );
    let op = &plan["operations"][0];
    assert!(op.get("diff").is_none());
    assert_eq!(op["content"].as_str().unwrap().len(), 1_500_000);
    let result = call(&mut s, root, "hachi_apply_plan", json!({"plan":plan}));
    assert_eq!(result["summary"]["update"], 1);
    s.finish();
}

#[test]
fn contract_path_and_id_share_live_owners_and_feature_filters() {
    let tmp = repo();
    let root = tmp.path();
    write_file(
        &root.join(CONTRACT),
        "id='routes'\nowner='rust-backend'\nconsumers=['rust-sdk']\nfeature='LF-02'\n",
    );
    let manifest = root.join(".code-generation-config/product/product.toml");
    writeln!(
        fs::OpenOptions::new().append(true).open(manifest).unwrap(),
        "[[modules]]\nname='other'\ntarget='rust-backend'\nlayers=['domain']\nfeatures=['OTHER']"
    )
    .unwrap();
    write_file(
        &root.join("backend/crates/other/domain/src/lib.rs"),
        "fn other() {}",
    );
    let mut s = McpSession::spawn(|_| {});
    let by_id = call(&mut s, root, "hachi_impact", json!({"contract":"routes"}));
    assert_eq!(by_id["traced_files"][0]["path"], FILE);
    assert_eq!(by_id["traced_files"].as_array().unwrap().len(), 1);
    for path in ["product/contracts/routes.toml", CONTRACT] {
        let by_path = call(&mut s, root, "hachi_impact", json!({"paths":[path]}));
        for key in [
            "traced_files",
            "traced_symbols",
            "declared_impacts",
            "advisory_impacts",
        ] {
            assert_eq!(by_path[key], by_id[key], "{key}");
        }
    }
    s.finish();
}

#[test]
fn live_evidence_never_displaces_dependencies_warnings_or_its_own_file() {
    let tmp = repo();
    let root = tmp.path();
    fs::remove_file(root.join(FILE)).unwrap();
    write_file(
        &root.join(".code-generation-config/product/contracts/bad.toml"),
        "producer='nobody'\n",
    );
    let mut s = McpSession::spawn(|_| {});
    let impact = |s: &mut McpSession, guide: bool, max: usize| {
        call(
            s,
            root,
            "hachi_impact",
            json!({"contract":"routes","guide":guide,"max_bytes":max}),
        )
    };
    let plain = impact(&mut s, false, 16384);
    let guided = impact(&mut s, true, 16384);
    for baseline in [&plain, &guided] {
        assert!(baseline.get("traced_files").is_none() && baseline.get("traced_symbols").is_none());
        assert!(!baseline["warnings"].as_array().unwrap().is_empty());
    }
    for i in 0..65 {
        write_file(
            &root.join(format!("backend/crates/loans/domain/src/models/item{i}.rs")),
            "fn t() {}",
        );
    }
    for (guide, baseline) in [(false, plain), (true, guided)] {
        for limit in [1536, 1800, 2048, 2304, 4096, 16384] {
            let result = impact(&mut s, guide, limit);
            let len = result.to_string().len();
            assert!(len <= limit);
            assert_eq!(result["budget"]["used_bytes"], len);
            if limit == 16384 {
                for key in ["declared_impacts", "advisory_impacts", "warnings"] {
                    assert_eq!(result[key], baseline[key]);
                }
                assert_eq!(result["budget"]["truncated"], false);
                assert!(!result["traced_symbols"].as_array().unwrap().is_empty());
            }
            for symbol in result["traced_symbols"].as_array().into_iter().flatten() {
                assert!(
                    result["traced_files"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|f| f["path"] == symbol["path"])
                );
            }
        }
    }
    // Leave just enough room for the exact dependency response, including
    // its counters, without reserving even the two empty trace arrays.
    let rules = root.join(".code-generation-config/stack/rust-backend/design-rules/domain");
    for i in 1..=84 {
        write_file(
            &rules.join(format!("r{i}.toml")),
            &format!("[metadata]\nrule_id='r{i}'\nlayer='domain'\n"),
        );
    }
    let mut args = json!({"target":"rust-backend","max_bytes":65536});
    let mut full = call(&mut s, root, "hachi_impact", args.clone());
    for key in ["traced_files", "traced_symbols"] {
        full.as_object_mut().unwrap().remove(key);
    }
    let limit = full.to_string().len();
    args["max_bytes"] = json!(limit);
    let tight = call(&mut s, root, "hachi_impact", args);
    assert_eq!(tight["budget"]["truncated"], false);
    assert_eq!(tight["declared_impacts"], full["declared_impacts"]);
    assert!(tight["declared_impacts"].as_array().unwrap().len() >= 84);
    assert!(tight.get("traced_files").is_none());
    s.finish();
}

#[cfg(unix)]
#[test]
fn cancelled_and_disconnected_apply_workers_release_their_slots_while_locked() {
    use std::time::{Duration, Instant};
    let tmp = repo();
    let root = tmp.path();
    let lock = fs::File::open(root).unwrap();
    lock.lock().unwrap();
    let mut s = McpSession::spawn(|_| {});
    let plan = json!({"operations":[{"action":"create","path":"blocked","content":"new"}]});
    // More requests than the worker pool holds. Each cancelled request has
    // to release its slot even though the repository remains locked.
    for id in 1..=12 {
        let start = s.request(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"hachi_apply_plan","_meta":{"progressToken":id},"arguments":{"repo_dir":root,"approve":true,"plan":plan}}}));
        assert_eq!(start["params"]["progress"], 0, "{start}");
        std::thread::sleep(Duration::from_millis(35));
        if id < 12 {
            let stdin = s.child.stdin.as_mut().unwrap();
            writeln!(stdin,"{}",json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}})).unwrap();
            stdin.flush().unwrap();
        }
    }
    drop(s.child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(5);
    while s.child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            s.child.kill().unwrap();
            s.child.wait().unwrap();
            panic!("server waited on a held repository after EOF");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!root.join("blocked").exists());
    s.finish();
}

#[test]
fn content_free_noop_checks_the_live_postimage_before_any_write() {
    let tmp = repo();
    let root = tmp.path();
    write_file(&root.join("existing"), "keep");
    let mut s = McpSession::spawn(|_| {});
    let mut apply = |approve, content: &str| {
        let digest = sha256_hex(content);
        s.call(
            "hachi_apply_plan",
            json!({"repo_dir":root,"approve":approve,"plan":{
            "idempotent":true,"operations":[
                {"path":"created","action":"create","content":"new"},
                {"path":"existing","action":"noop","post_sha256":digest}
            ]}}),
        )
    };
    for approve in [false, true] {
        failure(apply(approve, ""), "PRECONDITION_FAILED");
        assert!(!root.join("created").exists());
        let result = tool_payload(&apply(approve, "keep"));
        assert_eq!(result["summary"]["noop"], 1);
        assert_eq!(result["summary"]["create"], 1);
        assert_eq!(root.join("created").exists(), approve);
    }
    assert_eq!(fs::read(root.join("existing")).unwrap(), b"keep");
    s.finish();
}

#[test]
fn clean_eof_drains_simultaneous_approved_writers_and_their_replies() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let mut stdin = s.child.stdin.take().unwrap();
    for id in 1..=4 {
        let op = json!({"path":format!("created/{id}"),"action":"create","content":"ok"});
        let frame = json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
            "name":"hachi_apply_plan","arguments":{"repo_dir":root,"approve":true,"plan":{"operations":[op]}}
        }});
        writeln!(stdin, "{frame}").unwrap();
    }
    drop(stdin);
    let mut replies = Vec::new();
    for line in (&mut s.reader).lines() {
        let frame: Value = serde_json::from_str(&line.unwrap()).unwrap();
        assert_eq!(tool_payload(&frame)["summary"]["create"], 1);
        replies.push(frame["id"].as_u64().unwrap());
    }
    s.finish();
    replies.sort();
    assert_eq!(replies, [1, 2, 3, 4]);
    for id in replies {
        assert_eq!(fs::read(root.join(format!("created/{id}"))).unwrap(), b"ok");
    }
}

#[test]
fn nested_repository_indexes_select_tracked_and_unignored_sources() {
    let tmp = repo();
    let root = tmp.path();
    let nested = root.join("backend");
    run_git(root, &["init", "-q"]);
    run_git(&nested, &["init", "-q"]);
    run_git(&nested, &["config", "user.email", "ci@example.invalid"]);
    run_git(&nested, &["config", "user.name", "Hachi Test"]);
    let dir = root.join(FILE).parent().unwrap().to_owned();
    write_file(&nested.join(".gitignore"), "*.rs\n!local.rs\n");
    write_file(&dir.join("ignored.rs"), "fn ignored() {}");
    run_git(
        &nested,
        &["add", "-f", "crates/loans/domain/src/models/loan.rs"],
    );
    run_git(&nested, &["commit", "-qm", "Add loan"]);
    write_file(&dir.join("local.rs"), "fn local() {}");
    let mut s = McpSession::spawn(|_| {});
    for state in ["untracked", "embedded", "submodule"] {
        match state {
            "embedded" => {
                run_git(root, &["add", "backend"]);
            }
            "submodule" => {
                run_git(
                    root,
                    &[
                        "config",
                        "-f",
                        ".gitmodules",
                        "submodule.backend.path",
                        "backend",
                    ],
                );
                run_git(
                    root,
                    &[
                        "config",
                        "-f",
                        ".gitmodules",
                        "submodule.backend.url",
                        "./backend",
                    ],
                );
                run_git(root, &["add", ".gitmodules"]);
                run_git(root, &["submodule", "absorbgitdirs", "backend"]);
                assert!(nested.join(".git").is_file());
            }
            _ => (),
        }
        let audit = call(&mut s, root, "hachi_audit", json!({}));
        assert!(has(&audit, "missing_parameter"), "{state} {audit}");
        for (name, args, field) in [
            ("hachi_trace", json!({"module":"loans"}), "files"),
            ("hachi_impact", json!({"contract":"routes"}), "traced_files"),
        ] {
            let result = call(&mut s, root, name, args);
            let files = result[field].as_array().unwrap();
            assert_eq!(files.len(), 2, "{state} {result}");
            assert!(files.iter().any(|f| f["path"] == FILE));
            assert!(
                files
                    .iter()
                    .any(|f| f["path"].as_str().unwrap().ends_with("/local.rs"))
            );
        }
        let trace = call(
            &mut s,
            root,
            "hachi_trace",
            json!({"path":FILE,"symbol":"borrow"}),
        );
        assert_eq!(trace["files"][0]["module"], "loans");
    }
    s.finish();
}

#[test]
fn unreadable_sources_are_local_findings_and_never_change_dependency_output() {
    let tmp = repo();
    let root = tmp.path();
    run_git(root, &["init", "-q"]);
    let mut s = McpSession::spawn(|_| {});
    let dir = root.join(FILE).parent().unwrap().to_owned();
    fs::remove_file(root.join(FILE)).unwrap();
    let requests = [
        json!({"contract":"routes","max_bytes":1115}),
        json!({"contract":"routes","max_bytes":1300}),
        json!({"target":"rust-backend","guide":true,"max_bytes":2200}),
        json!({"target":"rust-backend","guide":true,"max_bytes":2250}),
        json!({"contract":"routes"}),
    ];
    let baselines = requests
        .each_ref()
        .map(|args| call(&mut s, root, "hachi_impact", args.clone()));
    write_file(&root.join(FILE), "pub fn borrow(id: u32) {}\n");
    write_file(
        &root.join("backend/crates/loans/application/src/lib.rs"),
        "fn apply() {}",
    );
    fs::write(dir.join("a_latin1.rs"), [0xff, 0xfe]).unwrap();
    write_file(&dir.join("b_big.rs"), &"a".repeat(2_097_153));
    write_file(&dir.join("c_many.rs"), &"pub fn large() {}\n".repeat(4097));
    run_git(root, &["add", "backend"]);
    for args in [
        json!({}),
        json!({"scope":"module","module":"loans"}),
        json!({"scope":"target","target":"rust-backend"}),
    ] {
        let audit = call(&mut s, root, "hachi_audit", args);
        assert!(has(&audit, "missing_parameter"));
        assert_eq!(
            audit["findings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["code"] == "source_unavailable" && f["severity"] == "warning")
                .count(),
            3,
            "{audit}"
        );
    }
    let trace = call(&mut s, root, "hachi_trace", json!({"module":"loans"}));
    assert!(
        trace["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "borrow")
    );
    assert_eq!(
        trace["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["code"] == "source_unavailable")
            .count(),
        3
    );
    let bad = dir.join("a_latin1.rs");
    let trace = call(
        &mut s,
        root,
        "hachi_trace",
        json!({"path":bad.strip_prefix(root).unwrap(),"symbol":"borrow"}),
    );
    assert!(
        trace["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "source_unavailable")
    );
    for (args, mut expected) in requests.into_iter().zip(baselines) {
        let mut result = call(&mut s, root, "hachi_impact", args.clone());
        assert_eq!(result["budget"]["used_bytes"], result.to_string().len());
        if args.get("max_bytes").is_none() {
            assert!(
                result["traced_symbols"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["name"] == "borrow")
            );
        }
        for v in [&mut expected, &mut result] {
            v.as_object_mut().unwrap().remove("traced_files");
            v.as_object_mut().unwrap().remove("traced_symbols");
            v["budget"].as_object_mut().unwrap().remove("used_bytes");
            v["budget"]
                .as_object_mut()
                .unwrap()
                .remove("estimated_tokens");
        }
        assert_eq!(result, expected, "{args}");
    }
    s.finish();
}

#[test]
fn override_identity_and_compliance_are_checked_across_the_entire_target() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    let dir = app.join("product/overrides/rust-backend/design-rules/domain");
    for name in ["a", "b"] {
        write_file(
            &dir.join(format!("{name}.toml")),
            "[metadata]\nrule_id='product-loans'\n",
        );
    }
    write_file(&dir.join("c.toml"), "[rule]\nname='New'\n");
    let mut s = McpSession::spawn(|_| {});
    let audit = call(&mut s, root, "hachi_audit", json!({}));
    assert_eq!(audit["summary"]["by_category"]["override"], 5, "{audit}");
    for (code, count) in [
        ("duplicate_rule_id", 2),
        ("missing_rule_id", 1),
        ("missing_compliance_row", 2),
    ] {
        assert_eq!(
            audit["findings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["code"] == code && f["severity"] == "error")
                .count(),
            count
        );
    }
    let path = dir.join("a.toml");
    let scoped = call(
        &mut s,
        root,
        "hachi_audit",
        json!({"scope":"path","path":path.strip_prefix(root).unwrap()}),
    );
    assert!(has(&scoped, "duplicate_rule_id"));
    assert_eq!(scoped["summary"]["by_category"]["override"], 2);
    write_file(&dir.join("b.toml"), "[metadata]\nrule_id='loan'\n");
    write_file(
        &app.join("product/compliance/rust-backend.md"),
        "| Rule ID | Description | Compliance Scan Prompt |\n|---|---|---|\n| loan | Policy | Check loan |\n| product-loans | Loans | Check loans |\n",
    );
    let report = call(&mut s, root, "hachi_audit", json!({}));
    assert!(has(&report, "duplicate_rule_id"));
    assert!(!has(&report, "missing_compliance_row"));
    s.finish();
}

#[test]
fn configuration_parent_includes_nested_invalid_and_unreadable_overrides() {
    let tmp = repo();
    let root = tmp.path();
    let dir =
        root.join(".code-generation-config/product/overrides/rust-backend/design-rules/domain");
    write_file(&dir.join("malformed.toml"), "[broken");
    fs::write(dir.join("invalid.toml"), [0xff, 0xfe]).unwrap();
    write_file(&dir.join("large.toml"), &" ".repeat(2_097_153));
    let mut s = McpSession::spawn(|_| {});
    for args in [
        json!({}),
        json!({"scope":"path","path":".code-generation-config"}),
        json!({"scope":"path","path":".code-generation-config/product"}),
    ] {
        let result = call(&mut s, root, "hachi_audit", args);
        assert!(!has(&result, "unowned_path"), "{result}");
        assert_eq!(
            result["findings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["code"] == "invalid_override")
                .count(),
            3,
            "{result}"
        );
    }
    let result = call(
        &mut s,
        root,
        "hachi_audit",
        json!({"scope":"target","target":"rust-sdk"}),
    );
    assert!(!has(&result, "invalid_override"));
    let trace = call(&mut s, root, "hachi_trace", json!({"module":"loans"}));
    assert_eq!(trace["files"][0]["path"], FILE);
    let impact = call(&mut s, root, "hachi_impact", json!({"contract":"routes"}));
    assert_eq!(impact["traced_symbols"][0]["name"], "borrow");
    s.finish();
}

#[test]
fn product_layout_with_a_rule_id_supplies_files_and_governs_checks() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    let layout = "product/overrides/rust-backend/folder-structures/domain/custom.toml";
    write_file(
        &app.join(layout),
        "[metadata]\nrule_id='product-layout'\n[paths]\napp_path='crates/{module}/domain/src/custom'\n[files]\nmain_file='{name}.rs'\n",
    );
    write_file(
        &app.join("product/compliance/rust-backend.md"),
        "| Rule ID | Description | Compliance Scan Prompt |\n|---|---|---|\n| product-layout | Custom | Check files |\n",
    );
    let path = "backend/crates/loans/domain/src/custom/todo.rs";
    write_file(&root.join(path), "");
    let mut s = McpSession::spawn(|_| {});
    for args in [json!({}), json!({"scope":"path","path":path})] {
        let report = call(&mut s, root, "hachi_audit", args);
        assert!(!has(&report, "undeclared_file"), "{report}");
        assert_eq!(report["summary"]["by_category"]["override"], 0);
    }
    let trace = call(
        &mut s,
        root,
        "hachi_trace",
        json!({"rule":"product-layout"}),
    );
    assert_eq!(trace["rules"][0]["path"], layout);
    s.finish();
}

#[test]
fn swift_package_layers_and_test_targets_resolve_in_both_directions() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    let mut manifest = "[targets]\nactive=['swift-sdk','swift-app','macos-app']\n".to_string();
    let sdk = "ios/swift-sdk/Sources/AcmeLoans";
    let mut files = Vec::new();
    for (layer, tail) in [
        ("domain", "Domain/Errors/LoanError.swift"),
        ("application", "Application/UseCases/Borrow.swift"),
        ("infrastructure", "Infrastructure/Storage/Store.swift"),
        ("api", "Api/Models/Loan.swift"),
    ] {
        files.push(("swift-sdk", layer, format!("{sdk}{tail}")));
    }
    for (target, prefix, layers) in [
        (
            "swift-sdk",
            "ios",
            "'domain','application','infrastructure','api'",
        ),
        ("swift-app", "ios", "'presentation'"),
        ("macos-app", "macos", "'presentation'"),
    ] {
        manifest.push_str(&format!(
            "[[modules]]\nname='loans'\ntarget='{target}'\nlayers=[{layers}]\nfeatures=['LF-02']\n"
        ));
        if target != "swift-sdk" {
            files.push((
                target,
                "presentation",
                format!("{prefix}/{target}/Sources/AcmeFeatureLoans/Screens/Detail.swift"),
            ));
            files.push((target,"presentation",format!("{prefix}/{target}/Tests/AcmeFeatureLoansTests/ViewModels/DetailViewModelTests.swift")));
        }
    }
    for rel in [
        "_cross_target/folder-structures/repo.toml",
        "swift-sdk/folder-structures/domain/errors.toml",
    ] {
        write_file(
            &app.join("stack").join(rel),
            &fs::read_to_string(real_stack_root().join(rel)).unwrap(),
        );
    }
    write_file(&app.join("product/product.toml"), &manifest);
    for (_, _, file) in &files {
        write_file(&root.join(file), "");
    }
    let mut s = McpSession::spawn(|_| {});
    let feature = call(&mut s, root, "hachi_trace", json!({"feature":"LF-02"}));
    assert_eq!(feature["tests"].as_array().unwrap().len(), 2);
    for (target, layer, path) in files {
        let reverse = call(&mut s, root, "hachi_trace", json!({"path":path}));
        let module = call(
            &mut s,
            root,
            "hachi_trace",
            json!({"module":"loans","target":target}),
        );
        for trace in [&reverse, &module, &feature] {
            assert!(
                trace["files"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["path"] == path && f["module"] == "loans" && f["layer"] == layer),
                "{trace}"
            );
            if path.contains("/Tests/") {
                assert!(trace["tests"].as_array().unwrap().contains(&json!(path)));
            }
        }
        assert_eq!(reverse["features"], json!(["LF-02"]));
    }
    for args in [
        json!({}),
        json!({"scope":"module","module":"loans"}),
        json!({"scope":"target","target":"swift-sdk"}),
    ] {
        let audit = call(&mut s, root, "hachi_audit", args);
        assert_eq!(audit["summary"]["by_category"]["structural"], 0, "{audit}");
    }
    s.finish();
}

#[test]
fn web_apps_share_slice_declarations_without_requiring_sibling_files() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    for rel in [
        "_cross_target/folder-structures/repo.toml",
        "react-web/folder-structures/features/components.toml",
        "react-web/folder-structures/entities/components.toml",
        "react-web/folder-structures/security-headers.toml",
    ] {
        write_file(
            &app.join("stack").join(rel),
            &fs::read_to_string(real_stack_root().join(rel)).unwrap(),
        );
    }
    let mut manifest = "[targets]\nactive=['react-web']\n".to_string();
    for (name, layer) in [("loans", "features"), ("loan", "entities"), ("web", "app")] {
        manifest.push_str(&format!(
            "[[modules]]\nname='{name}'\ntarget='react-web'\nlayers=['{layer}']\n"
        ));
    }
    write_file(&app.join("product/product.toml"), &manifest);
    let source = "web/apps/staff/src/features/loans/components/BorrowButton.tsx";
    write_file(&root.join(source), "");
    fs::create_dir_all(root.join("web/apps/web/src/app")).unwrap();
    let security = "web/apps/web/security-headers.ts";
    write_file(&root.join(security), "");
    for slice in ["features/loans", "entities/loan"] {
        write_file(
            &root.join(format!("web/apps/staff/src/{slice}/index.ts")),
            "export { BorrowButton } from './components/BorrowButton';",
        );
    }
    let mut s = McpSession::spawn(|_| {});
    for args in [
        json!({}),
        json!({"scope":"path","path":"web/apps/web"}),
        json!({"scope":"path","path":security}),
    ] {
        let audit = call(&mut s, root, "hachi_audit", args);
        assert_eq!(audit["summary"]["by_category"]["structural"], 0, "{audit}");
    }
    let web = call(&mut s, root, "hachi_trace", json!({"path":security}));
    assert_eq!(web["files"][0]["module"], "web");
    let result = call(&mut s, root, "hachi_impact", json!({"paths":[source]}));
    for key in ["affected_targets", "declared_impacts"] {
        assert!(
            result[key]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["target"] == "react-web"
                    && r["role"] == "owner"
                    && r["provenance"] == "Declared"),
            "{result}"
        );
    }
    assert_eq!(result["traced_files"][0]["layer"], "features");
    let invalid = "web/apps/staff/src/features/loans/misplaced/index.ts";
    write_file(&root.join(invalid), "");
    let result = call(
        &mut s,
        root,
        "hachi_audit",
        json!({"scope":"path","path":invalid}),
    );
    assert!(has(&result, "undeclared_file"));
    s.finish();
}

#[test]
fn rule_scope_matches_module_layers_features_and_contracts_in_both_directions() {
    let tmp = repo();
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    write_file(
        &app.join("product/product.toml"),
        "[targets]\nactive=['rust-backend','rust-sdk']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nlayers=['domain','application']\nfeatures=['LF-02']\n[[modules]]\nname='accounts'\ntarget='rust-backend'\nlayers=['domain']\nfeatures=['AF-01']\n",
    );
    write_file(
        &app.join("product/features/feature-scope.toml"),
        "[phases]\nphase_1=['LF-02','AF-01']\n[[features]]\nid='LF-02'\n[[features]]\nid='AF-01'\n",
    );
    let rule = "rust-backend/design-rules/application/service.toml";
    write_file(
        &app.join("stack").join(rule),
        "[metadata]\nrule_id='service'\nlayer='application'\n",
    );
    write_file(
        &app.join("product/contracts/accounts.toml"),
        "id='accounts'\nproducer='rust-backend'\nfeature='AF-01'\n",
    );
    let account = "backend/crates/accounts/domain/src/lib.rs";
    let service = "backend/crates/loans/application/src/lib.rs";
    write_file(&root.join(account), "fn account() {}");
    write_file(&root.join(service), "fn service() {}");
    let mut s = McpSession::spawn(|_| {});
    for tool in ["hachi_trace", "hachi_impact"] {
        let plain = call(&mut s, root, tool, json!({"rule":rule}));
        let prefixed = call(&mut s, root, tool, json!({"rule":format!("./{rule}")}));
        assert_eq!(plain, prefixed);
        let files = if tool == "hachi_trace" {
            "files"
        } else {
            "traced_files"
        };
        assert_eq!(plain[files].as_array().unwrap().len(), 1, "{plain}");
        assert_eq!(plain[files][0]["path"], service);
    }
    let trace = call(&mut s, root, "hachi_trace", json!({"rule":"service"}));
    assert_eq!(trace["modules"].as_array().unwrap().len(), 1);
    assert_eq!(trace["modules"][0]["name"], "loans");
    assert_eq!(trace["features"], json!(["LF-02"]));
    assert_eq!(trace["contracts"].as_array().unwrap().len(), 1);
    assert_eq!(trace["contracts"][0]["id"], "routes");
    for args in [
        json!({"module":"accounts"}),
        json!({"path":account}),
        json!({"feature":"AF-01"}),
    ] {
        let result = call(&mut s, root, "hachi_trace", args);
        assert_eq!(result["rules"].as_array().unwrap().len(), 1, "{result}");
        assert_eq!(result["rules"][0]["path"], RULE);
    }
    s.finish();
}

#[test]
fn migrations_resolve_layers_per_bound_target_and_skip_inactive_bindings() {
    let tmp = repo();
    let root = tmp.path();
    let shared = "_cross_target/design-rules/shared/loans.toml";
    let inactive = "_cross_target/design-rules/shared/desktop.toml";
    for (dir, target, layer) in [
        ("old", "rust-backend", "domain"),
        ("new", "rust-sdk", "application"),
    ] {
        write_file(
            &root.join(dir).join(shared),
            &format!("[metadata]\nbinds=['{target}']\nlayer='{layer}'\n"),
        );
        write_file(
            &root.join(dir).join(inactive),
            &format!("[metadata]\nbinds=['desktop']\nlayer='{layer}'\n"),
        );
    }
    let mut manifest = "[targets]\nactive=['rust-backend','rust-sdk']\n".to_string();
    for (target, name, layer) in [
        ("rust-backend", "loans", "domain"),
        ("rust-backend", "other", "application"),
        ("rust-sdk", "loans", "application"),
        ("rust-sdk", "other", "domain"),
    ] {
        manifest.push_str(&format!(
            "[[modules]]\nname='{name}'\ntarget='{target}'\nlayers=['{layer}']\n"
        ));
    }
    write_file(
        &root.join(".code-generation-config/product/product.toml"),
        &manifest,
    );
    let sdk = "sdk/crates/loans/application/src/lib.rs";
    for path in [
        sdk,
        "backend/crates/other/application/src/lib.rs",
        "sdk/crates/other/domain/src/lib.rs",
    ] {
        write_file(&root.join(path), "");
    }
    let mut s = McpSession::spawn(|_| {});
    for (target, files) in [
        ("", json!([FILE, sdk])),
        ("rust-backend", json!([FILE])),
        ("rust-sdk", json!([sdk])),
    ] {
        let mut args = json!({"scope":"stack-upgrade","from":"old","to":"new"});
        if !target.is_empty() {
            args["target"] = json!(target);
        }
        let report = call(&mut s, root, "hachi_audit", args);
        assert_eq!(report["summary"]["total"], 1, "{report}");
        let tasks = report["migration_tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0]["path"], shared);
        assert_eq!(tasks[0]["impacted_files"], files);
        let modules = tasks[0]["impacted_modules"].as_array().unwrap();
        assert_eq!(modules.len(), files.as_array().unwrap().len());
        assert!(modules.iter().all(|m| m["name"] == "loans"));
    }
    s.finish();
}

#[cfg(unix)]
#[test]
fn denied_source_reads_warn_even_for_direct_path_queries() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = repo();
    let root = tmp.path();
    let file = root.join(FILE);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&file).is_ok() {
        return;
    }
    let mut s = McpSession::spawn(|_| {});
    for args in [json!({}), json!({"scope":"path","path":FILE})] {
        let report = call(&mut s, root, "hachi_audit", args);
        assert!(has(&report, "source_unavailable"), "{report}");
    }
    let trace = call(&mut s, root, "hachi_trace", json!({"path":FILE}));
    assert!(
        trace["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["source"] == FILE)
    );
    let impact = call(&mut s, root, "hachi_impact", json!({"paths":[FILE]}));
    assert_eq!(impact["warnings"], json!([]));
    assert_eq!(impact["budget"]["truncated"], false);
    s.finish();
}

#[test]
fn read_only_docs_can_return_more_than_one_apply_frame() {
    let tmp = repo();
    let root = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let body: String = (0..44)
        .map(|n| format!("pub fn borrow{n}(a: u32, b: u32, c: u32) {{}}\n"))
        .collect();
    let paths: Vec<_> = (0..100).map(|n| format!("backend/file{n}.rs")).collect();
    for path in &paths {
        write_file(&root.join(path), &body);
    }
    let response = s.call(
        "hachi_docs",
        json!({"repo_dir":root,"action":"audit","target":"rust-backend","paths":paths}),
    );
    assert_eq!(
        response["result"]["isError"],
        false,
        "{}",
        tool_text(&response)
    );
    assert!(
        tool_text(&response).len() > 4 * 1024 * 1024,
        "{}",
        tool_text(&response).len()
    );
    let audit = &response["result"]["structuredContent"];
    assert_eq!(audit["operations"], json!([]));
    assert_eq!(audit["findings"].as_array().unwrap().len(), 17_600);
    s.finish();
}

#[cfg(unix)]
#[test]
fn inaccessible_overrides_are_reindexed_when_read_access_returns() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = repo();
    let root = tmp.path();
    let override_file = root.join(
        ".code-generation-config/product/overrides/rust-backend/design-rules/domain/custom.toml",
    );
    write_file(
        &override_file,
        "[metadata]\nrule_id='custom-rule'\nlayer='domain'\n",
    );
    fs::set_permissions(&override_file, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&override_file).is_ok() {
        return;
    }
    let mut s = McpSession::spawn(|_| {});
    let audit = call(&mut s, root, "hachi_audit", json!({}));
    assert!(has(&audit, "invalid_override"));
    fs::set_permissions(&override_file, fs::Permissions::from_mode(0o600)).unwrap();
    let trace = call(&mut s, root, "hachi_trace", json!({"rule":"custom-rule"}));
    assert_eq!(trace["files"][0]["path"], FILE);
    s.finish();
}

#[test]
fn diff_reuses_source_layout_findings_and_recommends_workspace_checks_once() {
    let tmp = repo();
    let root = tmp.path();
    fs::rename(root.join(".code-generation-config"), root.join(".hachi")).unwrap();
    init_review_repo(root);
    review_revision(root, None);
    let misplaced = "backend/crates/loans/domain/src/other/loan.rs";
    let undeclared = "sdk/crates/unknown/src/lib.rs";
    write_file(&root.join(misplaced), "pub fn other() {}");
    write_file(&root.join(undeclared), "pub fn other() {}");
    let mut s = McpSession::spawn(|_| {});
    let audit = call(&mut s, root, "hachi_audit", json!({}));
    let diff = call(
        &mut s,
        root,
        "hachi_review_diff",
        json!({"include_untracked":true}),
    );
    for path in [misplaced, undeclared] {
        let expected = audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == path && f["category"] == "structural")
            .unwrap();
        assert!(
            diff["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == expected["code"]
                    && f["path"] == path
                    && f["severity"] == expected["severity"]),
            "{diff}"
        );
    }
    assert_eq!(
        diff["recommended_commands"],
        json!([
            "cd backend && cargo fmt --check",
            "cd backend && cargo clippy --all-targets -- -D warnings",
            "cd backend && cargo test --workspace",
            "cd sdk && cargo fmt --check",
            "cd sdk && cargo clippy --all-targets -- -D warnings",
            "cd sdk && cargo test --workspace"
        ])
    );
    review_revision(root, Some("HEAD"));
    fs::remove_file(root.join(misplaced)).unwrap();
    let diff = call(&mut s, root, "hachi_review_diff", json!({}));
    assert!(!has(&diff, "undeclared_file"));
    s.finish();
}

fn review_workspace_registry(root: &Path) -> toml::Value {
    write_legacy_app(root, &[]);
    let app = root.join(".code-generation-config");
    let registry = "_cross_target/folder-structures/repo.toml";
    let source = fs::read_to_string(real_stack_root().join(registry)).unwrap();
    write_file(&app.join("stack").join(registry), &source);
    source.parse().unwrap()
}

#[test]
fn diff_keeps_native_recipes_separate_and_deduplicates_shared_android_builds() {
    let tmp = TempDir::new("review-workspaces");
    let root = tmp.path();
    let app = root.join(".code-generation-config");
    let data = review_workspace_registry(root);
    let recipes = &data["justfile_recipes"]["fan_out"];
    let native = [
        "cpp-backend",
        "cpp-sdk",
        "cpp-runtime",
        "c-backend",
        "c-sdk",
        "c-runtime",
        "goose-backend",
        "goose-sdk",
        "goose-runtime",
    ];
    let workspaces = [
        ("swift-sdk", "ios/swift-sdk", "Sources/Item.swift"),
        ("swift-app", "ios/swift-app", "App/Item.swift"),
        ("watchos-app", "ios/watchos-app", "App/Item.swift"),
        ("macos-app", "macos/macos-app", "App/Item.swift"),
        ("graphics", "graphics", "crates/pixel/src/lib.rs"),
        (
            "python-worker",
            "workers/catalog_worker",
            "src/catalog_worker/item.py",
        ),
        (
            "browser-extension",
            "web/extensions/browser-extension",
            "src/item.ts",
        ),
    ];
    let mut active = native.to_vec();
    active.extend(workspaces.map(|(target, _, _)| target));
    active.extend(["_cross_target", "kotlin-app", "kotlin-sdk"]);
    write_file(
        &app.join("product/product.toml"),
        &format!("[targets]\nactive={}\n", json!(active)),
    );
    init_review_repo(root);
    review_revision(root, None);
    for target in native {
        let ext = target.split_once('-').unwrap().0;
        write_file(
            &root.join(format!("{target}/modules/books/domain/item.{ext}")),
            "",
        );
    }
    for (_, dir, path) in workspaces {
        write_file(&root.join(dir).join(path), "");
    }
    for path in [
        "android/feature/catalog/Item.kt",
        "android/sdk/catalog/Item.kt",
    ] {
        write_file(&root.join(path), "class Item");
    }
    let mut session = McpSession::spawn(|_| {});
    let diff = call(
        &mut session,
        root,
        "hachi_review_diff",
        json!({"include_untracked":true,"max_bytes":65536}),
    );
    let commands = diff["recommended_commands"].as_array().unwrap();
    for target in native {
        for role in ["lint", "test"] {
            let expected = &recipes[target.replace('-', "_")][role];
            assert!(
                expected.is_str() && commands.contains(&json!(expected)),
                "{target} {role}: {commands:?}"
            );
        }
    }
    let android = commands
        .iter()
        .filter_map(Value::as_str)
        .filter(|c| c.starts_with("cd android && "))
        .collect::<Vec<_>>();
    assert_eq!(android.len(), 1);
    let tasks = android[0].split_ascii_whitespace().collect::<Vec<_>>();
    for target in ["kotlin-sdk", "kotlin-app", "wear-app"] {
        for task in recipes["android"]["tasks"][target].as_array().unwrap() {
            let task = task.as_str().unwrap();
            let expected = !matches!(task, "wearCheck" | "wearScreenshotCheck" | "tileCheck");
            assert_eq!(
                tasks.iter().filter(|&&t| t == task).count(),
                usize::from(expected),
                "{task}"
            );
        }
    }
    for role in ["lint", "test"] {
        let expected = recipes["workers"][role]
            .as_str()
            .unwrap()
            .replace("{worker_package}", "catalog_worker")
            .replace("\\\n", "")
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(commands.contains(&json!(expected)), "{commands:?}");
    }
    for (_, dir, _) in workspaces {
        let prefix = format!("cd {dir} && ");
        assert!(
            commands
                .iter()
                .any(|c| c.as_str().unwrap().starts_with(&prefix)),
            "{dir}: {commands:?}"
        );
    }
    assert!(commands.contains(&json!("cd ios/swift-sdk && swift test")));
    for (dir, check) in [
        ("ios/swift-app", "Extensions UITests"),
        ("macos/macos-app", "UITests"),
        ("macos/macos-app", "./scripts/check-entitlements.sh"),
        ("ios/watchos-app", "Widgets"),
    ] {
        let prefix = format!("cd {dir} && ");
        assert!(
            commands
                .iter()
                .filter_map(Value::as_str)
                .any(|c| { c.starts_with(&prefix) && c.contains(check) }),
            "{dir} lacks {check}: {commands:?}"
        );
    }
    for command in commands {
        let command = command.as_str().unwrap();
        assert!(!command.contains("xtask"), "{command}");
        if command.ends_with("swift test") {
            assert!(command.starts_with("cd ios/swift-sdk && "));
        }
        if command.starts_with("cd graphics && cargo test") {
            assert!(command.contains("--exclude android-cdylib"));
            assert!(command.contains("--exclude webgpu-cdylib"));
        }
    }
    session.finish();
}

#[test]
fn diff_scopes_android_tasks_and_validates_worker_directory_names() {
    let tmp = TempDir::new("review-worker-paths");
    let root = tmp.path();
    review_workspace_registry(root);
    let app = root.join(".code-generation-config");
    write_file(
        &app.join("product/product.toml"),
        "[targets]\nactive=['_cross_target','python-worker','wear-app','kotlin-app','kotlin-sdk']\n",
    );
    init_review_repo(root);
    review_revision(root, None);
    let mut session = McpSession::spawn(|_| {});
    let mut commands = || {
        call(
            &mut session,
            root,
            "hachi_review_diff",
            json!({"include_untracked":true}),
        )["recommended_commands"]
            .clone()
    };
    write_file(&root.join("workers/catalog$(date)_worker/src/item.py"), "");
    for (workspace, checks) in [
        (
            "sdk",
            "konsistCheck checkDependencyOwners checkLayerEdges checkBindingsDrift checkNativeLibraries test",
        ),
        (
            "app",
            "konsistCheck localeParityCheck check16KbAlignment test screenshotCheck",
        ),
        (
            "wear",
            "localeParityCheck check16KbAlignment wearCheck test wearScreenshotCheck tileCheck",
        ),
    ] {
        let path = root.join(format!("android/{workspace}/catalog/Item.kt"));
        write_file(&path, "class Item");
        assert_eq!(
            commands(),
            json!([format!("cd android && ./gradlew lint ktlintCheck {checks}")])
        );
        fs::remove_file(path).unwrap();
    }
    write_file(&root.join("workers/library_worker/pyproject.toml"), "");
    assert_eq!(commands(), json!([]));
    let identity = app.join("config/project.toml");
    write_file(&identity, "[project]\nname='bad; echo ignored'\n");
    assert_eq!(commands(), json!([]));
    write_file(&identity, "[project]\nname='library'\n");
    assert_eq!(
        commands(),
        json!([
            "cd workers/library_worker && ruff check . && ruff format --check . && mypy --strict src tests",
            "cd workers/library_worker && pytest"
        ])
    );
    session.finish();
}

#[test]
fn docs_schema_exposes_direct_and_included_constraints() {
    let tmp = repo();
    let root = tmp.path();
    let stack = root.join(".code-generation-config/stack");
    write_file(
        &stack.join("rust-backend/comment-structures/domain/function.toml"),
        r#"
[[sections]]
name="Summary"
min_words=7
[[sections]]
name="Parameters"
validation="min_length: 3"
[[sections]]
type="include"
path=".hachi/stack/_cross_target/comment-structures/_stakeholder_metadata.toml"
"#,
    );
    write_file(
        &stack.join("_cross_target/comment-structures/_stakeholder_metadata.toml"),
        "[[sections]]\nname='Created_on'\nformat='DD-MMM-YYYY'\nrequired=true\n",
    );
    let mut s = McpSession::spawn(|_| {});
    let result = call(
        &mut s,
        root,
        "hachi_docs",
        json!({"target":"rust-backend","action":"schema"}),
    );
    let schema = &result["schemas"][0];
    assert_eq!(
        schema["section_min_words"],
        json!({"Summary":7,"Parameters":3}),
        "{result}"
    );
    assert_eq!(schema["date_format"], "DD-MMM-YYYY");
    assert_eq!(schema["date_example"], "22nd-Oct-2026");
    s.finish();
}
