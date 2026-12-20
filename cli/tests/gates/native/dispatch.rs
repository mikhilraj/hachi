use super::*;
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

#[test]
fn a_descriptor_allows_exactly_one_supported_engine() {
    let (tmp, app, bin) = fixture();
    let stack = tmp.path().join("stack");
    fs::create_dir_all(stack.join("_cross_target")).unwrap();
    write_file(&stack.join("STACK.md"), "Stack version 1.4.6.\n");
    let manifest = stack.join("repo-scripts/gates.toml");
    let engine = "engine = \"hachi-native-v1\"";
    let run = || {
        let mut cmd = hachi_cmd(&app);
        configure(&mut cmd, &bin);
        cmd.env("HACHI_LOCAL_PATH", &stack)
            .arg("module-files")
            .output()
            .unwrap()
    };
    for suffix in ["", "\n", "\r\n"] {
        write_file(&manifest, &format!("{engine}{suffix}"));
        let out = run();
        assert!(out.status.success(), "{out:?}");
    }
    for text in [
        "",
        "engine = \"hachi-native-v2\"",
        "engine = \"hachi-native-v1",
        "engine = \"hachi-native-v1\"\r",
        "engine = \"hachi-native-v1\"\n\n",
        "engine = \"hachi-native-v1\"\npath = 'elsewhere'\n",
    ] {
        write_file(&manifest, text);
        let out = run();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("gates.toml"),
            "{out:?}"
        );
    }
    write_file(&manifest, engine);
    for extra in [
        "scripts/check_config.py",
        "repo-scripts/rename.sh",
        "repo-scripts/extra",
    ] {
        let path = stack.join(extra);
        write_file(&path, "");
        assert!(!run().status.success(), "{extra}");
        fs::remove_file(path).unwrap();
    }
    let extra = stack.join("repo-scripts/extra");
    fs::create_dir(&extra).unwrap();
    assert!(!run().status.success());
    fs::remove_dir(extra).unwrap();
    let alias = stack.join("manifest.toml");
    fs::rename(&manifest, &alias).unwrap();
    symlink(&alias, &manifest).unwrap();
    assert!(!run().status.success());
    fs::remove_file(&manifest).unwrap();
    fs::create_dir(&manifest).unwrap();
    assert!(!run().status.success());
}

#[test]
fn example_is_a_single_non_linked_child_of_the_pinned_examples_folder() {
    let (tmp, app, bin) = fixture();
    let stack = tmp.path().join("stack");
    write_file(&stack.join("STACK.md"), "Stack version 1.4.6.\n");
    write_file(
        &stack.join("repo-scripts/gates.toml"),
        "engine = \"hachi-native-v1\"\n",
    );
    write_file(
        &stack.join("examples/demo/config/project.toml"),
        "[project]\n",
    );
    write_file(
        &stack.join("_cross_target/folder-structures/repo.toml"),
        "[targets.rust-sdk]\nstatus='active'\nroots=['sdk/']\n",
    );
    symlink(app.join(".hachi"), stack.join("examples/linked")).unwrap();
    let run = |name: &str| {
        let mut cmd = hachi_cmd(&app);
        configure(&mut cmd, &bin);
        cmd.env("HACHI_LOCAL_PATH", &stack)
            .args(["check", "--example", name, "--binds", "rust-sdk"])
            .output()
            .unwrap()
    };
    let good = run("demo");
    assert!(good.status.success(), "{good:?}");
    for name in [
        "",
        ".",
        "..",
        "./demo",
        "demo/",
        "demo/config",
        "demo\\config",
        "../examples/demo",
        "linked",
        "absent",
    ] {
        let out = run(name);
        assert!(!out.status.success(), "{name:?}: {out:?}");
    }
}

// The sole executable on PATH has Git's scope and index operations. A
// stalled index read must be cancelled directly by the original host.
fn stalled_git(bin: &Path) -> PathBuf {
    let git = bin.join("git");
    fs::remove_file(&git).unwrap();
    write_file(
        &git,
        r#"#!/bin/sh
case "$1" in
  rev-parse) pwd -P ;;
  ls-files) echo $$ > "$PATH/pid"; exec /bin/sleep 30 ;;
  *) exit 2 ;;
esac
"#,
    );
    fs::set_permissions(git, fs::Permissions::from_mode(0o755)).unwrap();
    bin.join("pid")
}

fn started(marker: &Path) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(pid) = fs::read_to_string(marker)
            .ok()
            .and_then(|s| s.trim().parse().ok())
        {
            return pid;
        }
        assert!(Instant::now() < deadline, "Git did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_gate_timeout_covers_git_and_bare_rename_never_lists_the_index() {
    let (_tmp, app, bin) = fixture();
    let marker = stalled_git(&bin);
    let run = |name: &str| {
        let mut cmd = hachi_cmd(&app);
        configure(&mut cmd, &bin);
        cmd.env("HACHI_GATE_TIMEOUT_SECS", "1")
            .env("HACHI_GIT_TIMEOUT_SECS", "60")
            .arg(name)
            .output()
            .unwrap()
    };
    let plan = run("rename");
    assert_eq!(plan.status.code(), Some(2), "{plan:?}");
    assert!(!plan.stdout.is_empty() && !marker.exists(), "{plan:?}");
    let out = run("module-files");
    assert_eq!(out.status.code(), Some(124), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("timed out after 1s"));
    assert!(wait_until_dead(started(&marker)));
}

#[test]
fn cancelling_a_native_gate_reaps_git_and_keeps_mcp_responsive() {
    let (_tmp, app, bin) = fixture();
    let marker = stalled_git(&bin);
    let (mut session, mut input, mut reader) = McpChild::spawn(|cmd| configure(cmd, &bin));
    mcp_handshake(&mut input, &mut reader);
    let call = json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{
        "name":"hachi_run_gates","arguments":{"repo_path":app,"gate":"boundaries"}}});
    writeln!(input, "{call}").unwrap();
    input.flush().unwrap();
    let pid = started(&marker);
    let cancel =
        json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":7}});
    writeln!(input, "{cancel}").unwrap();
    input.flush().unwrap();
    assert!(wait_until_dead(pid), "index process survived cancellation");
    let ping = json!({"jsonrpc":"2.0","id":8,"method":"ping"});
    writeln!(input, "{ping}").unwrap();
    input.flush().unwrap();
    let line = read_mcp_line(&mut reader, Duration::from_secs(5)).expect("missing response");
    let response: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(response["id"], 8, "{response}");
    drop(input);
    assert!(session.child.take().unwrap().wait().unwrap().success());
    assert!(read_mcp_line(&mut reader, Duration::ZERO).is_none());
}
