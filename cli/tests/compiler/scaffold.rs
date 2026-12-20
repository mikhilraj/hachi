use super::*;
use shared_text_infrastructure::regex;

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

    let blocked = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"target":"rust-backend","kind":"target","name":"Library"}),
    ));
    assert_eq!(blocked["operations"], json!([]));
    assert_eq!(blocked["next_questions"][0]["kind"], "feature_scope");
    write_file(
        &manifest,
        &product.replace(
            "name='future'\ntarget='rust-backend'\nphase=1",
            "name='future'\ntarget='rust-backend'\nphase=2",
        ),
    );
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
    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"target":"rust-backend","kind":"feature","name":"LF-04"}),
    ));
    assert_eq!(plan["operations"], json!([]));
    assert_eq!(plan["warnings"][0]["code"], "out_of_phase");
    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"target":"rust-backend","kind":"feature","name":"LF-02"}),
    ));
    assert_eq!(plan["scope"]["feature"], "LF-02");
    assert!(operation(&plan, "backend/Cargo.toml").contains("dueback"));
    assert!(!plan["operations"].to_string().contains("crates/LF-02"));
    write_file(
        &repo.join("backend/crates/dueback/domain/src/legacy.rs"),
        "",
    );
    for declaration in [
        "pub mod models {}\n",
        "#[path = \"legacy.rs\"] pub(crate) mod models;\n",
        "#[r#path = \"legacy.rs\"] pub(crate) mod models;\n",
        "#[cfg(test)] pub(crate) mod models;\n",
    ] {
        write_file(&repo.join(lib), declaration);
        let plan = tool_payload(&session.call("hachi_scaffold", artifact("rust-backend")));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["next_questions"][0]["kind"], "conflicting_module");
    }
    write_file(&lock, &features.replace("backend = \"dueback\",", ""));
    let plan = tool_payload(&session.call("hachi_scaffold", artifact("rust-backend")));
    assert_eq!(plan["operations"], json!([]));
    assert_eq!(plan["next_questions"][0]["kind"], "missing_owner");
    session.finish();
}

#[test]
fn a_single_contributor_cannot_replace_a_missing_canonical_owner() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let lock = repo.join("product/features/feature-scope.toml");
    let features = fs::read_to_string(&lock).unwrap();
    write_file(&lock, &features.replace("backend = \"holdings\",", ""));
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (kind, name) in [("artifact", "Catalogue"), ("layer", "domain")] {
        let args = json!({"target":"rust-backend","kind":kind,"name":name,"feature":"LF-01"});
        let plan = tool_payload(&session.call("hachi_scaffold", args));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["next_questions"][0]["kind"], "missing_owner");
    }
    session.finish();
}

#[test]
fn shared_contracts_require_an_active_feature_contributor_without_a_lock() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    fs::remove_file(repo.join("product/features/feature-scope.toml")).unwrap();
    let manifest = repo.join("product/product.toml");
    let mut product = fs::read_to_string(&manifest).unwrap();
    product.push_str("\n[[modules]]\nname='renewals'\ntarget='rust-backend'\nphase=2\nfeatures=['LF-04']\nlayers=['domain']\n");
    write_file(&manifest, &product);
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for args in [
        json!({"target":"_cross_target","kind":"feature","name":"LF-04"}),
        json!({"target":"_cross_target","kind":"feature","name":"Renew","feature":"LF-04"}),
        json!({"target":"rust-backend","kind":"repo","name":"Renew","feature":"LF-04"}),
    ] {
        let plan = tool_payload(&session.call("hachi_scaffold", args));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["warnings"][0]["code"], "out_of_phase");
    }
    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"target":"_cross_target","kind":"feature","name":"LF-02"}),
    ));
    assert!(operation(&plan, "contracts/crates/shared/api/domain/src/lib.rs").contains("LF-02"));
    session.finish();
}

#[test]
fn configured_out_module_files_block_the_whole_artifact() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let src = repo.join("backend/crates/dueback/domain/src");
    write_file(&src.join("lib.rs"), "pub mod models;\n");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (file, attr) in [
        ("models.rs", "#![cfg(test)]\n"),
        (
            "models/mod.rs",
            "//! Models\n#![cfg_attr(unix, cfg(test))]\npub mod entities;\n",
        ),
    ] {
        write_file(&src.join(file), attr);
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"target":"rust-backend","kind":"artifact","name":"Borrow","feature":"LF-02"}),
        ));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["next_questions"][0]["kind"], "conflicting_module");
        fs::remove_file(src.join(file)).unwrap();
    }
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
    assert!(
        operation(&plan, "android/settings.gradle.kts").contains("includeBuild(\"build-logic\")")
    );
    let app = operation(&plan, "app/samplelib.app.feature.gradle.kts");
    assert!(app.contains("id(\"com.android.library\")"));
    assert!(app.contains("id(\"org.jetbrains.kotlin.plugin.compose\")"));
    assert!(app.contains("buildFeatures.compose = true"));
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
    for (plugin, class) in [
        ("jvm", "Jvm"),
        ("android", "Android"),
        ("publishing", "Publishing"),
        ("firewall", "Firewall"),
    ] {
        let script = operation(&plan, &format!("sdk/samplelib.sdk.{plugin}.gradle.kts"));
        assert!(script.contains(&format!("apply<sdk.SamplelibSdk{class}Plugin>()")));
    }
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
    assert!(
        operation(&plan, "app/samplelib.custom.feature.gradle.kts").contains("com.android.library")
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
fn shared_android_build_resolves_the_declared_conventions() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let args = json!({"target":"kotlin-app","name":"Borrow","feature":"LF-02","kind":"repo"});
    let plan = preview(&mut session, &repo, "hachi_scaffold", args.clone());
    assert_eq!(plan["next_questions"], json!([]));
    let settings = operation(&plan, "android/settings.gradle.kts");
    assert_eq!(settings.matches("includeBuild(\"build-logic\")").count(), 1);
    assert!(settings.contains("include(\":feature:shelving\")"));
    assert!(settings.contains("include(\":sdk:accession:domain\")"));
    assert!(
        operation(&plan, "build-logic/settings.gradle.kts").contains("include(\":convention\")")
    );
    let convention = "android/build-logic/convention/build.gradle.kts";
    assert!(operation(&plan, convention).contains("`kotlin-dsl`"));
    assert!(operation(&plan, convention).contains("org.jetbrains.kotlin:kotlin-gradle-plugin"));
    assert!(operation(&plan, convention).contains("com.android.tools.build:gradle"));
    assert_eq!(plan["warnings"], json!([]));
    let jvm = operation(&plan, "sdk/SamplelibSdkJvmPlugin.kt");
    assert!(jvm.contains("pluginManager.apply(\"org.jetbrains.kotlin.jvm\")"));
    assert!(jvm.contains("explicitApi()") && jvm.contains("jvmToolchain("));
    assert!(jvm.contains("lockAllConfigurations()") && jvm.contains("useJUnitPlatform()"));
    let android = operation(&plan, "sdk/SamplelibSdkAndroidPlugin.kt");
    assert!(android.contains("pluginManager.apply(\"com.android.library\")"));
    assert!(android.contains("resourcePrefix = \"samplelib_sdk_\""));
    let publishing = operation(&plan, "sdk/SamplelibSdkPublishingPlugin.kt");
    assert!(publishing.contains("maven-publish") && publishing.contains("checkKotlinAbi"));
    let firewall = operation(&plan, "sdk/SamplelibSdkFirewallPlugin.kt");
    assert!(firewall.contains("tasks.register(\"checkDependencyOwners\")"));
    assert!(firewall.contains("tasks.register(\"checkLayerEdges\")"));
    assert!(firewall.contains("configuration.allDependencies"));
    assert!(firewall.contains("sdk/dependency-owners.toml"));
    assert!(operation(&plan, "sdk/dependency-owners.toml").contains("[exceptions]"));
    let file = "android/build-logic/convention/src/main/kotlin/sdk/SamplelibSdkFirewallPlugin.kt";
    let inspection = tool_payload(&session.call(
        "hachi_inspect_artifacts",
        json!({"target":"kotlin-sdk","paths":[file],"include_comments":false}),
    ));
    let symbols = inspection["files"][0]["symbols"].as_array().unwrap();
    assert!(symbols.iter().any(|s| s["name"] == "apply"));
    for symbol in symbols {
        assert!(
            symbol["schema"]
                .as_str()
                .is_some_and(|path| path.contains("/composition_root/")),
            "{symbol}"
        );
    }
    let repeated = tool_payload(&session.call("hachi_scaffold", args.clone()));
    assert_eq!(repeated["warnings"], plan["warnings"]);
    let implemented =
        "android/build-logic/convention/src/main/kotlin/sdk/samplelib.sdk.jvm.gradle.kts";
    write_file(&repo.join(implemented), "plugins { kotlin(\"jvm\") }\n");
    let custom = tool_payload(&session.call("hachi_scaffold", args.clone()));
    assert!(
        custom["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["source"] == implemented && w["code"] == "existing_file")
    );
    assert_eq!(
        operation(&custom, implemented),
        "plugins { kotlin(\"jvm\") }\n"
    );

    write_file(&repo.join(convention), "// Existing build logic\n");
    let plan = tool_payload(&session.call("hachi_scaffold", args));
    assert_eq!(plan["next_questions"][0]["kind"], "plugin");
    assert_eq!(plan["next_questions"][0]["source"], convention);
    assert!(!plan["operations"].to_string().contains(convention));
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
        ("wasm-runtime", "match"),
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

#[test]
fn implicit_feature_ids_follow_split_and_module_phase_declarations() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let lock = repo.join("product/features/feature-scope.toml");
    let manifest = repo.join("product/product.toml");
    let features = fs::read_to_string(&lock).unwrap();
    let product = fs::read_to_string(&manifest).unwrap();
    write_file(
        &manifest,
        &(product
            + "\n[[modules]]\nname='renewals'\ntarget='rust-backend'\nphase=2\nfeatures=['LF-04']\nlayers=['domain']\n"),
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let request = |id: &str| json!({"target":"rust-backend","kind":"feature","name":id});
    for has_lock in [true, false] {
        if !has_lock {
            fs::remove_file(&lock).unwrap();
        }
        let plan = tool_payload(&session.call("hachi_scaffold", request("LF-04")));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["warnings"][0]["code"], "out_of_phase");
        let plan = tool_payload(&session.call("hachi_scaffold", request("LF-02")));
        assert!(operation(&plan, "backend/Cargo.toml").contains("dueback"));
    }
    write_file(
        &lock,
        &features
            .replace("phase_2 = []", "phase_2 = ['LF-02']")
            .replace("split = []", "split = ['LF-02']"),
    );
    let mut args = request("LF-02");
    for explicit in [false, true] {
        if explicit {
            args["feature"] = json!("LF-02");
        }
        let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
        assert_eq!(plan["warnings"], json!([]));
        assert!(operation(&plan, "backend/Cargo.toml").contains("dueback"));
    }
    session.finish();
}

#[test]
fn existing_gradle_placeholders_upgrade_and_custom_classes_survive() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let logic = "android/build-logic/convention";
    let script = format!("{logic}/src/main/kotlin/sdk/samplelib.sdk.jvm.gradle.kts");
    let class = format!("{logic}/src/main/kotlin/sdk/SamplelibSdkJvmPlugin.kt");
    let existing = "package sdk\n// Local implementation\n";
    write_file(&repo.join(&script), "plugins {\n    base\n}\n");
    write_file(&repo.join(&class), existing);
    write_file(
        &repo.join("android/build-logic/settings.gradle.kts"),
        "include(\":convention\")\n",
    );
    write_file(
        &repo.join(format!("{logic}/build.gradle.kts")),
        "plugins {\n    `kotlin-dsl`\n}\n\nrepositories {\n    gradlePluginPortal()\n    mavenCentral()\n}\n",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let plan = preview(
        &mut session,
        &repo,
        "hachi_scaffold",
        json!({"target":"kotlin-sdk","kind":"artifact","name":"Borrow","feature":"LF-02"}),
    );
    assert_eq!(plan["next_questions"], json!([]));
    assert!(operation(&plan, &script).contains("apply<sdk.SamplelibSdkJvmPlugin>()"));
    assert_eq!(operation(&plan, &class), existing);
    assert!(operation(&plan, "build-logic/settings.gradle.kts").contains("libs.versions.toml"));
    session.finish();
}

#[test]
fn pending_owner_and_phase_markers_block_artifacts() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let lock = repo.join("product/features/feature-scope.toml");
    let original = fs::read_to_string(&lock).unwrap();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for source in [
        original.replacen("owners = { backend = \"dueback\", rust_sdk = \"dueback\", kotlin_sdk = \"colophon\", kotlin_app = \"shelving\" }",
            "[features.owners]\nbackend='dueback' # [fill] choose owner\nrust_sdk='dueback'\nkotlin_sdk='colophon'\nkotlin_app='shelving'", 1),
        original.replacen("\"LF-02\",", "\"LF-02\", # [fill] phase\n", 1),
        original.replace("[phases]", "[phases] # [fill]"),
    ] {
        write_file(&lock, &source);
        let plan = tool_payload(&session.call("hachi_scaffold",
            json!({"target":"rust-backend","kind":"artifact","name":"Borrow","feature":"LF-02"})));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["next_questions"][0]["kind"], "feature_scope");
    }
    session.finish();
}

#[test]
fn inactive_android_only_feature_cannot_create_shared_contracts() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    fs::remove_file(repo.join("product/features/feature-scope.toml")).unwrap();
    let manifest = repo.join("product/product.toml");
    write_file(
        &manifest,
        &(fs::read_to_string(&manifest).unwrap()
            + "\n[[modules]]\nname='renewals'\ntarget='kotlin-app'\nfeatures=['LF-04']\nlayers=['presentation']\n"),
    );
    let modules = repo.join("product/contracts/kotlin-app-modules.toml");
    write_file(
        &modules,
        &(fs::read_to_string(&modules).unwrap()
            + "\n[[feature_modules]]\ngradle_path=':feature:renewals'\nfeature_ids=['LF-04']\nphase=2\ngenerated=false\nincluded_in_settings=false\n"),
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (target, kind) in [
        ("kotlin-app", "feature"),
        ("_cross_target", "feature"),
        ("kotlin-app", "repo"),
    ] {
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"target":target,"kind":kind,"feature":"LF-04","name":"Renew"}),
        ));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["warnings"][0]["code"], "out_of_phase");
    }
    session.finish();
}

#[test]
fn sdk_conventions_enforce_custom_buckets_and_strict_root_resolution() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"target":"kotlin-sdk","kind":"feature","name":"Borrow","feature":"LF-02"}),
    ));
    let firewall = operation(&plan, "sdk/SamplelibSdkFirewallPlugin.kt");
    assert!(
        firewall.contains("is ProjectDependency -> if (android && !configuration.isCanBeDeclared")
    );
    assert!(firewall.contains("dependency.files.files.singleOrNull()"));
    assert!(firewall.contains(r#"else "android.jar""#));
    assert!(firewall.contains("jar.name == expected"));
    assert!(firewall.contains("bootClasspath.get().any"));
    assert!(firewall.contains(r#"it.asFile.name == "android.jar""#));
    assert!(!firewall.contains(r#"configuration.startsWith("test")"#));
    let patterns: Vec<_> = firewall
        .split("private fun isTest(")
        .nth(1)
        .unwrap()
        .split("\n\n")
        .next()
        .unwrap()
        .split("Regex(\"")
        .skip(1)
        .map(|s| regex::Regex::new(&format!("^{}$", s.split('"').next().unwrap())).unwrap())
        .collect();
    for name in [
        "testImplementation",
        "testRuntimeOnly",
        "testCompileOnly",
        "testDebugCompileClasspath",
        "androidTestApi",
        "debugUnitTestImplementation",
        "debugAndroidTestRuntimeOnly",
    ] {
        assert!(patterns.iter().any(|re| re.is_match(name)), "{name}");
    }
    for name in [
        "testimonyCodegen",
        "dataUnitTestCompileClasspath",
        "testimonyImplementation",
        "testDataImplementation",
        "androidTestReportsApi",
        "customUnitTestImplementation",
    ] {
        assert!(!patterns.iter().any(|re| re.is_match(name)), "{name}");
    }
    for name in [
        "testDebugImplementation",
        "testReleaseRuntimeOnly",
        "debugUnitTestImplementation",
    ] {
        assert!(!patterns[0].is_match(name));
    }
    assert!(firewall.contains(
        "!outgoing && ANDROID_TEST_CLASSPATH.matches(name) && dependency.path == project.path"
    ));
    assert!(firewall.contains(
        r#""androidLintTool" -> android && coordinate == "com.android.tools.lint:lint-gradle""#
    ));
    assert!(firewall.contains(r#""unified-test-platform-gradle-work-action" -> android &&"#));
    assert!(firewall.contains(r#"coordinate == "com.android.tools.utp:gradle-work-action""#));
    assert!(!firewall.contains("|| ANDROID_TEST_CLASSPATH.matches(configuration)"));
    assert!(
        firewall
            .contains("android && !configuration.isCanBeDeclared && configuration.isCanBeResolved")
    );
    assert!(firewall.contains("dependency !in configuration.dependencies"));
    assert!(firewall.contains("dependency is ProjectDependency && dependency.path in TEST_PROJECTS && dependency.path != project.path"));
    assert!(firewall.contains(r#""androidJdkImage", "androidApis" -> android && dependency is FileCollectionDependency &&"#));
    assert!(firewall.contains(r#""core-for-system-modules.jar""#));
    assert!(firewall.contains("it.asFile.resolveSibling(expected) == jar"));
    assert!(firewall.contains(
        "if (configuration.isCanBeDeclared) {\n                configuration.allDependencies"
    ));
    assert!(operation(&plan, "android/build.gradle.kts").contains("id(\"samplelib.sdk.resolve\")"));
    assert!(
        operation(&plan, "sdk/samplelib.sdk.resolve.gradle.kts")
            .contains("apply<sdk.SamplelibSdkResolvePlugin>()")
    );
    let plugin = operation(&plan, "sdk/SamplelibSdkResolvePlugin.kt");
    for text in [
        "tasks.register(\"resolveLockedDependencies\")",
        "register(project)",
        "register(child)",
        "dependsOn(task)",
        "LockMode.STRICT",
        "owner.buildscript.configurations",
        "componentFilter",
    ] {
        assert!(plugin.contains(text), "{text}");
    }
    for kind in ["jvm", "android"] {
        assert!(
            !operation(&plan, &format!("sdk/samplelib.sdk.{kind}.gradle.kts"))
                .contains("LockMode.DEFAULT")
        );
    }
    session.finish();
}

#[test]
fn pending_android_decisions_block_artifacts_and_android_only_shared_files() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let rules = repo.join("product/contracts/kotlin-app-modules.toml");
    let original = fs::read_to_string(&rules).unwrap();
    let manifest = repo.join("product/product.toml");
    let product = fs::read_to_string(&manifest).unwrap();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (key, marker) in [
        ("\"LF-02\",", "confirm"),
        ("[[feature_modules]]", "fill"),
        ("gradle_path = \":feature:shelving\"", "confirm"),
        ("feature_ids = [\"LF-01\", \"LF-02\", \"LF-03\"]", "fill"),
        ("phase = 1", "fill"),
        ("generated = true", "fill"),
        ("plugin = \"{project}.app.feature\"", "confirm"),
        ("[feature_ids]", "confirm"),
        ("shelving = \"LF-01, LF-02 and LF-03\"", "confirm"),
        ("included_in_settings = true", "fill"),
    ] {
        write_file(
            &rules,
            &original.replace(key, &format!("{key} # [{marker}] decision\n")),
        );
        for (kind, target) in [
            ("artifact", "kotlin-app"),
            ("feature", "_cross_target"),
            ("repo", "kotlin-app"),
        ] {
            let app_only = "[targets]\nactive=['_cross_target','kotlin-app']\n\
                [[modules]]\nname='shelving'\ntarget='kotlin-app'\nphase=1\nfeatures=['LF-02']\nlayers=['presentation']";
            write_file(
                &manifest,
                if kind == "artifact" {
                    &product
                } else {
                    app_only
                },
            );
            let plan = tool_payload(&session.call(
                "hachi_scaffold",
                json!({"kind":kind,"target":target,"name":"Borrow","feature":"LF-02"}),
            ));
            assert_eq!(plan["operations"], json!([]), "{key} {target}");
            assert_eq!(plan["next_questions"][0]["kind"], "incomplete_contract");
        }
    }
    session.finish();
}

#[test]
fn disabled_resolver_requires_an_application_question() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (line, pending) in [
        (
            "id(\"samplelib.sdk.resolve\").version(\n\"1.0\"\n).apply(false)",
            true,
        ),
        (
            "id(\"samplelib.sdk.resolve\").version(\n\"1.0\"\n).apply(true)",
            false,
        ),
        (r#"if (false) id("samplelib.sdk.resolve")"#, true),
        ("// id(\"samplelib.sdk.resolve\")", true),
        ("id(\"samplelib.sdk.resolve\") apply false", true),
        ("id(\"samplelib.sdk.resolve\").apply(false)", true),
        (
            r#"id("samplelib.sdk.resolve") version "1.0" apply false"#,
            true,
        ),
        (
            r#"id("samplelib.sdk.resolve") version libs.versions.sdk.get() apply false"#,
            true,
        ),
        (
            r#"id("samplelib.sdk.resolve") version libs.versions.sdk.get() apply true"#,
            false,
        ),
        (r#"id("samplelib.sdk.resolve").apply((false))"#, true),
        (
            r#"id("samplelib.sdk.resolve").version("1.0").apply(true)"#,
            false,
        ),
        ("id ( \"samplelib.sdk.resolve\" )", false),
    ] {
        write_file(
            &repo.join("android/build.gradle.kts"),
            &format!("plugins {{\n {line}\n}}\n"),
        );
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"kind":"feature","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"}),
        ));
        assert_eq!(
            plan["next_questions"].as_array().unwrap().iter().any(|q| {
                q["kind"] == "plugin"
                    && q["source"] == "android/build.gradle.kts"
                    && q["prompt"]
                        .as_str()
                        .is_some_and(|p| p.starts_with("Apply "))
            }),
            pending,
            "{line}"
        );
    }
    session.finish();
}

#[test]
fn android_locks_cover_settings_buildscript_and_included_projects() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"kind":"repo","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"}),
    ));
    for path in [
        "android/settings.gradle.kts",
        "build-logic/settings.gradle.kts",
        "android/build.gradle.kts",
    ] {
        let script = operation(&plan, path);
        assert!(script.contains("resolutionStrategy.activateDependencyLocking()"));
        assert!(script.contains("lockMode.set(LockMode.STRICT)"));
    }
    for path in [
        "android/settings-gradle.lockfile",
        "build-logic/settings-gradle.lockfile",
    ] {
        assert!(operation(&plan, path).contains("empty=classpath,incomingCatalogForLibs0"));
    }
    let settings = operation(&plan, "build-logic/settings.gradle.kts");
    assert!(
        settings.contains("gradle.beforeProject") && settings.contains("lockAllConfigurations()")
    );
    let plugin = operation(&plan, "sdk/SamplelibSdkResolvePlugin.kt");
    assert!(plugin.contains("configurations.maybeCreate(\"androidApis\")"));
    let root = plan["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|op| op["path"] == "android/build.gradle.kts")
        .unwrap();
    assert_eq!(root["owner_target"], "_cross_target");
    session.finish();
}

#[test]
fn existing_settings_and_locks_require_classpath_state() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let args = json!({"kind":"repo","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"});
    let initial = tool_payload(&session.call("hachi_scaffold", args.clone()));
    let settings = "android/settings.gradle.kts";
    let lock = "android/settings-gradle.lockfile";
    let included = "android/build-logic/settings-gradle.lockfile";
    write_file(
        &repo.join(settings),
        "dependencyResolutionManagement {}\n// buildscript { configurations.classpath { resolutionStrategy.activateDependencyLocking() } }\n",
    );
    for path in [lock, included] {
        write_file(
            &repo.join(path),
            "# empty=classpath\nempty=incomingCatalogForLibs0\n",
        );
    }
    let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
    for path in [settings, lock, included] {
        assert!(
            plan["next_questions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|q| q["source"] == path),
            "{path}"
        );
    }
    assert_eq!(
        operation(&plan, lock),
        fs::read_to_string(repo.join(lock)).unwrap()
    );
    let script = operation(&initial, settings);
    for inactive in ["if (false) ", "if (false)\n"] {
        write_file(
            &repo.join(settings),
            &script.replace(
                "resolutionStrategy.",
                &format!("{inactive}resolutionStrategy."),
            ),
        );
        let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
        assert!(
            plan["next_questions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|q| q["source"] == settings
                    && q["prompt"].as_str().unwrap().contains("locking"))
        );
    }
    write_file(
        &repo.join(settings),
        "// pluginManagement and dependencyResolutionManagement\n",
    );
    let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
    assert!(operation(&plan, settings).contains("pluginManagement {"));
    assert!(operation(&plan, settings).contains("dependencyResolutionManagement {"));
    write_file(&repo.join(settings), script);
    for path in [lock, included] {
        write_file(
            &repo.join(path),
            "org.example:plugin:1=classpath\nempty=incomingCatalogForLibs0\n",
        );
    }
    let plan = tool_payload(&session.call("hachi_scaffold", args));
    assert_eq!(plan["next_questions"], json!([]));
    session.finish();
}

#[test]
fn settings_locking_requires_unconditional_final_strict_state() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let args = json!({"kind":"repo","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"});
    let initial = tool_payload(&session.call("hachi_scaffold", args.clone()));
    let settings = "android/settings.gradle.kts";
    let script = operation(&initial, settings);
    for (label, modified) in [
        (
            "brace-less if false",
            script.replace(
                "    configurations.classpath { resolutionStrategy.activateDependencyLocking() }",
                "    if (false)\n        configurations.classpath {\n            resolutionStrategy.activateDependencyLocking()\n        }",
            ),
        ),
        (
            "later deactivate",
            script.replace(
                "    dependencyLocking { lockMode.set(LockMode.STRICT) }",
                "    dependencyLocking { lockMode.set(LockMode.STRICT) }\n    configurations.classpath { resolutionStrategy.deactivateDependencyLocking() }",
            ),
        ),
        (
            "reset",
            script.replace("lockMode.set(LockMode.STRICT) }", "lockMode.set(LockMode.STRICT) }\n    dependencyLocking { this.lockMode.unset() }"),
        ),
        (
            "later lenient",
            script.replace(
                "    dependencyLocking { lockMode.set(LockMode.STRICT) }",
                "    dependencyLocking { lockMode.set(LockMode.STRICT) }\n    dependencyLocking { lockMode.set(LockMode.LENIENT) }",
            ),
        ),
    ] {
        assert_ne!(modified, script, "{label}");
        write_file(&repo.join(settings), &modified);
        let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
        assert!(
            plan["next_questions"].as_array().unwrap().iter().any(|q| {
                q["source"] == settings
                    && q["prompt"].as_str().unwrap_or_default().contains("locking")
            }),
            "{label} {plan}"
        );
    }
    write_file(&repo.join(settings), script);
    let plan = tool_payload(&session.call("hachi_scaffold", args));
    assert!(
        !plan["next_questions"].as_array().unwrap().iter().any(|q| {
            q["source"] == settings && q["prompt"].as_str().unwrap_or_default().contains("locking")
        }),
        "{plan}"
    );
    session.finish();
}

#[test]
fn root_build_requires_buildscript_locking_when_resolver_is_applied() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let args = json!({"kind":"repo","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"});
    let initial = tool_payload(&session.call("hachi_scaffold", args.clone()));
    let root = "android/build.gradle.kts";
    let generated = operation(&initial, root);
    assert!(generated.contains("buildscript {"));
    let unlocked = "plugins {\n    id(\"samplelib.sdk.resolve\")\n}\n";
    for content in [
        unlocked.to_owned(),
        generated.replace(
            "resolutionStrategy.activateDependencyLocking()",
            "resolutionStrategy.deactivateDependencyLocking()",
        ),
    ] {
        write_file(&repo.join(root), &content);
        let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
        assert!(
            plan["next_questions"].as_array().unwrap().iter().any(|q| {
                q["source"] == root && q["prompt"].as_str().unwrap_or_default().contains("locking")
            }),
            "{content} {plan}"
        );
    }
    write_file(&repo.join(root), generated);
    let plan = tool_payload(&session.call("hachi_scaffold", args));
    assert!(
        !plan["next_questions"].as_array().unwrap().iter().any(|q| {
            q["source"] == root && q["prompt"].as_str().unwrap_or_default().contains("locking")
        }),
        "{plan}"
    );
    session.finish();
}

#[test]
fn commented_or_disabled_includes_do_not_count_as_workspace_membership() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let args = json!({"kind":"repo","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"});
    let initial = tool_payload(&session.call("hachi_scaffold", args.clone()));
    let settings = "android/settings.gradle.kts";
    let script = operation(&initial, settings);
    let line = script
        .lines()
        .find(|line| line.trim().starts_with("include(\":sdk:"))
        .unwrap()
        .trim()
        .to_owned();
    for (label, wrapped) in [
        ("block comment", format!("/*\n{line}\n*/")),
        (
            "raw string",
            format!("val greeting = \"\"\"café\n{line}\n\"\"\""),
        ),
        ("nested condition", format!("if ((false)) {{\n{line}\n}}")),
        ("disabled block", format!("if (false) {{\n    {line}\n}}")),
        ("disabled statement", format!("if (false)\n    {line}")),
    ] {
        let modified = script.replacen(&line, &wrapped, 1);
        write_file(&repo.join(settings), &modified);
        let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
        let updated = operation(&plan, settings);
        assert_eq!(updated.matches(&line).count(), 2, "{label} {updated}");
        assert_eq!(updated, format!("{modified}{line}\n"), "{label}");
    }
    session.finish();
}

#[test]
fn lockfile_configuration_lists_reject_whitespace() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let args = json!({"kind":"repo","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"});
    let lock = "android/settings-gradle.lockfile";
    for invalid in [
        "empty=other, classpath\n",
        "empty=classpath \n",
        "nonsense=classpath\n",
        "a::1=classpath\n",
        "empty=classpath, incomingCatalogForLibs0\n",
        "empty=classpath,\n",
    ] {
        write_file(&repo.join(lock), invalid);
        let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
        assert!(
            plan["next_questions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|q| q["source"] == lock),
            "{invalid} {plan}"
        );
    }
    write_file(
        &repo.join(lock),
        "empty=classpath,incomingCatalogForLibs0\n",
    );
    let plan = tool_payload(&session.call("hachi_scaffold", args));
    assert!(
        !plan["next_questions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["source"] == lock),
        "{plan}"
    );
    session.finish();
}

#[test]
fn firewall_plugin_narrows_test_exemptions_and_keeps_android_rules_android_only() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"kind":"feature","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"}),
    ));
    let firewall = operation(&plan, "sdk/SamplelibSdkFirewallPlugin.kt");
    assert!(!firewall.contains(r#"name.contains("Test")"#), "{firewall}");
    assert!(firewall.contains("isTest(name, android)"), "{firewall}");
    assert!(
        firewall.contains("private fun isTest(configuration: String, android: Boolean): Boolean"),
        "{firewall}"
    );
    assert!(firewall.contains("isTest(name, android)"), "{firewall}");
    assert!(
        firewall.contains(
            "(android && configuration.matches(Regex(\"androidTest(Debug|Release)?(Api|Implementation|CompileOnly|RuntimeOnly|AnnotationProcessor|CompileClasspath|RuntimeClasspath)\")))"
        ),
        "{firewall}"
    );
    assert!(
        firewall.contains(
            "(android && configuration.matches(Regex(\"(debug|release)(UnitTest|AndroidTest)(Api|Implementation|CompileOnly|RuntimeOnly|AnnotationProcessor)\")))"
        ),
        "{firewall}"
    );
    assert!(
        firewall.contains("isTest(configuration, android)"),
        "{firewall}"
    );
    session.finish();
}

#[test]
fn resolver_apply_boolean_expressions_match_gradle_evaluation() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (line, pending) in [
        (r#"id("samplelib.sdk.resolve").apply(apply = false)"#, true),
        (r#"id("samplelib.sdk.resolve").apply(!true)"#, true),
        (r#"id("samplelib.sdk.resolve").apply(false,)"#, true),
        (r#"id("samplelib.sdk.resolve").apply(true == false)"#, true),
        (r#"id("samplelib.sdk.resolve").apply(true != false)"#, false),
        (r#"id("samplelib.sdk.resolve").apply(false || true)"#, false),
        (r#"id("samplelib.sdk.resolve").apply(true && false)"#, true),
        (r#"id("samplelib.sdk.resolve").apply(!false)"#, false),
        (r#"id("samplelib.sdk.resolve").apply(apply = true)"#, false),
        (r#"id("samplelib.sdk.resolve").apply(false || false)"#, true),
    ] {
        write_file(
            &repo.join("android/build.gradle.kts"),
            &format!("plugins {{\n    {line}\n}}\n"),
        );
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"kind":"feature","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"}),
        ));
        let apply_question = plan["next_questions"].as_array().unwrap().iter().any(|q| {
            q["source"] == "android/build.gradle.kts"
                && q["prompt"]
                    .as_str()
                    .is_some_and(|prompt| prompt.starts_with("Apply "))
        });
        assert_eq!(apply_question, pending, "{line} {plan}");
    }
    session.finish();
}

#[test]
fn rust_artifact_uses_the_library_target_from_the_manifest() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let manifest = repo.join("backend/crates/dueback/domain/Cargo.toml");
    write_file(
        &manifest,
        "[package]\nname='dueback-domain'\nversion='0.1.0'\n[lib]\npath='src/domain.rs'\n",
    );
    let plan = preview(
        &mut session,
        &repo,
        "hachi_scaffold",
        json!({"target":"rust-backend","kind":"artifact","name":"Borrow","feature":"LF-02"}),
    );
    assert!(operation(&plan, "domain/src/domain.rs").contains("pub mod models;"));
    assert!(!manifest.with_file_name("src").join("lib.rs").exists());
    session.finish();
}

#[test]
fn generated_conventions_repair_without_signature_or_section_errors() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let plan = preview(
        &mut session,
        &repo,
        "hachi_scaffold",
        json!({"kind":"repo","target":"kotlin-sdk","name":"Borrow","feature":"LF-02"}),
    );
    assert_eq!(plan["summary"]["create"], 117);
    let paths: Vec<_> = plan["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|op| op["path"].as_str())
        .filter(|p| p.contains("/convention/") && p.ends_with(".kt"))
        .collect();
    assert_eq!(paths.len(), 7);
    preview(
        &mut session,
        &repo,
        "hachi_docs",
        json!({"target":"kotlin-sdk","paths":paths,"action":"repair-preview"}),
    );
    let audit = tool_payload(&session.call(
        "hachi_docs",
        json!({"target":"kotlin-sdk","paths":paths,"action":"audit"}),
    ));
    let findings: Vec<_> = audit["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] != "placeholder")
        .collect();
    assert!(findings.is_empty(), "{findings:?}");
    session.finish();
}

#[test]
fn rust_artifact_requires_a_distinct_reachable_library() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let root = "backend/crates/dueback/domain";
    for config in [
        "[lib]\npath='src/models.rs'",
        "autolib=false\n[[bin]]\nname='dueback'\npath='src/main.rs'",
    ] {
        write_file(
            &repo.join(root).join("Cargo.toml"),
            &format!("[package]\nname='dueback'\nversion='0.1.0'\n{config}\n"),
        );
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"target":"rust-backend","kind":"artifact","name":"Borrow","feature":"LF-02"}),
        ));
        assert!(
            plan["next_questions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|q| q["kind"] == "conflicting_module"),
            "{plan}"
        );
        assert!(!plan["operations"].to_string().contains(root));
    }
    session.finish();
}

#[test]
fn settings_management_follows_imports_and_precedes_the_buildscript() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let settings = "android/settings.gradle.kts";
    let imports = "// Settings\nimport java.util.Locale\nimport java.io.* // preserved\n";
    let script = "buildscript {\n    configurations.classpath { resolutionStrategy.activateDependencyLocking() }\n    dependencyLocking { lockMode.set(LockMode.STRICT) }\n}\nrootProject.name = \"Acme\".lowercase(Locale.ROOT)\n";
    write_file(&repo.join(settings), &format!("{imports}{script}"));
    let plan = preview(
        &mut session,
        &repo,
        "hachi_scaffold",
        json!({"kind":"feature","name":"Borrow","target":"kotlin-sdk","feature":"LF-02"}),
    );
    let result = operation(&plan, settings);
    assert!(
        result.starts_with(&format!("{imports}pluginManagement {{")),
        "{result}"
    );
    assert!(result.contains(script));
    assert_eq!(plan["next_questions"], json!([]));
    session.finish();
}

#[test]
fn shared_contracts_require_a_discoverable_library() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let file = repo.join("contracts/crates/shared/api/domain/Cargo.toml");
    let package = "[package]\nname='shared-api-domain'\nversion='0.1.0'\nautolib=false\n[[bin]]\nname='app'\npath='src/main.rs'\n";
    let args = json!({"kind":"feature","name":"Borrow","target":"_cross_target","feature":"LF-02"});
    write_file(&file, package);
    let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
    assert_eq!(plan["next_questions"][0]["kind"], "conflicting_module");
    assert_eq!(plan["operations"], json!([]));
    write_file(&file, &format!("{package}[lib]\npath='src/shared.rs'\n"));
    let plan = tool_payload(&session.call("hachi_scaffold", args));
    assert!(operation(&plan, "domain/src/shared.rs").contains("Shared Borrow"));
    session.finish();
}

#[test]
fn kotlin_feature_ids_are_distinct_from_fallback_packages() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let args = |kind, name| json!({"kind":kind,"name":name,"target":"kotlin-sdk"});
    let selected = tool_payload(&session.call("hachi_scaffold", args("feature", "LF-02")));
    assert_eq!(selected["next_questions"], json!([]));
    assert!(selected["summary"]["create"].as_u64().unwrap() > 0);
    write_file(
        &repo.join("product/product.toml"),
        "[targets]\nactive=['kotlin-sdk']\n",
    );
    for kind in ["feature", "artifact"] {
        let plan = tool_payload(&session.call("hachi_scaffold", args(kind, "check-out")));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["next_questions"][0]["kind"], "feature_scope");
    }
    session.finish();
}
