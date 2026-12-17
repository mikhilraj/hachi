use super::*;
use std::collections::BTreeSet;

// Each path exercises the shipped registry, including the nested web and Android roots.
const CASES: [(&str, &str, &str); 16] = [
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
        "graphics",
        "graphics/shaders/compute/item.wgsl",
        "shaders/wgsl-module",
    ),
    (
        "swift-sdk",
        "ios/swift-sdk/Sources/AcmeSdkCatalogDomain/Specifications/ItemSpec.swift",
        "composition_root/struct",
    ),
    (
        "swift-app",
        "ios/swift-app/Sources/AcmeFeatureCatalog/UiModels/ItemUiModel.swift",
        "extensions/struct",
    ),
    (
        "browser-extension",
        "web/extensions/browser-extension/src/popup/item.ts",
        "popup/function",
    ),
    (
        "desktop",
        "desktop/crates/shell/domain/src/item.rs",
        "modules/_template/core/callbacks/function",
    ),
    (
        "macos-app",
        "macos/macos-app/Sources/AcmeFeatureCatalog/UiModels/ItemUiModel.swift",
        "composition_root/struct",
    ),
    (
        "watchos-app",
        "ios/watchos-app/Sources/AcmeWatchUI/Models/Item.swift",
        "relay/struct",
    ),
    (
        "wear-app",
        "android/wear/feature/catalog/src/main/kotlin/org/example/Item.kt",
        "composition_root/class",
    ),
];

fn source(path: &str) -> (&'static str, &'static str) {
    match path.rsplit_once('.').unwrap().1 {
        "rs" => ("rust", "pub fn item() {}\n"),
        "kt" => ("kotlin", "class Item\n"),
        "swift" => ("swift", "package struct Item {}\n"),
        "ts" => ("typescript", "export function item() {}\n"),
        "h" | "cpp" => ("c", "int item(void);\n"),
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
            "rust-backend" | "rust-sdk" | "kotlin-sdk" | "swift-sdk" | "desktop" => "domain",
            "swift-app" | "macos-app" | "wear-app" | "kotlin-app" => "presentation",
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
            product.push_str(&format!(
                "[[modules]]\nname='{module}'\ntarget='{target}'\nlayers=['{layer}']\n"
            ));
        }
        let (lang, text) = source(path);
        write_file(&repo.join(path), text);
        let comment = if lang == "python" { "#" } else { "//" };
        let mut template = String::from("[template]\n");
        for mode in ["skeleton", "stub", "complete"] {
            template.push_str(&format!("{mode}='''{comment} {mode} {{Name}}\n{text}'''\n"));
        }
        write_file(
            &app.join(format!(
                "product/overrides/{target}/code-structures/item.toml"
            )),
            &template,
        );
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
            "react-web"
        ])
    );
    for root in [
        "contracts/",
        "backend/",
        "sdk/",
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
        let kind = if target == "watchos-app" {
            "artifact"
        } else {
            "module"
        };
        let args = json!({"target":target,"kind":kind,"name":"catalog"});
        let plan = preview(&mut s, repo, "hachi_scaffold", args.clone());
        assert_eq!(plan["next_questions"], json!([]), "{target} {plan}");
        assert_eq!(plan["summary"]["create"], paths.len(), "{target} {plan}");
        let trace = tool_payload(&s.call("hachi_trace", json!({"target":target})));
        for path in paths {
            let name = Path::new(path).file_stem().unwrap().to_str().unwrap();
            let file = trace["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["path"] == *path)
                .unwrap_or_else(|| panic!("{path} {trace}"));
            if target != "watchos-app" {
                assert_eq!(file["module"], "catalog");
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
