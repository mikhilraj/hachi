use super::*;
use shared_serialization_infrastructure::toml;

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
fn incompatible_rust_declarations_produce_actionable_diagnostics() {
    let templates = [
        (
            "rust-backend",
            "rust/modules/_template/presentation/responses/responses.toml",
        ),
        ("desktop", "rust/modules/_template/app/window_and_tray.toml"),
        ("desktop", "rust/modules/_template/platform/keyring.toml"),
        (
            "rust-backend",
            "rust/modules/_template/domain/interfaces/technical_factories.toml",
        ),
    ];
    let tmp = template_repo(&templates);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for ((target, template), problem) in templates.into_iter().zip([
        "undeclared generic parameter T",
        "duplicate method build",
        "prevents use of dyn KeyStore",
        "Self::Cache",
    ]) {
        let result = session.call(
            "hachi_render_artifact",
            json!({"target":target,"template_path":template,"mode":"stub","output_path":"lib.rs",
                "substitutions":{"ResponseType":"Api","Component":"Cache","params":"namespace: &str"}}),
        );
        assert_eq!(result["result"]["isError"], true, "{result}");
        assert!(tool_text(&result).contains(problem), "{result}");
    }
    session.finish();
}

#[test]
fn complete_rust_body_is_checked_after_substitution() {
    let tmp = workflow_repo();
    write_file(
        &tmp.path()
            .join(".code-generation-config/stack/rust-backend/code-structures/loan.toml"),
        "[template]\nbody='pub fn loan() { {body} }'\n",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    let mut args = json!({"target":"rust-backend","template_path":"loan.toml","mode":"complete","output_path":"loan.rs"});
    let plan = tool_payload(&session.call("hachi_render_artifact", args.clone()));
    assert_eq!(plan["next_questions"][0]["prompt"], "body");
    args["substitutions"] = json!({"body":"let x = ;"});
    let result = session.call("hachi_render_artifact", args.clone());
    assert_eq!(result["result"]["isError"], true, "{result}");
    assert!(
        tool_text(&result).contains("invalid assembled file"),
        "{result}"
    );
    args["substitutions"]["body"] = json!("todo!()");
    let plan = preview(&mut session, tmp.path(), "hachi_render_artifact", args);
    assert_eq!(plan["next_questions"], json!([]));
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
fn kotlin_when_stubs_provide_an_exhaustive_branch() {
    let template = "kotlin/modules/_template/api/errors.toml";
    let tmp = template_repo(&[("kotlin-sdk", template)]);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    let plan = preview(
        &mut session,
        tmp.path(),
        "hachi_render_artifact",
        json!({"target":"kotlin-sdk","template_path":template,"mode":"stub","output_path":"Errors.kt",
            "substitutions":{"sdk_version":"1","CODE":"INVALID_INPUT","Variant":"InvalidInput",
                "Project":"Library","PayloadType":"String","payload":"detail","retryable":"false",
                "NoPayloadVariant":"Unavailable"}}),
    );
    assert_eq!(plan["next_questions"], json!([]));
    let content = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        content.contains("when (this) { else -> TODO() }"),
        "{content}"
    );
    session.finish();
}

#[test]
fn kotlin_enum_entries_require_distinct_answers() {
    let template = "kotlin/modules/_template/domain/models/types/enums.toml";
    let tmp = template_repo(&[("kotlin-sdk", template)]);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for mode in ["stub", "complete"] {
        let mut args = json!({"target":"kotlin-sdk","template_path":template,"mode":mode,"output_path":"LoanStatus.kt",
            "substitutions":{"Type":"LoanStatus","ENTRY":"ACTIVE","body":"return UNKNOWN"}});
        let plan = tool_payload(&session.call("hachi_render_artifact", args.clone()));
        assert_eq!(plan["next_questions"][0]["prompt"], "ENTRY_2");
        for duplicate in ["ACTIVE", "UNKNOWN"] {
            args["substitutions"]["ENTRY_2"] = json!(duplicate);
            let result = session.call("hachi_render_artifact", args.clone());
            assert_eq!(result["result"]["isError"], true, "{result}");
            assert!(
                tool_text(&result).contains("duplicate Kotlin enum entry"),
                "{result}"
            );
        }
        args["substitutions"]["ENTRY_2"] = json!("CLOSED");
        let plan = preview(&mut session, tmp.path(), "hachi_render_artifact", args);
        assert_eq!(plan["next_questions"], json!([]));
        let content = plan["operations"][0]["content"].as_str().unwrap();
        assert!(
            content.contains("ACTIVE,\n    CLOSED,\n    UNKNOWN,"),
            "{content}"
        );
    }
    let path = tmp
        .path()
        .join(".code-generation-config/stack/kotlin-sdk/code-structures")
        .join(template);
    write_file(
        &path,
        "[template]\nbody='enum  class Status(val n: Int) { {ENTRY}(1), {ENTRY}(2), UNKNOWN(3) }'",
    );
    let mut args = json!({"target":"kotlin-sdk","template_path":template,"mode":"complete","output_path":"Status.kt",
        "substitutions":{"ENTRY":"ACTIVE","ENTRY_2":"CLOSED"}});
    let plan = tool_payload(&session.call("hachi_render_artifact", args.clone()));
    assert!(
        plan["operations"][0]["content"]
            .as_str()
            .unwrap()
            .contains("ACTIVE(1), CLOSED(2), UNKNOWN(3)")
    );
    args["substitutions"]["ENTRY_2"] = json!("UNKNOWN");
    assert!(
        tool_text(&session.call("hachi_render_artifact", args))
            .contains("duplicate Kotlin enum entry")
    );
    session.finish();
}

#[test]
fn route_search_strings_are_literal_even_with_matching_substitutions() {
    let template = "typescript/api-client/_template/testing.toml";
    let tmp = template_repo(&[("react-web", template)]);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for values in [
        json!({"project":"library"}),
        json!({"project":"library","loan_id":"42"}),
    ] {
        let plan = preview(
            &mut session,
            tmp.path(),
            "hachi_render_artifact",
            json!({"target":"react-web","template_path":template,"mode":"complete","output_path":"loanHandlers.ts","substitutions":values}),
        );
        assert_eq!(plan["next_questions"], json!([]));
        let content = plan["operations"][0]["content"].as_str().unwrap();
        assert!(content.contains("@library/generated-types"));
        assert_eq!(
            content
                .matches(r#".replace("{loan_id}", ":loan_id")"#)
                .count(),
            2,
            "{content}"
        );
    }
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

#[test]
fn primitive_wrappers_only_derive_copy_for_copy_payloads() {
    let template = "rust/modules/_template/domain/models/types/primitives.toml";
    let tmp = template_repo(&[("rust-backend", template)]);
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    for ty in [
        "String",
        "Vec<u8>",
        "u32",
        "f32",
        "f64",
        "std::primitive::f32",
        "Vec<f64>",
        "Option<Vec<core::primitive::f64>>",
    ] {
        let plan=tool_payload(&session.call("hachi_render_artifact",json!({"target":"rust-backend","template_path":template,"mode":"stub","output_path":"book.rs",
            "substitutions":{"PrimitiveName":"BookTitle","PrimitiveType":ty,"Aggregate":"Book"}})));
        assert_eq!(plan["next_questions"], json!([]));
        let code = plan["operations"][0]["content"].as_str().unwrap();
        assert_eq!(code.contains("Copy"), matches!(ty, "u32" | "f32" | "f64"));
        write_file(
            &repo.join("lib.rs"),
            &format!("pub struct BookError;\n{code}"),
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
    }
    session.finish();
}

#[test]
fn skeleton_file_templates_render_their_body_not_a_fabricated_class() {
    let templates = [
        ("kotlin-sdk", "kotlin/build/gradle_build_file.toml"),
        ("kotlin-sdk", "kotlin/build/catalog_fragment.toml"),
    ];
    let tmp = template_repo(&templates);
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let build = tool_payload(&session.call(
        "hachi_render_artifact",
        json!({"target":"kotlin-sdk","template_path":templates[0].1,"mode":"skeleton","output_path":"build.gradle.kts",
            "substitutions":{"project":"library","kind":"jvm","dependency":"accession","exposed":"colophon"}}),
    ));
    let content = build["operations"][0]["content"].as_str().unwrap();
    assert!(!content.contains("n/a class"), "{content}");
    assert!(!content.contains("class build.gradle.kts"), "{content}");
    assert!(content.contains("plugins {"), "{content}");
    assert!(content.contains("id(\"library.sdk.jvm\")"), "{content}");
    let catalog = tool_payload(&session.call(
        "hachi_render_artifact",
        json!({"target":"kotlin-sdk","template_path":templates[1].1,"mode":"skeleton","output_path":"libs.versions.toml",
            "substitutions":{"alias":"coroutines","exact":"1.10.2","date":"1st-Jan-2026",
                "alias-kebab":"coroutines","group":"org.jetbrains.kotlinx","artifact":"kotlinx-coroutines-core",
                "id":"org.jetbrains.kotlinx.coroutines","version-alias":"kotlin"}}),
    ));
    let content = catalog["operations"][0]["content"].as_str().unwrap();
    assert!(!content.contains("n/a class"), "{content}");
    assert!(!content.contains("class libs.versions.toml"), "{content}");
    content.parse::<toml::Value>().unwrap();
    session.finish();
}

#[test]
fn independent_kotlin_method_bodies_have_distinct_placeholders() {
    let template = "kotlin/composition_root/bootstrap.toml";
    let tmp = template_repo(&[("kotlin-sdk", template)]);
    let repo = tmp.path();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let args = json!({"target":"kotlin-sdk","template_path":template,"mode":"complete","output_path":"Bootstrap.kt",
        "substitutions":{"project":"library","Project":"Library","project_package":"example.library",
            "team":"Library Team","body":"return startSdk(context, config)","body_2":"clearGraph()"}});
    let plan = tool_payload(&session.call("hachi_render_artifact", args.clone()));
    assert!(
        !plan["next_questions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["prompt"] == "body_2"),
        "{plan}"
    );
    let content = plan["operations"][0]["content"].as_str().unwrap();
    assert!(content.contains("public fun start(context: Context, config: SdkConfig): SdkResult<Unit> { return startSdk(context, config) }"), "{content}");
    assert!(
        content.contains("public fun shutdown() { clearGraph() }"),
        "{content}"
    );
    let mut missing = json!({"target":"kotlin-sdk","template_path":template,"mode":"complete","output_path":"Bootstrap.kt",
        "substitutions":{"project":"library","Project":"Library","project_package":"example.library","team":"Library Team","body":"return startSdk(context, config)"}});
    let plan = tool_payload(&session.call("hachi_render_artifact", missing.clone()));
    assert!(
        plan["next_questions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["prompt"] == "body_2"),
        "{plan}"
    );
    missing["substitutions"]["body_2"] = json!("clearGraph()");
    session.finish();
}

#[test]
fn kotlin_enum_entries_number_past_constructor_lambdas() {
    let template = "kotlin/modules/_template/domain/models/types/enums.toml";
    let tmp = template_repo(&[("kotlin-sdk", template)]);
    let path = tmp
        .path()
        .join(".code-generation-config/stack/kotlin-sdk/code-structures")
        .join(template);
    write_file(
        &path,
        "[template]\nbody='enum class Status(val action: () -> Unit = {}) { {ENTRY}, {ENTRY}, UNKNOWN }'",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    let plan = preview(
        &mut session,
        tmp.path(),
        "hachi_render_artifact",
        json!({"target":"kotlin-sdk","template_path":template,"mode":"complete","output_path":"Status.kt",
            "substitutions":{"ENTRY":"A","ENTRY_2":"B"}}),
    );
    let content = plan["operations"][0]["content"].as_str().unwrap();
    assert_eq!(
        content,
        "enum class Status(val action: () -> Unit = {}) { A, B, UNKNOWN }"
    );
    session.finish();
}

#[test]
fn kotlin_file_patterns_use_the_shipped_skeleton_contents() {
    let templates = [
        (
            "wear-app",
            "kotlin/features/_template/resources/resources.toml",
        ),
        (
            "wear-app",
            "kotlin/composition_root/_template/module_build_script.toml",
        ),
        (
            "kotlin-app",
            "kotlin/features/_template/presentation/navigation.toml",
        ),
    ];
    let tmp = template_repo(&templates);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for ((target, template), (file, expected)) in templates.into_iter().zip([
        ("strings.xml", "<string name=\"loan_title\">Loans</string>"),
        ("build.gradle.kts", "id(\"library.wear.application\")"),
        ("LoanNavigation.kt", "public data class LoanCallbacks("),
    ]) {
        let plan = tool_payload(&session.call("hachi_render_artifact",json!({"target":target,"template_path":template,"mode":"skeleton","output_path":file,"substitutions":{"project":"library","Feature":"Loan","feature":"loan"}})));
        let text = plan["operations"][0]["content"].as_str().unwrap();
        assert!(text.contains(expected), "{text}");
        assert!(!text.contains(&format!("class {file}")) && !text.contains(&format!("fun {file}")));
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
