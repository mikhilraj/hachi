use super::*;
use shared_serialization_infrastructure::{serde_json, toml};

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
        ".contracts-cache/contract/payload.bin",
        ".contracts-sync.tmp/previous/contract/payload.bin",
        "sub/target/debug/bin",
        "target/file",
    ] {
        write_file(&repo.join(path), "hachi");
    }
    review_revision(&repo, None);
    write_file(&repo.join("contracts.lock.json"), "{}\n");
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
        json!([
            ".gitignore",
            "contracts.lock.json",
            "image.bin",
            "run.py",
            "src/lib.rs"
        ])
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
    assert!(!out.join(".contracts-cache").exists());
    assert!(!out.join(".contracts-sync.tmp").exists());
    assert_eq!(fs::read(out.join("contracts.lock.json")).unwrap(), b"{}\n");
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
            hachi_cmd(repo)
                .args(["rename", "--check", "--offline"])
                .env("HACHI_LOCAL_PATH", stack)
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

#[test]
fn oss_preview_applies_cleanly_and_repeats_without_changes() {
    let tmp = TempDir::new("oss");
    let repo = tmp.path();
    copy_dir_recursive(
        &real_stack_root().join("examples/library"),
        &repo.join(".hachi"),
    );
    let mut s = McpSession::spawn(|cmd| {
        cmd.env("HACHI_LOCAL_PATH", real_stack_root());
    });
    let args = json!({"repo_dir":repo,"kind":"oss"});
    let plan = tool_payload(&s.call("hachi_scaffold", args.clone()));
    assert_eq!(plan, tool_payload(&s.call("hachi_scaffold", args.clone())));
    assert_eq!(
        plan,
        tool_payload(&s.call(
            "hachi_scaffold",
            json!({"repo_dir":repo,"kind":"oss","name":"match"})
        ))
    );
    assert_eq!(plan["summary"]["create"], 7);
    assert_eq!(plan["scope"]["kind"], "repository");
    for op in plan["operations"].as_array().unwrap() {
        assert!(!repo.join(op["path"].as_str().unwrap()).exists());
        assert!(
            !op["content"]
                .as_str()
                .unwrap()
                .to_ascii_lowercase()
                .contains("hachi")
        );
    }
    let mit = tool_payload(&s.call(
        "hachi_scaffold",
        json!({"repo_dir":repo,"kind":"oss","license":"MIT"}),
    ));
    assert_eq!(mit["summary"]["create"], 6);
    let ops = mit["operations"].as_array().unwrap();
    assert!(!ops.iter().any(|op| op["path"] == "NOTICE"));
    let text = ops.iter().find(|op| op["path"] == "LICENSE").unwrap()["content"]
        .as_str()
        .unwrap();
    assert!(text.contains("Permission is hereby granted") && text.contains("Sample Developer"));
    let result = tool_payload(&s.call(
        "hachi_apply_plan",
        json!({"repo_dir":repo,"plan":plan,"approve":true}),
    ));
    assert_eq!(result["status"], "applied");
    let read = |path: &str| fs::read_to_string(repo.join(path)).unwrap();
    assert!(read("docs/assets/samplelib-banner.svg").contains("<svg"));
    assert!(read("LICENSE").contains("END OF TERMS AND CONDITIONS"));
    assert!(read("LICENSE").contains("Sample Developer"));
    assert!(read("NOTICE").contains("Sample Library"));
    assert!(read("NOTICE").contains("Sample Developer"));
    assert!(read("NOTICE").contains("Apache License 2.0 §4(b), §4(c) & §4(d)"));
    assert!(read("SECURITY.md").contains("developer@example.invalid"));
    assert!(read("CONTRIBUTING.md").contains("Conventional Commits"));
    let readme = read("README.md");
    for word in [
        "# Sample Library",
        "samplelib",
        "holdings",
        "rust-sdk",
        "kotlin-app",
        "Apache-2.0",
        "(NOTICE)",
        "```mermaid",
        "\n---\n",
        "## ◆ Why Sample Library",
        "> [!IMPORTANT]",
        "Crafted by Sample Developer",
    ] {
        assert!(readme.contains(word), "{word}");
    }
    let export_out = TempDir::new("oss-export-clean");
    let clean_export = tool_payload(&s.call(
        "hachi_export_clean",
        json!({"repo_dir":repo,"output_dir":export_out.path().join("clean-out"),"approve":false}),
    ));
    assert_eq!(clean_export["clean_export"], true);
    assert_eq!(clean_export["oss_hygiene"]["clean"], true);
    let ci = read(".github/workflows/ci.yml");
    assert!(ci.contains("actions/checkout@d23441a48e516b6c34aea4fa41551a30e30af803"));
    for dir in ["backend", "contracts", "sdk", "android"] {
        assert_eq!(
            ci.matches(&format!("working-directory: {dir}\n")).count(),
            1
        );
    }
    assert!(!ci.contains("pnpm"));
    for cmd in [
        "cargo fmt --check",
        "cargo clippy --all-targets -- -D warnings",
        "cargo test --workspace",
        "./gradlew",
    ] {
        assert!(ci.contains(cmd) && readme.contains(cmd) && read("CONTRIBUTING.md").contains(cmd));
    }
    let repeated = tool_payload(&s.call("hachi_scaffold", args));
    assert_eq!(repeated["summary"]["noop"], 7);
    for bad in [
        json!({"kind":"oss","license":"GPL"}),
        json!({"kind":"module"}),
        json!({"kind":"oss","output_dir":"subdir"}),
    ] {
        assert_eq!(s.call("hachi_scaffold", bad)["error"]["code"], -32602);
    }
    write_file(
        &repo.join(".hachi/product/product.toml"),
        "[targets]\nactive=['python-worker']",
    );
    write_file(
        &repo.join(".hachi/config/developer.toml"),
        "[developer]\nname='Test'\nemail='test@example.org'\nyear=2022",
    );
    let python = tool_payload(&s.call("hachi_scaffold", json!({"repo_dir":repo,"kind":"oss"})));
    let content = |path: &str| {
        python["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["path"] == path)
            .unwrap()["content"]
            .as_str()
            .unwrap()
    };
    assert!(content("LICENSE").contains("Copyright 2022 Test"));
    let ci = content(".github/workflows/ci.yml");
    assert!(ci.contains("workers/samplelib_worker") && ci.contains("pytest"));
    assert!(!ci.contains("cargo") && !ci.contains("gradlew"));
    s.finish();
}

#[test]
fn export_cli_removes_whole_marker_lines_and_preserves_other_whitespace() {
    let tmp = TempDir::new("standalone");
    let repo = tmp.path().join("repo");
    let out = tmp.path().join("clean");
    write_file(
        &repo.join("lib.rs"),
        "fn main() {\r\n    // hachi:identity-literal  \r\n    run(); // hachi:identity-literal\r\n}\r\n",
    );
    write_file(
        &repo.join("script.py"),
        "\t# hachi:identity-literal\nprint(1)\n\n# hachi:identity-literal",
    );
    let result = hachi_cmd(&repo)
        .args(["export", "--output"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        fs::read_to_string(out.join("lib.rs")).unwrap(),
        "fn main() {\r\n    run();\r\n}\r\n"
    );
    assert_eq!(
        fs::read_to_string(out.join("script.py")).unwrap(),
        "print(1)\n\n"
    );
}

#[test]
fn commit_messages_and_overrides_match_cli_and_mcp() {
    let tmp = TempDir::new("commit-messages");
    let repo = tmp.path();
    let mut s = McpSession::spawn(|_| {});
    let call = |s: &mut McpSession, msg: &str| {
        tool_payload(&s.call(
            "hachi_check_commits",
            json!({"repo_dir":repo,"message":msg}),
        ))
    };
    let guidelines = tool_payload(&s.call(
        "hachi_check_commits",
        json!({"repo_dir":repo,"action":"guidelines"}),
    ));
    let rule = include_str!("../../../_cross_target/design-rules/git/commit-guidelines.toml")
        .parse::<toml::Value>()
        .unwrap();
    for key in ["allowed_types", "require_scope", "max_subject_length"] {
        assert_eq!(guidelines["guidelines"][key], json!(rule["header"][key]));
    }
    assert_eq!(
        guidelines["guidelines"]["header_pattern"],
        json!(rule["header"]["pattern"])
    );
    for msg in [
        "feat(core/v1)!: add events\n\nCo-Authored-By: Test <test@example.org>",
        &format!("fix: {}", "a".repeat(67)),
    ] {
        assert_eq!(call(&mut s, msg)["valid"], true, "{msg}");
    }
    for msg in [
        "fix: Add tests",
        "docs: explain.",
        "build: a",
        "fix(UI): add tests",
        "fix: add tests\n\nCo-authored-by: Codex <bot@example.org>",
        "fix: add tests\n\nGenerated by tooling",
        "fix: add tests\nAI-generated",
        "chore: finish R12",
        &format!("fix: {}", "a".repeat(68)),
    ] {
        let report = call(&mut s, msg);
        assert_eq!(report["valid"], false, "{msg}");
        assert!(!report["violations"].as_array().unwrap().is_empty());
    }
    let cli = |msg: &str| {
        hachi_cmd(repo)
            .args(["check-commits", "--message", msg, "--format", "json"])
            .output()
            .unwrap()
    };
    let invalid = cli("fix: bad.");
    assert_eq!(invalid.status.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<Value>(&invalid.stdout).unwrap(),
        call(&mut s, "fix: bad.")
    );
    write_file(
        &repo.join(".code-generation-config/config/commits.toml"),
        "allowed_types = ['legacy']",
    );
    assert_eq!(call(&mut s, "legacy: add tests")["valid"], true);
    write_file(
        &repo.join(".hachi/config/commits.toml"),
        "[commits]\nallowed_types = ['ship']\nrequire_scope = true\nmax_subject_length = 20\nforbidden_patterns = ['(?i)private']",
    );
    assert!(cli("ship(api): add tests").status.success());
    for msg in [
        "ship: add tests",
        "fix(api): add tests",
        "ship(api): add tests!",
        "ship(api): add tests\n\nPrivate",
    ] {
        assert_eq!(call(&mut s, msg)["valid"], false, "{msg}");
    }
    s.finish();
}

#[test]
fn commit_history_checks_range_count_and_author() {
    let tmp = TempDir::new("commit-history");
    let repo = tmp.path();
    init_review_repo(repo);
    let base = review_revision(repo, None);
    let tree = run_git(repo, &["write-tree"]);
    for msg in [
        "fix: repair tests\n\nCo-Authored-By: Claude",
        "feat: add tests",
    ] {
        let id = run_git(repo, &["commit-tree", &tree, "-p", "HEAD", "-m", msg]);
        run_git(repo, &["update-ref", "HEAD", &id]);
    }
    let developer = repo.join(".hachi/config/developer.toml");
    write_file(
        &developer,
        "[developer]\nname='Test'\nemail='test@example.invalid'",
    );
    let mut s = McpSession::spawn(|_| {});
    let args = json!({"repo_dir":repo,"base_ref":base,"action":"validate"});
    let range = tool_payload(&s.call("hachi_check_commits", args.clone()));
    assert_eq!(range["checked"], 2);
    assert_eq!(range["violations"].as_array().unwrap().len(), 1, "{range}");
    assert_eq!(
        range["violations"][0]["commit"],
        run_git(repo, &["rev-parse", "HEAD~1"])
    );
    let latest = json!({"repo_dir":repo,"count":1});
    assert_eq!(
        tool_payload(&s.call("hachi_check_commits", latest.clone()))["valid"],
        true
    );
    let cli = hachi_cmd(repo)
        .args([
            "check-commits",
            "--base",
            &base,
            "--count",
            "2",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert_eq!(cli.status.code(), Some(1));
    assert_eq!(serde_json::from_slice::<Value>(&cli.stdout).unwrap(), range);
    write_file(
        &developer,
        "[developer]\nname='Other'\nemail='other@example.org'",
    );
    let report = tool_payload(&s.call("hachi_check_commits", latest));
    assert_eq!(report["violations"].as_array().unwrap().len(), 2);
    assert_eq!(report["violations"][0]["code"], "author");
    assert_eq!(
        s.call(
            "hachi_check_commits",
            json!({"repo_dir":repo,"base_ref":"--all"})
        )["result"]["isError"],
        true
    );
    s.finish();
}

#[test]
fn oss_release_selects_the_same_contract_owner_as_the_repository_scaffold() {
    let tmp = TempDir::new("oss-contract-mode");
    let repo = tmp.path();
    copy_dir_recursive(
        &real_stack_root().join("examples/library"),
        &repo.join(".hachi"),
    );
    let mut s = McpSession::spawn(|cmd| {
        cmd.env("HACHI_LOCAL_PATH", real_stack_root());
    });
    let pin = repo.join(".hachi/contracts.toml");
    let lock = repo.join("contracts.lock.json");
    let args = json!({"repo_dir":repo,"kind":"oss"});
    for entry in [&pin, &lock] {
        fs::create_dir(entry).unwrap();
        let response = s.call("hachi_scaffold", args.clone());
        assert_eq!(response["result"]["isError"], true, "{response}");
        assert!(
            tool_text(&response).contains("not a regular file"),
            "{response}"
        );
        fs::remove_dir(entry).unwrap();
    }
    for (declaration, locked, error) in [
        ("mode='unknown'", false, "unknown contracts mode"),
        ("mode=42", false, "unknown contracts mode"),
        ("mode='artifact'", false, "contracts.lock.json"),
        ("mode='workspace'", true, "workspace mode conflicts"),
        ("", true, "workspace mode conflicts"),
    ] {
        write_file(&pin, &format!("schema_version=1\n{declaration}\n"));
        if locked {
            write_file(&lock, "{}");
        }
        let response = s.call("hachi_scaffold", args.clone());
        assert_eq!(response["result"]["isError"], true, "{declaration}");
        assert!(tool_text(&response).contains(error), "{response}");
        assert!(!repo.join(".github").exists());
    }
    write_file(&repo.join("contracts/Cargo.toml"), "[workspace]\n");
    write_file(&pin, "schema_version=1\nmode='artifact'\n");
    for with_pin in [true, false] {
        if !with_pin {
            fs::remove_file(&pin).unwrap();
        }
        let plan = tool_payload(&s.call("hachi_scaffold", args.clone()));
        let ci = plan["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["path"] == ".github/workflows/ci.yml")
            .unwrap()["content"]
            .as_str()
            .unwrap();
        assert!(ci.contains(".github/contract-verifier/Cargo.toml"), "{ci}");
        assert!(!ci.contains("working-directory: contracts"), "{ci}");
    }
    s.finish();
}

#[test]
fn oss_neutral_lock_uses_a_create_only_standalone_verifier() {
    let tmp = TempDir::new("oss-contract-verifier");
    let repo = tmp.path();
    copy_dir_recursive(
        &real_stack_root().join("examples/library"),
        &repo.join(".hachi"),
    );
    write_file(&repo.join("contracts.lock.json"), "{}\n");
    let mut session = McpSession::spawn(|cmd| {
        cmd.env("HACHI_LOCAL_PATH", real_stack_root());
    });
    let args = json!({"repo_dir":repo,"kind":"oss"});
    let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
    assert_eq!(plan["summary"]["create"], 10);
    let operations = plan["operations"].as_array().unwrap();
    for op in operations {
        assert!(
            !op["content"]
                .as_str()
                .unwrap()
                .to_ascii_lowercase()
                .contains("hachi")
        );
    }
    let applied = tool_payload(&session.call(
        "hachi_apply_plan",
        json!({"repo_dir":repo,"plan":plan,"approve":true}),
    ));
    assert_eq!(applied["status"], "applied");
    let verifier = shared_archive_infrastructure::render_verifier(include_str!(
        "../../crates/catalog/infrastructure/src/compile/scaffold/contract-verifier/main.rs.in"
    ));
    for (path, template) in [
        (
            "Cargo.toml",
            include_str!(
                "../../crates/catalog/infrastructure/src/compile/scaffold/contract-verifier/Cargo.toml.in"
            ),
        ),
        (
            "Cargo.lock",
            include_str!(
                "../../crates/catalog/infrastructure/src/compile/scaffold/contract-verifier/Cargo.lock.in"
            ),
        ),
        ("src/main.rs", verifier.as_str()),
    ] {
        assert_eq!(
            fs::read_to_string(repo.join(".github/contract-verifier").join(path)).unwrap(),
            template
        );
    }
    for file in [".github/workflows/ci.yml", "CONTRIBUTING.md", "README.md"] {
        let contents = fs::read_to_string(repo.join(file)).unwrap();
        assert!(
            contents.contains(
                "cargo run --locked --manifest-path .github/contract-verifier/Cargo.toml"
            )
        );
        assert!(contents.contains("CARGO_TARGET_DIR="));
        assert!(!contents.contains("python3 - <<"));
    }
    let again = tool_payload(&session.call("hachi_scaffold", args.clone()));
    assert_eq!(again["summary"]["noop"], 10);
    let path = ".github/contract-verifier/src/main.rs";
    write_file(&repo.join(path), "// existing consumer file\n");
    let conflict = tool_payload(&session.call("hachi_scaffold", args));
    assert_eq!(conflict["next_questions"][0]["source"], path);
    assert_eq!(conflict["next_questions"][0]["kind"], "conflicting_file");
    assert!(conflict["operations"].as_array().unwrap().is_empty());
    session.finish();
}
