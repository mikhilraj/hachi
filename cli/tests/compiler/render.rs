use super::*;

fn template_repo(templates: &[(&str, &str)]) -> TempDir {
    let tmp = workflow_repo();
    let config = tmp.path().join(".code-generation-config");
    let mut targets = std::collections::BTreeSet::new();
    for (target, template) in templates {
        targets.insert(*target);
        let source = format!("{target}/code-structures/{template}");
        let text = fs::read_to_string(real_stack_root().join(&source)).unwrap();
        write_file(&config.join("stack").join(&source), &text);
    }
    let declarations = targets
        .iter()
        .map(|t| format!("[targets.{t}]\nstatus='active'\n"))
        .collect::<String>();
    write_file(
        &config.join("stack/_cross_target/folder-structures/repo.toml"),
        &declarations,
    );
    write_file(
        &config.join("product/product.toml"),
        &format!("[targets]\nactive={}\n", json!(targets)),
    );
    tmp
}

#[test]
fn descriptive_rust_metadata_does_not_generate_source() {
    let templates = [
        ("desktop", "rust/modules/_template/core/callbacks.toml"),
        ("desktop", "rust/build/tauri_config.toml"),
        (
            "rust-backend",
            "rust/modules/_template/presentation/commands/readers.toml",
        ),
    ];
    let tmp = template_repo(&templates);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for ((target, template), path) in
        templates
            .into_iter()
            .zip(["callbacks.rs", "Tauri.toml", "reader.rs"])
    {
        let result = session.call(
            "hachi_render_artifact",
            json!({"target":target,"template_path":template,"mode":"stub","output_path":path,
            "substitutions":{"InputName":"Loan","args_values":"input: String"}}),
        );
        assert_eq!(result["result"]["isError"], true, "{result}");
        assert!(
            tool_text(&result).contains("unsupported Rust template"),
            "{result}"
        );
    }
    session.finish();
}

#[test]
fn collection_stub_compiles_with_an_opaque_iterator() {
    let template = "rust/modules/_template/domain/models/types/collections.toml";
    let tmp = template_repo(&[("rust-backend", template)]);
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let plan = preview(
        &mut session,
        repo,
        "hachi_render_artifact",
        json!({"target":"rust-backend","template_path":template,"mode":"stub","output_path":"loans.rs",
        "substitutions":{"CollectionName":"Loans","ItemType":"u32","ItemId":"u32","Aggregate":"Loan"}}),
    );
    assert_eq!(plan["next_questions"], json!([]));
    write_file(
        &repo.join("lib.rs"),
        "pub struct LoanError;\ninclude!(\"loans.rs\");\n",
    );
    let result = Command::new("rustc")
        .current_dir(repo)
        .args([
            "--edition=2024",
            "-Dwarnings",
            "--crate-type=lib",
            "--emit=metadata",
            "lib.rs",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    session.finish();
}

#[test]
fn sparkline_preserves_jsx_with_and_without_substitutions() {
    let template = "typescript/charts/_template/sparkline.toml";
    let tmp = template_repo(&[("react-web", template)]);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    let source = real_stack_root()
        .join("react-web/code-structures")
        .join(template);
    let doc: toml::Value = fs::read_to_string(source).unwrap().parse().unwrap();
    for values in [json!({}), json!({"title":"Loans","polyline":"lines"})] {
        let plan = preview(
            &mut session,
            tmp.path(),
            "hachi_render_artifact",
            json!({"target":"react-web","template_path":template,"mode":"complete","output_path":"Sparkline.tsx","substitutions":values}),
        );
        assert_eq!(plan["next_questions"], json!([]));
        assert_eq!(
            plan["operations"][0]["content"],
            doc["template"]["body"].as_str().unwrap()
        );
    }
    session.finish();
}
