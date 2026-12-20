//! A Git-only environment exercises the actual executable, including MCP.
use super::*;
use shared_serialization_infrastructure::serde_json;
use std::os::unix::fs::symlink;

#[path = "native/dispatch.rs"]
mod dispatch;

fn fixture() -> (TempDir, PathBuf, PathBuf) {
    let tmp = TempDir::new("native");
    let app = tmp.path().join("app");
    let bin = tmp.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let git = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git")
        .canonicalize()
        .unwrap();
    symlink(git, bin.join("git")).unwrap();
    write_file(
        &app.join(".hachi/config/project.toml"),
        "[project]\nname='bronze-rocket'\ndisplay_name='Bronze Rocket'\nenv_prefix='BRNZ'\nc_prefix='bzl'\n",
    );
    write_file(
        &app.join(".hachi/product/product.toml"),
        "[targets]\nactive=['rust-sdk','typescript-sdk']\n",
    );
    write_file(&app.join("sdk/src/mod.rs"), "pub mod accounts;\n");
    run_git(&app, &["init", "-q"]);
    run_git(&app, &["add", "sdk"]);
    (tmp, app, bin)
}

fn configure(cmd: &mut Command, bin: &Path) {
    cmd.env("HACHI_LOCAL_PATH", real_stack_root())
        .env("HACHI_OFFLINE", "1")
        .env("HACHI_PYTHON", bin.join("no-python"))
        .env("PATH", bin);
}

#[test]
fn current_pins_need_only_git_and_keep_mcp_failures() {
    let (_tmp, app, bin) = fixture();
    for (args, expected) in [
        (&["boundaries"][..], "check-boundaries: OK"),
        (&["module-files"][..], "check_module_files: no violations"),
        (&["rename", "--check"][..], "rename-check: OK"),
    ] {
        let mut cmd = hachi_cmd(&app);
        configure(&mut cmd, &bin);
        let output = cmd.args(args).output().unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains(expected),
            "{output:?}"
        );
    }
    let mut session = McpSession::spawn(|cmd| configure(cmd, &bin));
    let mut call = |name: &str| {
        let response = session.call("hachi_run_gates", json!({"repo_path":app,"gate":name}));
        let output: Value =
            serde_json::from_str(tool_text(&response)).unwrap_or_else(|_| panic!("{response}"));
        assert!(
            output["command"].as_str().unwrap().contains("(native pin)"),
            "{output}"
        );
        assert_eq!(
            response["result"]["isError"],
            !output["passed"].as_bool().unwrap()
        );
        output
    };
    assert_eq!(call("boundaries")["exit_code"], 0);
    let module = app.join("sdk/src/mod.rs");
    let original = fs::read_to_string(&module).unwrap();
    let clean = call("module-files");
    assert_eq!(clean["exit_code"], 0);
    // A second request reads tracked content again, even at the same length.
    let invalid = "pub struct Wrong;\n";
    assert_eq!(invalid.len(), original.len());
    write_file(&module, invalid);
    let issue = call("module-files");
    assert_eq!(issue["exit_code"], 1, "{issue}");
    assert!(
        issue["stdout"]
            .as_str()
            .unwrap()
            .contains("sdk/src/mod.rs:1")
    );
    assert!(
        issue["stderr"]
            .as_str()
            .unwrap()
            .starts_with("check_module_files: 1 violation(s)")
    );
    write_file(&module, &original);
    assert_eq!(call("module-files"), clean);
    write_file(
        &app.join("ts-sdk/package.json"),
        r#"{"dependencies":{"p":"file:linked/pkg"}}"#,
    );
    run_git(&app, &["add", "ts-sdk/package.json"]);
    symlink("../sdk", app.join("ts-sdk/linked")).unwrap();
    let local = call("boundaries");
    assert!(
        !local["stdout"]
            .as_str()
            .unwrap()
            .contains("outside the repo"),
        "{local}"
    );
    fs::remove_file(app.join("ts-sdk/linked")).unwrap();
    symlink("../../external", app.join("ts-sdk/linked")).unwrap();
    let external = call("boundaries");
    assert_eq!(external["exit_code"], 1, "{external}");
    assert!(
        external["stdout"]
            .as_str()
            .unwrap()
            .contains("outside the repo"),
        "{external}"
    );
    session.finish();
}

#[test]
fn non_utf8_gradle_comments_do_not_hide_dependencies_or_abort_the_gate() {
    let (_tmp, app, bin) = fixture();
    let path = app.join("android/app/build.gradle.kts");
    write_file(&path, "");
    fs::write(
        &path,
        b"// caf\xe9\ndependencies { implementation(project(\":sdk:runtime\")) }\n",
    )
    .unwrap();
    run_git(&app, &["add", "android"]);
    let run = || {
        let mut cmd = hachi_cmd(&app);
        configure(&mut cmd, &bin);
        cmd.arg("boundaries").output().unwrap()
    };
    let valid = run();
    assert!(valid.status.success(), "{valid:?}");
    fs::write(
        &path,
        b"// caf\xe9\ndependencies { implementation(project(\":sdk:orders:domain\")) }\n",
    )
    .unwrap();
    let invalid = run();
    assert_eq!(invalid.status.code(), Some(1), "{invalid:?}");
    assert!(String::from_utf8_lossy(&invalid.stdout).contains(":sdk:orders:domain"));
}

#[test]
fn selected_config_only_and_untracked_contract_mode_are_authoritative() {
    let (_tmp, app, bin) = fixture();
    let old = app.join(
        ".code-generation-config/product/overrides/rust-backend/design-rules/x/agent-split.toml",
    );
    write_file(&old, "invalid = [");
    run_git(&app, &["add", ".code-generation-config"]);
    let run = || {
        let mut cmd = hachi_cmd(&app);
        configure(&mut cmd, &bin);
        cmd.arg("boundaries").output().unwrap()
    };
    let output = run();
    assert!(output.status.success(), "{output:?}");
    write_file(&app.join(".hachi/contracts.toml"), "mode='unknown'\n");
    let issue = run();
    assert_eq!(issue.status.code(), Some(1), "{issue:?}");
    assert!(String::from_utf8_lossy(&issue.stdout).contains("unknown contracts mode"));
    fs::remove_file(app.join(".hachi/contracts.toml")).unwrap();
    for name in [".hachi/contracts.toml", "contracts.lock.json"] {
        let entry = app.join(name);
        fs::create_dir(&entry).unwrap();
        let refused = run();
        assert_eq!(refused.status.code(), Some(2), "{refused:?}");
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains(name),
            "{refused:?}"
        );
        fs::remove_dir(&entry).unwrap();
    }
    write_file(&app.join("contracts.lock.json"), "{}");
    assert!(run().status.success());
    fs::remove_file(app.join("contracts.lock.json")).unwrap();
    fs::remove_file(app.join("sdk/src/mod.rs")).unwrap();
    symlink(
        "../../.hachi/config/project.toml",
        app.join("sdk/src/mod.rs"),
    )
    .unwrap();
    let refused = run();
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("symbolic link"));
}

#[test]
fn configuration_runs_all_checks_once_and_queries_scopes_with_no_interpreter() {
    let (tmp, app, bin) = fixture();
    let stack = tmp.path().join("stack");
    write_file(&stack.join("STACK.md"), "Stack version 1.4.6.\n");
    let source = stack.join("repo-scripts/gates.toml");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::copy(real_stack_root().join("repo-scripts/gates.toml"), &source).unwrap();
    write_file(
        &stack.join("_cross_target/folder-structures/repo.toml"),
        "[targets.rust-sdk]\nstatus='active'\nroots=['sdk/']\nlanguages=['rust']\nbuilds=['sdk']\n",
    );
    write_file(
        &stack.join("_cross_target/design-rules/r.toml"),
        "[metadata]\nrule_id='ownership'\nbinds=['rust-sdk']\n",
    );
    write_file(
        &stack.join("templates/onboarding.toml"),
        "steps=[{step=1,title='Config',why='project',files=['config/project.toml'],needs_targets=[],after=[]}]\n",
    );
    write_file(&stack.join("templates/config/project.toml"), "");
    write_file(
        &stack.join("examples/other/config/project.toml"),
        "malformed =[",
    );
    let run = |args: &[&str]| {
        let mut cmd = hachi_cmd(&app);
        configure(&mut cmd, &bin);
        cmd.env("HACHI_LOCAL_PATH", &stack)
            .arg("check")
            .args(args)
            .output()
            .unwrap()
    };
    let bindings = run(&["--binds", "rust-sdk"]);
    assert!(bindings.status.success(), "{bindings:?}");
    assert!(String::from_utf8_lossy(&bindings.stdout).contains("[metadata] (ownership)"));
    let invalid = run(&["--binds", "unknown"]);
    assert_eq!(invalid.status.code(), Some(2), "{invalid:?}");
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("not a registered target"));
    let issue = run(&[]);
    assert_eq!(issue.status.code(), Some(1), "{issue:?}");
    let text = String::from_utf8(issue.stdout).unwrap();
    assert!(text.contains("dependency_flow.module_policy"), "{text}");
    assert_eq!(
        text.lines()
            .filter(|s| s.starts_with("PASS  ") || s.starts_with("FAIL  "))
            .count(),
        19,
        "{text}"
    );
    assert!(
        text.contains("other: toml-parse: config/project.toml"),
        "{text}"
    );
    let todo = run(&["--todo"]);
    assert_eq!(todo.status.code(), Some(1), "{todo:?}");
    assert!(
        String::from_utf8_lossy(&todo.stdout).contains("of 19 checks passed"),
        "{todo:?}"
    );
    let mut session = McpSession::spawn(|cmd| {
        configure(cmd, &bin);
        cmd.env("HACHI_LOCAL_PATH", &stack);
    });
    let response = session.call("hachi_run_gates", json!({"repo_path":app,"gate":"check"}));
    let gate: Value = serde_json::from_str(tool_text(&response)).unwrap();
    assert_eq!(gate["exit_code"], 1, "{gate}");
    assert!(gate["command"].as_str().unwrap().contains("(native pin)"));
    assert_eq!(gate["stdout"], text);
    session.finish();
    // A customized source is never interpreted by a built-in reader.
    fs::remove_file(&source).unwrap();
    write_file(
        &stack.join("scripts/check_config.py"),
        "# customized --stack-root\n",
    );
    let legacy = run(&["--binds", "rust-sdk"]);
    assert!(!legacy.status.success(), "{legacy:?}");
    assert!(!String::from_utf8_lossy(&legacy.stdout).contains("ownership"));
}
