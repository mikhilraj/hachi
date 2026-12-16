use super::*;

fn operation<'a>(plan: &'a Value, suffix: &str) -> &'a str {
    let op = plan["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["path"].as_str().unwrap().ends_with(suffix))
        .unwrap_or_else(|| panic!("missing {suffix} in {plan}"));
    op["content"].as_str().unwrap()
}

#[test]
fn artifact_owners_and_phase_selection() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let manifest = repo.join("product/product.toml");
    let mut product = fs::read_to_string(&manifest).unwrap();
    for (name, phase, id) in [
        ("renewals", 2, "LF-04"),
        ("future", 1, "LF-04"),
        ("later", 2, "LF-02"),
    ] {
        product.push_str(&format!("\n[[modules]]\nname='{name}'\ntarget='rust-backend'\nphase={phase}\nfeatures=['{id}']\nlayers=['domain']\n"));
    }
    write_file(&manifest, &product);
    let lock = repo.join("product/features/feature-scope.toml");
    let mut features = fs::read_to_string(&lock).unwrap();
    features.push_str("\n[[features]]\nid='LF-04'\nphase=2\nowners={backend='renewals'}\n");
    write_file(&lock, &features);

    let artifact =
        |target: &str| json!({"target":target,"name":"Borrow","feature":"LF-02","kind":"artifact"});
    let lib = "backend/crates/dueback/domain/src/lib.rs";
    let existing = "#[doc(hidden)] pub(crate) mod models; // keep\n";
    write_file(&repo.join(lib), existing);
    let models = "backend/crates/dueback/domain/src/models.rs";
    write_file(&repo.join(models), "// Domain types\n");
    let plan = preview(
        &mut session,
        &repo,
        "hachi_scaffold",
        artifact("rust-backend"),
    );
    assert_eq!(plan["next_questions"], json!([]));
    assert_eq!(operation(&plan, lib), existing);
    assert_eq!(
        operation(&plan, models),
        "// Domain types\npub mod entities;\n"
    );
    assert!(
        !repo
            .join("backend/crates/dueback/domain/src/models/mod.rs")
            .exists()
    );
    assert!(
        operation(&plan, "dueback/domain/src/models/entities/borrow.rs")
            .contains("pub struct Borrow")
    );
    assert!(!plan["operations"].to_string().contains("holdings"));
    let rust = Command::new("rustc")
        .current_dir(&repo)
        .args(["--edition=2024", "--crate-type=lib", "--emit=metadata", lib])
        .output()
        .unwrap();
    assert!(
        rust.status.success(),
        "{}",
        String::from_utf8_lossy(&rust.stderr)
    );

    let plan = tool_payload(&session.call("hachi_scaffold", artifact("kotlin-sdk")));
    assert_eq!(plan["next_questions"], json!([]));
    assert!(
        operation(&plan, "sdk/colophon/domain/specifications/BorrowSpec.kt")
            .contains("class BorrowSpec")
    );
    assert!(!plan["operations"].to_string().contains("accession"));

    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"target":"rust-backend","kind":"target","name":"Library"}),
    ));
    assert!(operation(&plan, "backend/Cargo.toml").contains("holdings"));
    for excluded in ["renewals", "future", "later"] {
        assert!(!plan["operations"].to_string().contains(excluded));
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"target":"rust-backend","kind":"module","name":excluded}),
        ));
        assert_eq!(plan["operations"], json!([]));
    }
    for kind in ["artifact", "feature"] {
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"target":"rust-backend","kind":kind,"feature":"LF-04","name":"Renew"}),
        ));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["warnings"][0]["code"], "out_of_phase");
    }
    write_file(&repo.join(lib), "pub mod models {}\n");
    let plan = tool_payload(&session.call("hachi_scaffold", artifact("rust-backend")));
    assert_eq!(plan["operations"], json!([]));
    assert_eq!(plan["next_questions"][0]["kind"], "conflicting_module");
    write_file(&lock, &features.replace("backend = \"dueback\",", ""));
    let plan = tool_payload(&session.call("hachi_scaffold", artifact("rust-backend")));
    assert_eq!(plan["operations"], json!([]));
    assert_eq!(plan["next_questions"][0]["kind"], "missing_owner");
    session.finish();
}

#[test]
fn android_conventions_and_companion_files() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let feature =
        |target: &str| json!({"target":target,"name":"Borrow","feature":"LF-02","kind":"feature"});
    let plan = tool_payload(&session.call("hachi_scaffold", feature("kotlin-app")));
    assert_eq!(plan["next_questions"], json!([]));
    assert_eq!(
        operation(&plan, "android/feature/shelving/build.gradle.kts"),
        "plugins {\n    id(\"samplelib.app.feature\")\n}\n"
    );
    for suffix in ["Route", "Screen"] {
        let name = format!("Borrow{suffix}");
        let body = operation(&plan, &format!("presentation/screens/{name}.kt"));
        assert!(
            body.contains(&format!("@Composable\ninternal fun {name}()")),
            "{body}"
        );
    }
    let plan = tool_payload(&session.call("hachi_scaffold", feature("kotlin-sdk")));
    assert_eq!(plan["next_questions"], json!([]));
    for (layer, kind) in [
        ("domain", "jvm"),
        ("application", "jvm"),
        ("infrastructure", "android"),
        ("api", "android"),
    ] {
        let build = operation(
            &plan,
            &format!("android/sdk/accession/{layer}/build.gradle.kts"),
        );
        assert_eq!(
            build,
            format!(
                "plugins {{\n    id(\"samplelib.sdk.{kind}\")\n    id(\"samplelib.sdk.publishing\")\n    id(\"samplelib.sdk.firewall\")\n}}\n"
            )
        );
    }
    for module in ["Accession", "Bookdrop", "Colophon"] {
        let name = format!("{module}InfrastructureConstants");
        assert!(operation(&plan, &format!("{name}.kt")).contains(&format!("object {name} ")));
    }
    let contract = repo.join("product/contracts/kotlin-app-modules.toml");
    write_file(
        &contract,
        &fs::read_to_string(&contract)
            .unwrap()
            .replace("{project}.app.feature", "{project}.custom.feature"),
    );
    let plan = tool_payload(&session.call("hachi_scaffold", feature("kotlin-app")));
    assert!(
        operation(&plan, "android/feature/shelving/build.gradle.kts")
            .contains("samplelib.custom.feature")
    );
    write_file(
        &repo.join("config/project.toml"),
        "[project]\nname='[fill] project name'\n",
    );
    for target in ["kotlin-app", "kotlin-sdk"] {
        let plan = tool_payload(&session.call("hachi_scaffold", feature(target)));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["next_questions"][0]["prompt"], "project.name");
        assert_eq!(
            plan["next_questions"][1]["prompt"],
            "project.kotlin_base_package"
        );
    }
    session.finish();
}

#[test]
fn invalid_scaffold_identifiers_are_protocol_errors() {
    let tmp = workflow_repo();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for (target, name) in [
        ("rust-backend", "123"),
        ("rust-backend", "_"),
        ("rust-backend", "__"),
        ("rust-backend", "_123"),
        ("rust-sdk", "-loan"),
        ("rust-sdk", "type"),
        ("rust-backend", "Self"),
        ("rust-backend", "gen"),
        ("rust-backend", "Mod"),
        ("kotlin-app", "when"),
        ("kotlin-sdk", "class"),
        ("kotlin-sdk", "loan-id"),
    ] {
        let response = session.call(
            "hachi_scaffold",
            json!({"kind":"module","target":target,"name":name}),
        );
        assert_eq!(
            response["error"]["code"], -32602,
            "{target} {name} {response}"
        );
    }
    session.finish();
}
