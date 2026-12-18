use super::*;

#[test]
fn fresh_init_check_and_tools_use_the_same_config_and_cached_tags() {
    let tmp = TempDir::new("modern-config");
    let (url, old, _) = create_fixture_stack_repo(tmp.path(), "stack", "offline");
    let stack = tmp.path().join("stack");
    run_git(&stack, &["tag", "v1.0.0", &old]);
    write_file(
        &stack.join("scripts/check_config.py"),
        r#"import sys
from pathlib import Path
app = Path(sys.argv[sys.argv.index("--app-root") + 1])
assert "--stack-root" in sys.argv and app.name == ".hachi"
assert (app / "product/product.toml").is_file()
print("checked modern config")
"#,
    );
    review_revision(&stack, Some("HEAD"));
    run_git(&stack, &["tag", "v1.0.2"]);
    let repo = tmp.path().join("consumer");
    let cache = tmp.path().join("cache");
    let cli = |args: &[&str]| {
        let out = hachi_cmd(&repo)
            .env_remove("HACHI_CACHE_DIR")
            .env("XDG_CACHE_HOME", &cache)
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
    cli(&["init", "--repo", &url, "--version", "v1.0.0"]);
    assert!(repo.join(".hachi/hachi.toml").is_file());
    assert!(!repo.join(".code-generation-config").exists());
    cli(&["upgrade", "v1.0.2", "--no-check"]);
    write_file(&repo.join(".code-generation-config/hachi.toml"), "invalid");
    assert!(cli(&["check", "--offline"]).contains("checked modern config"));
    let mut s = McpSession::spawn(|cmd| {
        cmd.env_remove("HACHI_CACHE_DIR")
            .env("XDG_CACHE_HOME", &cache)
            .env("HACHI_OFFLINE", "1");
    });
    let ctx = tool_payload(&s.call(
        "hachi_project_context",
        json!({"repo_path":repo.join(".hachi/config")}),
    ));
    assert_eq!(ctx["pinned_version"], "v1.0.2");
    assert_eq!(ctx["reading_order"][0], ".hachi/config/project.toml");
    for (tool, args) in [
        (
            "hachi_task_pack",
            json!({"repo_dir":repo,"task":"layers","target":"rust-backend"}),
        ),
        ("hachi_audit", json!({"repo_dir":repo})),
        (
            "hachi_workflow_start",
            json!({"repo_dir":repo,"workflow":"contracts","scope":"repository"}),
        ),
    ] {
        let data = tool_payload(&s.call(tool, args));
        assert!(data["snapshot_id"].is_string(), "{tool}: {data}");
    }
    let report = tool_payload(&s.call(
        "hachi_audit",
        json!({"repo_dir":repo,"scope":"stack-upgrade","from":"v1.0.0","to":"v1.0.2"}),
    ));
    assert_eq!(
        report["migration_tasks"][0]["change"], "changed",
        "{report}"
    );
    s.finish();
}

#[test]
fn export_preview_matches_publication_and_isolates_history() {
    let tmp = TempDir::new("export");
    let repo = tmp.path().join("product");
    let out = tmp.path().join("outside/clean");
    fs::create_dir(&repo).unwrap();
    init_review_repo(&repo);
    let source = "const URI: &str = \"demo://\";  // hachi:identity-literal\r\n";
    write_file(&repo.join("src/lib.rs"), source);
    write_file(&repo.join(".gitignore"), "private.txt\n");
    write_file(&repo.join("private.txt"), "private");
    for path in [
        ".hachi/config/project.toml",
        ".code-generation-config/product/product.toml",
        "sub/target/debug/bin",
        "target/file",
    ] {
        write_file(&repo.join(path), "hachi");
    }
    review_revision(&repo, None);
    write_file(
        &repo.join("run.py"),
        "URL = 'demo://'\t# hachi:identity-literal",
    );
    fs::write(repo.join("image.bin"), [0, 255, 42]).unwrap();
    let mut s = McpSession::spawn(|_| {});
    let mut args = json!({"repo_dir":repo,"output_dir":out,"git_init":true,"author_name":"Sample","author_email":"dev@example.org","tag":"v2.0.0"});
    let mut preview = tool_payload(&s.call("hachi_export_clean", args.clone()));
    assert_eq!(preview["dry_run"], true);
    assert!(!out.parent().unwrap().exists());
    assert_eq!(
        preview["files_to_export"],
        json!([".gitignore", "image.bin", "run.py", "src/lib.rs"])
    );
    assert_eq!(preview["markers_stripped"].as_array().unwrap().len(), 2);
    assert!(
        preview["files_stripped"]
            .as_array()
            .unwrap()
            .contains(&json!("target/file"))
    );
    assert_eq!(preview["clean_export"], true);
    args["approve"] = json!(true);
    let actual = tool_payload(&s.call("hachi_export_clean", args.clone()));
    preview["dry_run"] = json!(false);
    assert_eq!(preview, actual);
    assert_eq!(
        fs::read_to_string(out.join("src/lib.rs")).unwrap(),
        "const URI: &str = \"demo://\";\r\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("run.py")).unwrap(),
        "URL = 'demo://'"
    );
    assert_eq!(fs::read(out.join("image.bin")).unwrap(), [0, 255, 42]);
    assert_eq!(fs::read_to_string(repo.join("src/lib.rs")).unwrap(), source);
    assert_eq!(run_git(&out, &["branch", "--show-current"]), "main");
    assert_eq!(run_git(&out, &["rev-list", "--count", "HEAD"]), "1");
    assert_eq!(run_git(&out, &["cat-file", "-t", "v2.0.0"]), "tag");
    assert_eq!(
        run_git(&out, &["log", "-1", "--format=%an <%ae>"]),
        "Sample <dev@example.org>"
    );
    assert!(run_git(&out, &["remote"]).is_empty());
    assert_eq!(
        s.call("hachi_export_clean", args)["result"]["isError"],
        true
    );
    s.finish();
}

#[test]
fn export_cli_refuses_unsafe_destinations_and_reports_traces() {
    let tmp = TempDir::new("export-cli");
    let repo = tmp.path().join("repo");
    write_file(&repo.join(".hachi/config/project.toml"), "private");
    write_file(
        &repo.join("README.md"),
        "~/.cache/hachi\n.code-generation-config\nHACHI\n",
    );
    let export = |path: &Path| {
        hachi_cmd(&repo)
            .args(["export", "--output"])
            .arg(path)
            .output()
            .unwrap()
    };
    for path in [
        &repo,
        &repo.join(".hachi/child"),
        &repo.join("../repo/inside"),
    ] {
        assert!(!export(path).status.success());
    }
    #[cfg(unix)]
    {
        let alias = tmp.path().join("alias");
        std::os::unix::fs::symlink(&repo, &alias).unwrap();
        assert!(!export(&alias.join("child")).status.success());
        assert!(!repo.join("child").exists());
    }
    let dest = tmp.path().join("empty");
    fs::create_dir(&dest).unwrap();
    let result = export(&dest);
    assert!(result.status.success(), "{result:?}");
    let data: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(data["clean_export"], false);
    assert_eq!(data["remaining_traces"].as_array().unwrap().len(), 3);
    assert!(!dest.join(".git").exists());
    assert!(!dest.join(".hachi").exists());
    assert!(!export(&dest).status.success());
}

#[cfg(unix)]
#[test]
fn rename_check_exempts_only_marked_lines_in_both_config_layouts() {
    let stack = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for config in [".hachi", ".code-generation-config"] {
        let tmp = TempDir::new("rename-marker");
        let repo = tmp.path();
        init_review_repo(repo);
        write_file(
            &repo.join(config).join("config/project.toml"),
            include_str!("../../../examples/library/config/project.toml"),
        );
        let marked = "const URI: &str = \"samplelib://\"; // hachi:identity-literal\nurl = 'samplelib' # hachi:identity-literal\n";
        write_file(&repo.join("src/constants.rs"), marked);
        run_git(repo, &["add", "."]);
        let check = || {
            Command::new("bash")
                .arg(stack.join("repo-scripts/rename.sh"))
                .arg("--check")
                .current_dir(repo)
                .env("HACHI_STACK_ROOT", stack)
                .output()
                .unwrap()
        };
        let ok = check();
        assert!(ok.status.success(), "{ok:?}");
        write_file(
            &repo.join("src/constants.rs"),
            &format!("{marked}url = 'samplelib'\n"),
        );
        let failed = check();
        assert_eq!(failed.status.code(), Some(1), "{failed:?}");
        assert!(
            String::from_utf8_lossy(&failed.stdout).contains("constants.rs:3:"),
            "{failed:?}"
        );
    }
}
