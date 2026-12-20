use super::*;
use shared_serialization_infrastructure::toml;
use shared_syntax_infrastructure::syn;
use std::collections::BTreeSet;

// Each path exercises the shipped registry, including the nested web and Android roots.
const CASES: [(&str, &str, &str); 28] = [
    ("_cross_target", "contracts/api/domain/src/item.rs", ""),
    (
        "rust-backend",
        "backend/crates/catalog/domain/src/item.rs",
        "composition_root/function",
    ),
    (
        "rust-sdk",
        "sdk/crates/catalog/domain/src/item.rs",
        "composition_root/function",
    ),
    (
        "rust-runtime",
        "runtime/crates/catalog/domain/src/item.rs",
        "composition_root/function",
    ),
    (
        "kotlin-sdk",
        "android/sdk/catalog/domain/src/main/kotlin/org/example/Item.kt",
        "composition_root/class",
    ),
    (
        "kotlin-app",
        "android/feature/catalog/src/main/kotlin/org/example/Item.kt",
        "composition_root/class",
    ),
    (
        "c-lib",
        "c/include/item.h",
        "shared/_template/abi/status/function",
    ),
    (
        "python-worker",
        "workers/catalog/src/catalog/api/schemas/item_schemas.py",
        "python/modules/_template/api/routes/class",
    ),
    (
        "react-web",
        "web/apps/store/src/features/catalog/item.ts",
        "composition_root/function",
    ),
    (
        "typescript-sdk",
        "ts-sdk/src/modules/catalog/domain/models/item.ts",
        "composition_root/function",
    ),
    (
        "wasm-runtime",
        "wasm/crates/catalog/application/src/item.rs",
        "rust/application/function",
    ),
    (
        "graphics",
        "graphics/shaders/compute/item.wgsl",
        "shaders/wgsl-module",
    ),
    (
        "swift-sdk",
        "ios/swift-sdk/Sources/AcmeSdkCatalogDomain/Specifications/ItemSpec.swift",
        "modules/_template/domain/specifications/struct",
    ),
    (
        "swift-app",
        "ios/swift-app/Sources/AcmeFeatureCatalog/UiModels/ItemUiModel.swift",
        "features/_template/presentation/ui_models/struct",
    ),
    (
        "browser-extension",
        "web/extensions/browser-extension/src/popup/item.ts",
        "popup/function",
    ),
    (
        "desktop",
        "desktop/crates/shell/presentation/src/commands/loans.rs",
        "modules/_template/commands/command/function",
    ),
    (
        "macos-app",
        "macos/macos-app/Sources/AcmeFeatureCatalog/UiModels/ItemUiModel.swift",
        "features/_template/presentation/ui_models/struct",
    ),
    (
        "watchos-app",
        "ios/watchos-app/Sources/AcmeWatchUI/Models/Item.swift",
        "presentation/struct",
    ),
    (
        "wear-app",
        "android/wear/feature/catalog/src/main/kotlin/org/example/Item.kt",
        "composition_root/class",
    ),
    (
        "cpp-backend",
        "cpp-backend/modules/catalog/domain/src/item.cpp",
        "composition_root/function",
    ),
    (
        "cpp-sdk",
        "cpp-sdk/modules/catalog/domain/src/item.cpp",
        "composition_root/function",
    ),
    (
        "cpp-runtime",
        "cpp-runtime/modules/catalog/domain/src/item.cpp",
        "composition_root/function",
    ),
    (
        "c-backend",
        "c-backend/modules/catalog/domain/src/item.c",
        "composition_root/function",
    ),
    (
        "c-sdk",
        "c-sdk/modules/catalog/domain/src/item.c",
        "composition_root/function",
    ),
    (
        "c-runtime",
        "c-runtime/modules/catalog/domain/src/item.c",
        "composition_root/function",
    ),
    (
        "goose-backend",
        "goose-backend/modules/catalog/domain/src/item.goose",
        "composition_root/function",
    ),
    (
        "goose-sdk",
        "goose-sdk/modules/catalog/domain/src/item.goose",
        "composition_root/function",
    ),
    (
        "goose-runtime",
        "goose-runtime/modules/catalog/domain/src/item.goose",
        "composition_root/function",
    ),
];

fn source(path: &str) -> (&'static str, &'static str) {
    match path.rsplit_once('.').unwrap().1 {
        "rs" => ("rust", "pub fn item() {}\n"),
        "kt" => ("kotlin", "class Item\n"),
        "swift" => ("swift", "package struct Item {}\n"),
        "ts" => ("typescript", "export function item() {}\n"),
        "c" | "h" | "cpp" => ("c", "int item(void);\n"),
        "goose" => ("goose", "fn item() -> i32 { return 0; }\n"),
        "py" => ("python", "class Item:\n    pass\n"),
        "wgsl" => ("wgsl", "@compute @workgroup_size(1)\nfn item() {}\n"),
        "toml" => ("toml", "[item]\nlabel = '# retained'\n"),
        _ => unreachable!(),
    }
}

fn shipped(stack: &Path, file: &str) {
    write_file(
        &stack.join(file),
        &fs::read_to_string(real_stack_root().join(file)).unwrap(),
    );
}

fn fixture() -> TempDir {
    let tmp = TempDir::new("parity");
    let repo = tmp.path();
    write_legacy_app(repo, &[]);
    let app = repo.join(".code-generation-config");
    let stack = app.join("stack");
    let registry = "_cross_target/folder-structures/repo.toml";
    shipped(&stack, registry);
    shipped(
        &stack,
        "_cross_target/comment-structures/_stakeholder_metadata.toml",
    );
    let doc = fs::read_to_string(stack.join(registry))
        .unwrap()
        .parse::<toml::Value>()
        .unwrap();
    let active: BTreeSet<_> = doc["targets"]
        .as_table()
        .unwrap()
        .iter()
        .filter(|(_, row)| row["status"].as_str() == Some("active"))
        .map(|(t, _)| t.as_str())
        .collect();
    assert_eq!(active, CASES.map(|c| c.0).into_iter().collect());
    let mut product = format!("[targets]\nactive={}\n", json!(CASES.map(|c| c.0)));
    write_file(
        &app.join("config/project.toml"),
        "[project]\nname='acme'\nkotlin_base_package='org.example'\n",
    );
    write_file(
        &app.join("product/contracts/items.toml"),
        &format!(
            "id='items'\ndomain='Catalog'\nproducer='_cross_target'\nconsumers={}\n",
            json!(&CASES.map(|c| c.0)[1..])
        ),
    );
    for (target, path, schema) in CASES {
        if !schema.is_empty() {
            shipped(
                &stack,
                &format!("{target}/comment-structures/{schema}.toml"),
            );
        }
        let layer = match target {
            "rust-backend" | "rust-sdk" | "rust-runtime" | "kotlin-sdk" | "swift-sdk"
            | "typescript-sdk" | "cpp-backend" | "cpp-sdk" | "cpp-runtime" | "c-backend"
            | "c-sdk" | "c-runtime" | "goose-backend" | "goose-sdk" | "goose-runtime" => "domain",
            "wasm-runtime" => "application",
            "desktop" => "commands",
            "swift-app" | "macos-app" | "watchos-app" | "wear-app" | "kotlin-app" => "presentation",
            "react-web" => "features",
            "python-worker" => "api",
            _ => "",
        };
        if !layer.is_empty() {
            let module = if target == "desktop" {
                "shell"
            } else {
                "catalog"
            };
            let layers = if target == "wasm-runtime" {
                fs::create_dir_all(repo.join("wasm/crates/catalog/domain")).unwrap();
                "['domain','application']".to_owned()
            } else {
                format!("['{layer}']")
            };
            product.push_str(&format!(
                "[[modules]]\nname='{module}'\ntarget='{target}'\nlayers={layers}\n"
            ));
            if target == "rust-sdk" {
                product.push_str("exports=false\n");
            }
        }
        write_file(&repo.join(path), source(path).1);
    }
    write_file(&app.join("product/product.toml"), &product);
    tmp
}

fn open(repo: &Path) -> McpSession {
    McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    })
}

#[test]
fn scoped_queries_graph_and_workflows() {
    let tmp = fixture();
    let repo = tmp.path();
    let mut s = McpSession::spawn(|cmd| {
        cmd.current_dir(repo)
            .env("HACHI_LOCAL_PATH", real_stack_root());
    });
    let ctx = tool_payload(&s.call("hachi_project_context", json!({"repo_path":repo})));
    assert_eq!(ctx["active_targets"].as_array().unwrap().len(), CASES.len());
    for (target, _, _) in CASES {
        assert!(
            ctx["active_targets"]
                .as_array()
                .unwrap()
                .contains(&json!(target))
        );
        let args = json!({"repo_path":repo,"target":target});
        let rules = tool_payload(&s.call("hachi_list_rules", args.clone()));
        assert_eq!(rules["rules"][0]["target"], target);
        let checks = tool_payload(&s.call("hachi_get_compliance_checklist", args));
        assert!(
            checks["documents"].as_array().unwrap().iter().any(|d| {
                d["path"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("{target}/compliance-test-prompts-for-llm-agent/"))
                    && !d["content"].as_str().unwrap().trim().is_empty()
            }),
            "{target}"
        );
        let pack = budgeted(&s.call(
            "hachi_task_pack",
            json!({"repo_dir":repo,"target":target,"task":rules["rules"][0]["rule_id"],"max_bytes":65536}),
        ));
        assert_eq!(pack["targets"][0], "_cross_target");
        assert_eq!(pack["targets"].as_array().unwrap().last().unwrap(), target);
        assert!(
            pack["rules"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["target"] == target),
            "{target} {pack}"
        );
        let start = budgeted(&s.call(
            "hachi_workflow_start",
            json!({"scope":"target","target":target,"workflow":"review"}),
        ));
        assert_eq!(start["snapshot_id"], pack["snapshot_id"]);
        assert_eq!(start["scope"], "target");
    }
    let plan = tool_payload(&s.call(
        "hachi_scaffold",
        json!({"kind":"repo","name":"catalog","target":"_cross_target"}),
    ));
    let missing = plan["next_questions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|q| q["kind"] == "missing_layout")
        .map(|q| q["source"].as_str().unwrap().split('/').next().unwrap())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        missing,
        BTreeSet::from([
            "browser-extension",
            "c-lib",
            "desktop",
            "graphics",
            "python-worker",
            "react-web",
            "cpp-backend",
            "cpp-sdk",
            "cpp-runtime",
            "c-backend",
            "c-sdk",
            "c-runtime",
            "goose-backend",
            "goose-sdk",
            "goose-runtime",
        ])
    );
    assert!(plan["next_questions"].as_array().unwrap().iter().any(|q| {
        q["kind"] == "missing_layout"
            && q["prompt"]
                .as_str()
                .unwrap()
                .contains("desktop shell/commands")
    }));
    assert!(
        plan["operations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|op| !op["path"].as_str().unwrap().starts_with("desktop/"))
    );
    for root in [
        "contracts/",
        "backend/",
        "sdk/",
        "runtime/",
        "ts-sdk/",
        "wasm/",
        "ios/swift-sdk/",
        "ios/swift-app/",
        "macos/macos-app/",
        "ios/watchos-app/",
        "android/wear/",
    ] {
        assert!(
            plan["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["path"].as_str().unwrap().starts_with(root)),
            "{root} {}",
            plan["next_questions"]
        );
    }
    s.finish();
}

#[test]
fn documentation_matches_sources_and_preserves_code() {
    let tmp = fixture();
    let repo = tmp.path();
    let mut s = open(repo);
    for (target, path, schema) in CASES.into_iter().chain([
        (
            "c-lib",
            "c/src/item.cpp",
            "shared/_template/abi/status/function",
        ),
        ("graphics", "graphics/shaders/items.toml", ""),
    ]) {
        let (lang, text) = source(path);
        write_file(&repo.join(path), text);
        let mut args = json!({"target":target,"paths":[path]});
        let inspection = tool_payload(&s.call("hachi_inspect_artifacts", args.clone()));
        assert_eq!(inspection["files"][0]["language"], lang, "{path}");
        assert_eq!(inspection["files"][0]["owner_target"], target);
        assert_eq!(inspection["coverage"]["symbols"], 1, "{path} {inspection}");
        args["action"] = json!("schema");
        let schemas = tool_payload(&s.call("hachi_docs", args.clone()));
        if schema.is_empty() {
            assert_eq!(schemas["schemas"], json!([]));
        } else {
            assert_eq!(
                schemas["schemas"][0]["path"],
                format!("{target}/comment-structures/{schema}.toml"),
                "{path} {inspection}"
            );
        }
        args["action"] = json!("audit");
        let audit = tool_payload(&s.call("hachi_docs", args.clone()));
        assert_eq!(audit["findings"][0]["code"], "missing_comment", "{path}");
        args["action"] = json!("repair-preview");
        let repair = preview(&mut s, repo, "hachi_docs", args);
        assert_eq!(repair["summary"]["update"], 1, "{path}");
        let repaired = fs::read_to_string(repo.join(path)).unwrap();
        if lang == "python" {
            assert!(repaired.starts_with("class Item:") && repaired.ends_with("    pass\n"));
        } else {
            assert!(repaired.ends_with(text), "{path}");
        }
        if lang == "wgsl" {
            assert!(repaired.starts_with("// Pipeline:"));
        }
        if lang == "toml" {
            assert!(repaired.starts_with("# Purpose:"));
        }
    }
    s.finish();
}

#[test]
fn render_modes_and_approved_application() {
    let tmp = fixture();
    let repo = tmp.path();
    let mut s = open(repo);
    for (target, path, _) in CASES {
        let code = format!("{target}/code-structures");
        if target == "_cross_target" {
            assert!(!real_stack_root().join(&code).exists());
            let matrix = include_str!("../../../STACK.md");
            let row = matrix
                .lines()
                .find(|line| line.starts_with("| `_cross_target` |"))
                .unwrap();
            assert_eq!(row.split('|').nth(6).unwrap().trim(), "—");
            continue;
        }
        assert!(real_stack_root().join(&code).is_dir(), "{target}");
        let (lang, text) = source(path);
        let comment = if lang == "python" { "#" } else { "//" };
        let mut template = String::from("[template]\n");
        for mode in ["skeleton", "stub", "complete"] {
            template.push_str(&format!("{mode}='''{comment} {mode} {{Name}}\n{text}'''\n"));
        }
        write_file(
            &repo.join(format!(
                ".code-generation-config/product/overrides/{code}/item.toml"
            )),
            &template,
        );
        for mode in ["skeleton", "stub", "complete"] {
            let args = json!({"target":target,"template_path":"item.toml","mode":mode,"output_path":path,"substitutions":{"Name":"Catalog"}});
            let plan = tool_payload(&s.call("hachi_render_artifact", args.clone()));
            assert_eq!(plan, tool_payload(&s.call("hachi_render_artifact", args)));
            let op = &plan["operations"][0];
            assert_eq!(op["path"], path);
            assert_eq!(op["action"], "update");
            assert!(
                op["content"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("{mode} Catalog"))
            );
            let result = tool_payload(&s.call("hachi_apply_plan", json!({"plan":plan})));
            assert_eq!(result["dry_run"], true);
            assert_eq!(fs::read_to_string(repo.join(path)).unwrap(), source(path).1);
            if mode == "complete" {
                let applied =
                    tool_payload(&s.call("hachi_apply_plan", json!({"plan":plan,"approve":true})));
                assert_eq!(applied["status"], "applied");
                assert_eq!(fs::read_to_string(repo.join(path)).unwrap(), op["content"]);
            }
        }
    }
    s.finish();
}

#[test]
fn repository_target_and_path_evidence_agree() {
    let tmp = fixture();
    let mut s = open(tmp.path());
    let all = tool_payload(&s.call("hachi_trace", json!({"contract":"items"})));
    let audit = tool_payload(&s.call("hachi_audit", json!({"scope":"repo"})));
    assert_eq!(all["files"].as_array().unwrap().len(), CASES.len(), "{all}");
    assert_eq!(
        audit["summary"]["by_category"]["structural"], 0,
        "{}",
        audit["findings"]
    );
    for (target, path, _) in CASES {
        let file = all["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == path)
            .unwrap();
        assert_eq!(file["target"], target);
        if target == "python-worker" {
            assert_eq!(file["module"], "catalog");
            assert_eq!(file["layer"], "api");
        }
        let finding = audit["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == path && f["code"] == "missing_comment")
            .unwrap();
        for (scope, mut args) in [
            ("path", json!({"path":path})),
            ("target", json!({"target":target})),
        ] {
            let trace = tool_payload(&s.call("hachi_trace", args.clone()));
            assert_eq!(trace["files"], json!([file]), "{target} {scope}");
            assert_eq!(trace["targets"], json!([target]));
            assert!(!trace["symbols"].as_array().unwrap().is_empty(), "{target}");
            args["scope"] = json!(scope);
            let report = tool_payload(&s.call("hachi_audit", args));
            assert_eq!(report["scope"], scope);
            assert!(
                report["findings"].as_array().unwrap().contains(finding),
                "{target} {report}"
            );
            assert!(
                report["findings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|f| f["category"] == "documentation")
                    .all(|f| f["path"] == path)
            );
        }
    }
    s.finish();
}

#[test]
fn desktop_commands_belong_to_shell_presentation_only() {
    let tmp = fixture();
    let repo = tmp.path();
    let stack = repo.join(".code-generation-config/stack");
    let layout = "desktop/folder-structures/commands/command.toml";
    shipped(&stack, layout);
    let doc = fs::read_to_string(stack.join(layout))
        .unwrap()
        .parse::<toml::Value>()
        .unwrap();
    let folder = format!(
        "desktop/{}",
        doc["paths"]["folder"]
            .as_str()
            .unwrap()
            .trim_end_matches('/')
    );
    let command = format!("{folder}/loans.rs");
    for file in ["domain/src/lib.rs", "presentation/src/ipc/commands.rs"] {
        write_file(
            &repo.join("desktop/crates/shell").join(file),
            source(file).1,
        );
    }
    let mut s = open(repo);
    let trace = tool_payload(&s.call("hachi_trace", json!({"target":"desktop","module":"shell"})));
    assert_eq!(trace["files"].as_array().unwrap().len(), 1, "{trace}");
    assert_eq!(trace["files"][0]["path"], command);
    assert_eq!(trace["files"][0]["layer"], "commands");
    let args = json!({"scope":"target","target":"desktop"});
    let audit = tool_payload(&s.call("hachi_audit", args.clone()));
    assert_eq!(audit["summary"]["by_category"]["structural"], 0, "{audit}");

    let obsolete = "desktop/crates/shell/commands/src";
    fs::create_dir_all(repo.join("desktop/crates/shell/commands")).unwrap();
    fs::rename(repo.join(&folder), repo.join(obsolete)).unwrap();
    let audit = tool_payload(&s.call("hachi_audit", args));
    let findings = audit["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|f| f["code"] == "missing_module" && f["path"] == folder),
        "{audit}"
    );
    let misplaced = format!("{obsolete}/loans.rs");
    assert!(
        findings
            .iter()
            .any(|f| f["code"] == "misplaced_module" && f["path"] == misplaced),
        "{audit}"
    );
    s.finish();
}

#[test]
fn shipped_mobile_scaffolds_round_trip_through_trace_and_audit() {
    let tmp = fixture();
    let repo = tmp.path();
    let app = repo.join(".code-generation-config");
    let stack = app.join("stack");
    let mut product = fs::read_to_string(app.join("product/product.toml")).unwrap();
    product = product.replace(
        "target='swift-sdk'\nlayers=['domain']",
        "target='swift-sdk'\nlayers=['domain','application','infrastructure','api']",
    );
    write_file(&app.join("product/product.toml"), &product);
    for (target, template, category) in [
        (
            "swift-sdk",
            "swift/modules/_template/domain",
            "domain/specifications",
        ),
        (
            "swift-sdk",
            "swift/modules/_template/application",
            "application/dtos",
        ),
        (
            "swift-sdk",
            "swift/modules/_template/infrastructure",
            "infrastructure/adapters",
        ),
        ("swift-sdk", "swift/modules/_template/api", "api/models"),
        (
            "swift-app",
            "swift/features/_template/presentation",
            "presentation/ui_models",
        ),
        (
            "macos-app",
            "swift/features/_template/presentation",
            "presentation/ui_models",
        ),
        (
            "watchos-app",
            "swift/presentation/_template",
            "presentation/viewmodels",
        ),
        (
            "wear-app",
            "kotlin/features/_template/presentation",
            "presentation/screens",
        ),
    ] {
        let file = category.split_once('/').unwrap().1;
        shipped(
            &stack,
            &format!("{target}/folder-structures/{category}.toml"),
        );
        shipped(
            &stack,
            &format!("{target}/code-structures/{template}/{file}.toml"),
        );
    }
    for (target, path, _) in CASES {
        if matches!(
            target,
            "swift-sdk" | "swift-app" | "macos-app" | "watchos-app" | "wear-app"
        ) {
            fs::remove_file(repo.join(path)).unwrap();
        }
    }
    let mut s = open(repo);
    for (target, paths) in [
        (
            "swift-sdk",
            &[
                "ios/swift-sdk/Sources/AcmeSdkCatalogDomain/Specifications/CatalogSpec.swift",
                "ios/swift-sdk/Sources/AcmeSdkCatalogApplication/Dtos/CatalogDto.swift",
                "ios/swift-sdk/Sources/AcmeSdkCatalogInfrastructure/Adapters/CatalogAdapter.swift",
                "ios/swift-sdk/Sources/AcmeSdkCatalogApi/Models/Catalog.swift",
            ][..],
        ),
        (
            "swift-app",
            &["ios/swift-app/Sources/AcmeFeatureCatalog/UiModels/CatalogUiModel.swift"],
        ),
        (
            "macos-app",
            &["macos/macos-app/Sources/AcmeFeatureCatalog/UiModels/CatalogUiModel.swift"],
        ),
        (
            "watchos-app",
            &["ios/watchos-app/Sources/AcmeWatchUI/ViewModels/CatalogViewModel.swift"],
        ),
        (
            "wear-app",
            &[
                "android/wear/feature/catalog/src/main/kotlin/org/example/wear/feature/catalog/presentation/screens/CatalogRoute.kt",
                "android/wear/feature/catalog/src/main/kotlin/org/example/wear/feature/catalog/presentation/screens/CatalogScreen.kt",
            ],
        ),
    ] {
        let args = json!({"target":target,"kind":"module","name":"catalog"});
        let plan = preview(&mut s, repo, "hachi_scaffold", args.clone());
        assert_eq!(plan["next_questions"], json!([]), "{target} {plan}");
        assert_eq!(plan["summary"]["create"], paths.len(), "{target} {plan}");
        let trace =
            tool_payload(&s.call("hachi_trace", json!({"target":target,"module":"catalog"})));
        for path in paths {
            let name = Path::new(path).file_stem().unwrap().to_str().unwrap();
            let file = trace["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["path"] == *path)
                .unwrap_or_else(|| panic!("{path} {trace}"));
            assert_eq!(file["module"], "catalog");
            if target == "watchos-app" {
                assert_eq!(file["layer"], "presentation");
            }
            assert!(
                trace["symbols"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|symbol| symbol["path"] == *path && symbol["name"] == name),
                "{path} {trace}"
            );
        }
        let audit = tool_payload(&s.call("hachi_audit", json!({"scope":"target","target":target})));
        assert_eq!(
            audit["summary"]["by_category"]["structural"], 0,
            "{target} {}",
            audit["findings"]
        );
        if target == "watchos-app" {
            assert_eq!(audit["status"], "clean", "{}", audit["findings"]);
            let wrong = "ios/watchos-app/Sources/AcmeWatchUI/Misplaced/CatalogViewModel.swift";
            write_file(&repo.join(wrong), "final class CatalogViewModel {}\n");
            let invalid =
                tool_payload(&s.call("hachi_audit", json!({"scope":"path","path":wrong})));
            assert!(
                invalid["findings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["code"] == "undeclared_file" && f["path"] == wrong)
            );
            fs::remove_file(repo.join(wrong)).unwrap();
            product.push_str("[[modules]]\ntarget='watchos-app'\nname='catalog-detail'\nlayers=['presentation']\n");
            write_file(&app.join("product/product.toml"), &product);
            preview(
                &mut s,
                repo,
                "hachi_scaffold",
                json!({"target":target,"kind":"module","name":"catalog-detail"}),
            );
            for module in ["catalog", "catalog-detail"] {
                let trace =
                    tool_payload(&s.call("hachi_trace", json!({"target":target,"module":module})));
                assert_eq!(trace["files"].as_array().unwrap().len(), 1, "{trace}");
                assert_eq!(trace["files"][0]["path"] == paths[0], module == "catalog");
            }
        }
        if target == "swift-sdk" {
            let dir = repo.join("ios/swift-sdk/Sources/AcmeSdkCatalogApi");
            let saved = repo.join("saved");
            fs::rename(&dir, &saved).unwrap();
            let incomplete =
                tool_payload(&s.call("hachi_audit", json!({"scope":"target","target":target})));
            assert!(
                incomplete["findings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["code"] == "missing_layer"
                        && f["path"].as_str().unwrap().ends_with("CatalogApi"))
            );
            fs::rename(saved, dir).unwrap();
        }
        write_file(&repo.join(paths[0]), "// Handwritten\n");
        let repeat = preview(&mut s, repo, "hachi_scaffold", args);
        assert_eq!(repeat["summary"]["noop"], paths.len());
        assert_eq!(
            fs::read_to_string(repo.join(paths[0])).unwrap(),
            "// Handwritten\n"
        );
    }
    s.finish();
}

#[test]
fn approved_watch_module_is_clean_with_all_shipped_schemas() {
    let tmp = TempDir::new("watch");
    let repo = tmp.path();
    write_legacy_app(repo, &[]);
    let app = repo.join(".code-generation-config");
    write_file(&app.join("config/project.toml"), "[project]\nname='acme'\n");
    write_file(
        &app.join("config/developer.toml"),
        "[developer]\nname='Dev Example'\n",
    );
    write_file(
        &app.join("product/product.toml"),
        "[targets]\nactive=['_cross_target','watchos-app']\n[[modules]]\ntarget='watchos-app'\nname='catalog'\nlayers=['presentation']\n",
    );
    let mut s = McpSession::spawn(|cmd| {
        cmd.current_dir(repo)
            .env("HACHI_LOCAL_PATH", real_stack_root());
    });
    let target = "watchos-app";
    let plan = tool_payload(&s.call(
        "hachi_scaffold",
        json!({"target":target,"kind":"module","name":"catalog"}),
    ));
    assert_eq!(plan["summary"]["create"], 1);
    assert!(
        plan["operations"][0]["content"]
            .as_str()
            .unwrap()
            .contains("/// Created_by: Dev Example\n")
    );
    let result = tool_payload(&s.call("hachi_apply_plan", json!({"plan":plan,"approve":true})));
    assert_eq!(result["status"], "applied");
    let audit = tool_payload(&s.call("hachi_audit", json!({"scope":"target","target":target})));
    assert_eq!(audit["status"], "clean", "{}", audit["findings"]);
    s.finish();
}

#[test]
fn nested_package_tests_and_graphics_crates_have_module_owners() {
    let tmp = fixture();
    let repo = tmp.path();
    let manifest = repo.join(".code-generation-config/product/product.toml");
    let mut product = fs::read_to_string(&manifest).unwrap();
    product.push_str("[[modules]]\ntarget='graphics'\nname='vulkan'\nlayers=['infrastructure']\n");
    write_file(&manifest, &product);
    let mut s = open(repo);
    for (target, module, layer, path, source) in [
        (
            "python-worker",
            "catalog",
            "api",
            "workers/catalog/tests/api/test_item.py",
            "def test_item():\n    pass\n",
        ),
        (
            "graphics",
            "vulkan",
            "infrastructure",
            "graphics/crates/vulkan/infrastructure/src/vk/device.rs",
            "pub fn draw() {}\n",
        ),
    ] {
        write_file(&repo.join(path), source);
        let trace = tool_payload(&s.call("hachi_trace", json!({"target":target,"module":module})));
        assert!(
            trace["files"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["path"] == path && f["module"] == module && f["layer"] == layer),
            "{trace}"
        );
        let report = tool_payload(&s.call(
            "hachi_audit",
            json!({"scope":"module","target":target,"module":module}),
        ));
        assert_eq!(
            report["summary"]["by_category"]["structural"], 0,
            "{report}"
        );
    }
    s.finish();
}

#[test]
fn documentation_selects_shipped_schemas_by_source_directory_and_language() {
    let tmp = fixture();
    let repo = tmp.path();
    let mut s = McpSession::spawn(|cmd| {
        cmd.current_dir(repo)
            .env("HACHI_LOCAL_PATH", real_stack_root());
    });
    for (target, path, expected) in CASES
        .into_iter()
        .filter(|(t, _, _)| matches!(*t, "swift-app" | "macos-app" | "swift-sdk"))
    {
        let docs = tool_payload(&s.call(
            "hachi_docs",
            json!({"target":target, "paths":[path], "action":"schema"}),
        ));
        let schema = &docs["schemas"][0];
        assert_eq!(
            schema["path"],
            format!("{target}/comment-structures/{expected}.toml")
        );
        if target == "swift-app" {
            for section in ["Source Model", "Field Rules"] {
                assert!(
                    schema["required"]
                        .as_array()
                        .unwrap()
                        .contains(&json!(section))
                );
            }
        }
    }
    let path = "ios/swift-sdk/Sources/AcmeSdkCatalogDomain/Errors/CatalogError.swift";
    write_file(&repo.join(path), "enum CatalogError: Error {}\n");
    let docs = tool_payload(&s.call(
        "hachi_docs",
        json!({"target":"swift-sdk","paths":[path],"action":"schema"}),
    ));
    assert_eq!(
        docs["schemas"][0]["path"],
        "swift-sdk/comment-structures/modules/_template/domain/errors/enum.toml"
    );
    let path = "graphics/shaders/items.toml";
    write_file(&repo.join(path), source(path).1);
    let plan = tool_payload(&s.call(
        "hachi_docs",
        json!({"target":"graphics","paths":[path],"action":"repair-preview"}),
    ));
    assert_eq!(plan["schemas"], json!([]));
    assert!(
        plan["operations"][0]["content"]
            .as_str()
            .unwrap()
            .starts_with("# Purpose:")
    );
    s.finish();
}

#[test]
fn file_header_repairs_preserve_blank_lines_and_are_idempotent() {
    let tmp = fixture();
    let repo = tmp.path();
    shipped(
        &repo.join(".code-generation-config/stack"),
        "kotlin-app/comment-structures/composition_root/file.toml",
    );
    let mut s = open(repo);
    for (target, path, header, body) in [
        (
            "graphics",
            "graphics/shaders/compute/item.wgsl",
            "// Pipeline: Compute(kind)\n",
            "\n@compute @workgroup_size(1)\nfn item() {}\n",
        ),
        (
            "graphics",
            "graphics/shaders/items.toml",
            "# Title: Items\n# Purpose: shader manifest.\n",
            "\n[item]\nlabel='# retained'\n",
        ),
        (
            "graphics",
            "graphics/shaders/empty.toml",
            "#\n",
            "\n[item]\nlabel='test'\n",
        ),
        (
            "graphics",
            "graphics/shaders/blank.toml",
            "",
            "\n[item]\nlabel='test'\n",
        ),
        (
            "kotlin-app",
            "android/feature/catalog/build.gradle.kts",
            "// Role Title: Catalog\n",
            "\nplugins { }\n",
        ),
    ] {
        write_file(&repo.join(path), &format!("{header}{body}"));
        let args = json!({"target":target,"paths":[path],"action":"repair-preview"});
        let plan = preview(&mut s, repo, "hachi_docs", args);
        if header.starts_with("# Title") {
            assert_eq!(plan["summary"]["noop"], 1, "{path}");
        } else {
            assert_eq!(plan["summary"]["update"], 1, "{path}");
        }
        let repaired = fs::read_to_string(repo.join(path)).unwrap();
        assert!(repaired.ends_with(body), "{repaired}");
        assert!(!repaired.starts_with('\n'), "{repaired}");
        if !header.is_empty() && header != "#\n" {
            assert_eq!(repaired.matches(header.trim()).count(), 1, "{repaired}");
        }
    }
    s.finish();
}

#[test]
fn wgsl_trace_skips_nested_block_comments() {
    let tmp = fixture();
    let path = "graphics/shaders/compute/item.wgsl";
    write_file(
        &tmp.path().join(path),
        "/* outer /* inner */ fn ghost() {} */\nfn real() {}\n",
    );
    let mut s = open(tmp.path());
    let trace = tool_payload(&s.call("hachi_trace", json!({"path":path})));
    assert_eq!(trace["symbols"].as_array().unwrap().len(), 1);
    assert_eq!(trace["symbols"][0]["name"], "real");
    assert_eq!(trace["symbols"][0]["line"], 2);
    s.finish();
}

#[test]
fn swift_sdk_module_names_are_matched_in_full() {
    let tmp = fixture();
    let repo = tmp.path();
    let manifest = repo.join(".code-generation-config/product/product.toml");
    let mut product = fs::read_to_string(&manifest).unwrap();
    for component in ["Orders", "BackOrders"] {
        fs::create_dir_all(repo.join(format!(
            "ios/swift-sdk/Sources/AcmeSdk{component}Application"
        )))
        .unwrap();
    }
    for name in ["orders", "back-orders"] {
        product.push_str(&format!(
            "[[modules]]\ntarget='swift-sdk'\nname='{name}'\nlayers=['domain','application','api']\n"
        ));
    }
    write_file(&manifest, &product);
    for name in [
        "AcmeSdkOrdersDomain",
        "AcmeSdkBackOrdersDomain",
        "AcmeSdkBackOrdersApi",
        "OtherSdkOrdersApi",
    ] {
        write_file(
            &repo.join(format!("ios/swift-sdk/Sources/{name}/Item.swift")),
            "struct Item {}\n",
        );
    }
    let mut s = open(repo);
    for (module, count) in [("orders", 1), ("back-orders", 2)] {
        let trace =
            tool_payload(&s.call("hachi_trace", json!({"target":"swift-sdk","module":module})));
        assert_eq!(trace["files"].as_array().unwrap().len(), count, "{trace}");
        assert!(
            trace["files"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["module"] == module)
        );
    }
    for args in [
        json!({"scope":"target","target":"swift-sdk"}),
        json!({"scope":"module","target":"swift-sdk","module":"orders"}),
    ] {
        let report = tool_payload(&s.call("hachi_audit", args));
        assert_eq!(
            report["summary"]["by_category"]["structural"], 1,
            "{report}"
        );
        assert!(
            report["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "missing_layer"
                    && f["path"] == "ios/swift-sdk/Sources/AcmeSdkOrdersApi")
        );
    }
    s.finish();
}

#[test]
fn swift_skeletons_select_the_primary_declaration_through_modifiers_and_generics() {
    let tmp = fixture();
    let repo = tmp.path();
    let stack = repo.join(".code-generation-config/stack");
    let mut s = open(repo);
    for (target, path, expected) in [
        (
            "swift-app",
            "swift/features/_template/presentation/dependencies.toml",
            "public struct LoansDependencies",
        ),
        (
            "watchos-app",
            "swift/presentation/_template/screens.toml",
            "public struct RenewalsRoute",
        ),
        (
            "macos-app",
            "swift/features/_template/presentation/ui_text.toml",
            "public enum UiText",
        ),
        (
            "swift-app",
            "swift/core/_template/designsystem/components.toml",
            "public struct AcmeButton",
        ),
    ] {
        shipped(&stack, &format!("{target}/code-structures/{path}"));
        let args = json!({"target":target,"template_path":path,"mode":"skeleton","output_path":"Item.swift",
            "substitutions":{"Feature":"Loans","Screen":"Renewals","Project":"Acme"}});
        let plan = tool_payload(&s.call("hachi_render_artifact", args));
        assert_eq!(
            plan["operations"][0]["content"],
            format!("{expected} {{}}\n"),
            "{path}"
        );
        assert_eq!(plan["next_questions"], json!([]));
    }
    for access in [
        "public",
        "internal",
        "package",
        "private",
        "fileprivate",
        "open",
    ] {
        let kind = if access == "open" { "class" } else { "struct" };
        let template = format!(
            "[metadata]\nswift_type='{kind}'\n[template]\naccess='{access}'\nname_pattern='Item'\nbody='''{access} {kind} ItemDetail {{}}\n{access} {kind} Item<T> {{ let value: T }}\n'''\n"
        );
        write_file(
            &stack.join("swift-app/code-structures/swift/item.toml"),
            &template,
        );
        let plan = tool_payload(&s.call("hachi_render_artifact", json!({"target":"swift-app","template_path":"swift/item.toml","output_path":"Item.swift","mode":"skeleton"})));
        assert_eq!(
            plan["operations"][0]["content"],
            format!("{access} {kind} Item {{}}\n")
        );
    }
    s.finish();
}

// Use the shipped application and templates. The compact parity fixture only
// copies the registry and a few schemas and cannot exercise module generation.
fn runtime_example() -> (TempDir, McpSession) {
    let tmp = TempDir::new("runtime-example");
    copy_dir_recursive(
        &real_stack_root().join("examples/library-runtime"),
        &tmp.path().join(".hachi"),
    );
    let session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path())
            .env("HACHI_LOCAL_PATH", real_stack_root());
    });
    (tmp, session)
}

#[test]
fn runtime_module_previews_use_real_layers_and_respect_artifact_consumers() {
    let (tmp, mut session) = runtime_example();
    let repo = tmp.path();
    for (target, root) in [
        ("rust-runtime", "runtime"),
        ("wasm-runtime", "wasm"),
        ("typescript-sdk", "ts-sdk"),
    ] {
        let plan = preview(
            &mut session,
            repo,
            "hachi_scaffold",
            json!({"target":target,"kind":"module","name":"holdings"}),
        );
        assert_eq!(plan["next_questions"], json!([]));
        let paths: BTreeSet<_> = plan["operations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| op["path"].as_str().unwrap())
            .collect();
        assert!(!paths.is_empty());
        assert!(paths.iter().all(|p| p.starts_with(&format!("{root}/"))));
        if target == "typescript-sdk" {
            assert!(paths.iter().all(|p| p.ends_with(".ts")));
            for (category, suffix) in [
                ("domain/models", "model"),
                ("application/orchestration", "use_case"),
                ("infrastructure/adapters", "adapter"),
                ("api/surfaces", "surface"),
            ] {
                let dir = repo.join("ts-sdk/src/modules/holdings").join(category);
                let stem = format!("holdings_{suffix}");
                assert!(
                    fs::read_to_string(dir.join(format!("{stem}.ts")))
                        .unwrap()
                        .contains("Holdings")
                );
                assert_eq!(
                    fs::read_to_string(dir.join("index.ts")).unwrap(),
                    format!("export * from \"./{stem}.js\";\n")
                );
            }
        } else {
            let workspace = fs::read_to_string(repo.join(root).join("Cargo.toml"))
                .unwrap()
                .parse::<toml::Value>()
                .unwrap();
            for (layer, category) in [
                ("domain", "models"),
                ("application", "orchestration"),
                ("infrastructure", "adapters"),
                ("presentation", "exports"),
            ] {
                let member = format!("crates/holdings/{layer}");
                assert!(
                    workspace["workspace"]["members"]
                        .as_array()
                        .unwrap()
                        .contains(&toml::Value::String(member.clone()))
                );
                let src = repo.join(root).join(member).join("src");
                assert_eq!(
                    fs::read_to_string(src.join("lib.rs")).unwrap(),
                    format!("pub mod {category};\n")
                );
                let file = fs::read_to_string(src.join(category).join("holdings.rs")).unwrap();
                assert!(file.contains("Holdings"));
                syn::parse_file(&file).unwrap();
            }
        }
    }
    let args = json!({"target":"_cross_target","kind":"repo","name":"samplelib"});
    let paths = |session: &mut McpSession| {
        let plan = tool_payload(&session.call("hachi_scaffold", args.clone()));
        assert_eq!(plan["next_questions"], json!([]));
        plan["operations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| op["path"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert!(
        paths(&mut session)
            .iter()
            .any(|p| p == "contracts/Cargo.toml")
    );
    write_file(
        &repo.join(".hachi/contracts.toml"),
        "schema_version=1\nmode='artifact'\n",
    );
    let independent = paths(&mut session);
    assert!(independent.iter().any(|p| p == "wasm/Cargo.toml"));
    assert!(!independent.iter().any(|p| p.starts_with("contracts/")));
    let descriptor = repo.join(".hachi/contracts.toml");
    let lock = repo.join("contracts.lock.json");
    fs::remove_file(&descriptor).unwrap();
    write_file(&lock, "{}");
    assert!(
        !paths(&mut session)
            .iter()
            .any(|p| p.starts_with("contracts/"))
    );
    for declared in ["mode='workspace'", ""] {
        write_file(&descriptor, &format!("schema_version=1\n{declared}"));
        let response = session.call("hachi_scaffold", args.clone());
        assert_eq!(response["result"]["isError"], true);
        assert!(
            tool_text(&response).contains("workspace mode conflicts"),
            "{response}"
        );
    }
    fs::remove_file(&lock).unwrap();
    assert!(
        paths(&mut session)
            .iter()
            .any(|p| p == "contracts/Cargo.toml")
    );
    for invalid in ["'unknown'", "42"] {
        write_file(&descriptor, &format!("schema_version=1\nmode={invalid}"));
        let response = session.call("hachi_scaffold", args.clone());
        assert_eq!(response["result"]["isError"], true);
        assert!(
            tool_text(&response).contains("unknown contracts mode"),
            "{response}"
        );
    }
    session.finish();
}

#[test]
fn runtime_templates_render_their_literal_code() {
    let (_tmp, mut session) = runtime_example();
    let root = real_stack_root();
    for (target, dir, expected) in [
        ("rust-runtime", "runtime", 16),
        ("typescript-sdk", "ts-sdk", 17),
        ("wasm-runtime", "wasm", 14),
    ] {
        let mut count = 0;
        let mut pending = vec![root.join(target).join("code-structures")];
        while let Some(parent) = pending.pop() {
            for entry in fs::read_dir(parent).unwrap() {
                let file = entry.unwrap().path();
                if file.is_dir() {
                    pending.push(file);
                    continue;
                }
                if file.extension().is_none_or(|ext| ext != "toml") {
                    continue;
                }
                let path = file.strip_prefix(&root).unwrap();
                let ext = if path.starts_with(format!("{target}/code-structures/typescript")) {
                    "ts"
                } else {
                    "rs"
                };
                let doc = fs::read_to_string(&file)
                    .unwrap()
                    .parse::<toml::Value>()
                    .unwrap();
                let args = json!({
                    "target": target,
                    "template_path": path,
                    "mode": "skeleton",
                    "output_path": format!("{dir}/src/preview.{ext}"),
                });
                let plan = tool_payload(&session.call("hachi_render_artifact", args));
                assert_eq!(plan["next_questions"], json!([]), "{path:?}");
                assert_eq!(
                    plan["operations"][0]["content"],
                    doc["template"]["code"].as_str().unwrap(),
                    "{path:?}"
                );
                count += 1;
            }
        }
        assert_eq!(count, expected);
    }
    session.finish();
}

#[test]
fn goose_sidecars_are_separate_explicit_artifacts() {
    let tmp = fixture();
    let stack = tmp.path().join(".code-generation-config/stack");
    let cases = [
        ("goose-backend", "main", "main"),
        ("goose-runtime", "main", "main"),
        ("goose-sdk", "composition", "sdk"),
    ];
    for (target, template, _) in cases {
        shipped(
            &stack,
            &format!("{target}/code-structures/goose/composition_root/{template}.toml"),
        );
    }
    shipped(
        &stack,
        "goose-runtime/code-structures/goose/composition_root/wiring.toml",
    );
    let mut session = open(tmp.path());
    for (target, template, stem) in cases {
        let path = format!("goose/composition_root/{template}.toml");
        let args = |name: &str| {
            json!({
                "target": target, "template_path": path, "mode": "complete",
                "output_path": format!("{target}/{name}"),
                "substitutions": {"module":"books","c_prefix":"demo"}
            })
        };
        let plan =
            tool_payload(&session.call("hachi_render_artifact", args(&format!("{stem}.build"))));
        let doc = fs::read_to_string(stack.join(format!("{target}/code-structures/{path}")))
            .unwrap()
            .parse::<toml::Value>()
            .unwrap();
        assert_eq!(plan["operations"].as_array().unwrap().len(), 1);
        assert_eq!(
            plan["operations"][0]["content"],
            doc["build_sidecar"]["content"].as_str().unwrap()
        );
        assert_eq!(plan["next_questions"], json!([]));
        let source =
            tool_payload(&session.call("hachi_render_artifact", args(&format!("{stem}.goose"))));
        assert_eq!(source["operations"].as_array().unwrap().len(), 1);
        let content = source["operations"][0]["content"].as_str().unwrap();
        assert!(content.contains("import ") && !content.contains("c_sources"));
        let wrong = session.call("hachi_render_artifact", args("other.build"));
        assert_eq!(wrong["result"]["isError"], true, "{wrong}");
    }
    let missing = session.call(
        "hachi_render_artifact",
        json!({
            "target":"goose-runtime","template_path":"goose/composition_root/wiring.toml",
            "mode":"complete", "output_path":"goose-runtime/wiring.build"
        }),
    );
    assert_eq!(missing["result"]["isError"], true, "{missing}");
    session.finish();
}

#[test]
fn goose_declaration_docs_preserve_the_module_header() {
    let schema = "goose-backend/comment-structures/composition_root/function.toml";
    let tmp = schema_repo("goose-backend", schema);
    let repo = tmp.path();
    let path = "goose-backend/main.goose";
    let header = "/*\n# Catalog\n\n## Purpose\nKeep catalog operations separate.\n*/\n\n";
    let first = "fn item() -> i32 { return 0; }\n";
    let second = "fn count(id: i32) -> i32 { return id; }\n";
    let summary = "// Purpose: Count the catalog items.\n";
    write_file(
        &repo.join(path),
        &format!("{header}{first}{summary}{second}"),
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(repo);
    });
    let mut args = json!({"target":"goose-backend","paths":[path],"action":"repair-preview"});
    let plan = preview(&mut session, repo, "hachi_docs", args.clone());
    assert_eq!(plan["schemas"][0]["path"], schema);
    let output = fs::read_to_string(repo.join(path)).unwrap();
    assert!(
        output.starts_with(&format!("{header}// Purpose:")),
        "{output}"
    );
    assert!(output.contains(&format!("{first}{summary}")), "{output}");
    assert!(output.ends_with(second), "{output}");
    assert_eq!(output.matches("// Purpose:").count(), 2, "{output}");
    args["action"] = json!("audit");
    let report = tool_payload(&session.call("hachi_docs", args));
    assert_eq!(report["coverage"]["documented"], 2);
    assert_eq!(report["coverage"]["matched"], 2);
    session.finish();
}
