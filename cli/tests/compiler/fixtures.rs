use super::*;
use shared_serialization_infrastructure::toml;

pub(super) const TARGETS: [&str; 5] = [
    "_cross_target",
    "rust-backend",
    "rust-sdk",
    "kotlin-sdk",
    "kotlin-app",
];

pub(super) fn preview(session: &mut McpSession, repo: &Path, name: &str, args: Value) -> Value {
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

pub(super) fn library_repo() -> TempDir {
    let tmp = TempDir::new("library");
    for dir in TARGETS.into_iter().chain(["examples/library"]) {
        copy_dir_recursive(&real_stack_root().join(dir), &tmp.path().join(dir));
    }
    tmp
}

pub(super) fn schema_repo(target: &str, schema: &str) -> TempDir {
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

pub(super) const SERVICE_METHOD: &str =
    "python-worker/comment-structures/python/modules/_template/application/services/method.toml";
