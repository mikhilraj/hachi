use super::*;
use shared_serialization_infrastructure::toml;

fn contract(id: &str) -> String {
    format!("id='{id}'\ndomain='Loans'\nowner='rust-backend'\nconsumers=['_cross_target']\n")
}

fn has_issue(items: &Value, code: &str) -> bool {
    items
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["code"] == code || entry["kind"] == code)
}

#[test]
fn selectors_resolve_by_identity_and_preserve_array_comments() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product/contracts");
    write_file(
        &tmp.path().join(".code-generation-config/stack/stack.toml"),
        "[targets.rust-backend]\nproduces=['routes']",
    );
    let primary = dir.join("a.toml");
    let other = dir.join("routes.toml");
    write_file(
        &primary,
        &(contract("routes") + "producers = [] # keep this note\n"),
    );
    write_file(&other, &contract("other"));
    for name in ["billing", "books"] {
        write_file(&dir.join(format!("{name}/items.toml")), &contract(name));
    }
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    for (selector, expected) in [
        ("routes", "a.toml"),
        ("routes.toml", "routes.toml"),
        ("billing/items.toml", "billing/items.toml"),
        ("product/contracts/books/items.toml", "books/items.toml"),
    ] {
        let args = json!({"contract":selector});
        let resolution = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        assert_eq!(resolution["conflicts"], json!([]));
        assert_eq!(resolution["contracts"].as_array().unwrap().len(), 1);
        assert_eq!(
            resolution["contracts"][0]["path"],
            format!("product/contracts/{expected}")
        );
        assert_eq!(
            resolution["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["source"] == "stack.toml"),
            selector == "routes"
        );
        let plan = preview(&mut session, tmp.path(), "hachi_finalize_product", args);
        assert_eq!(plan["operations"].as_array().unwrap().len(), 1);
        assert_eq!(
            plan["operations"][0]["path"],
            format!(".code-generation-config/product/contracts/{expected}")
        );
        if selector == "routes" {
            assert_eq!(fs::read_to_string(&other).unwrap(), contract("other"));
            assert!(
                fs::read_to_string(&primary)
                    .unwrap()
                    .contains("producers = [\"rust-backend\"] # keep this note")
            );
        }
    }
    for selector in ["items", "items.toml"] {
        let args = json!({"contract":selector});
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        assert_eq!(report["contracts"], json!([]));
        assert!(has_issue(&report["conflicts"], "ambiguous_contract"));
        let plan = tool_payload(&session.call("hachi_finalize_product", args));
        assert_eq!(plan["operations"], json!([]));
        assert!(has_issue(&plan["next_questions"], "ambiguous_contract"));
    }
    write_file(
        &other,
        "[contract]\ndomain='Loans'\nowner='rust-backend'\nconsumers=['_cross_target']\n",
    );
    let plan =
        tool_payload(&session.call("hachi_finalize_product", json!({"contract":"routes.toml"})));
    assert_eq!(plan["operations"], json!([]));
    assert!(has_issue(&plan["next_questions"], "duplicate_contract"));
    session.finish();
}

#[test]
fn malformed_bindings_retain_valid_siblings_and_report_locations() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config");
    write_file(
        &cfg.join("product/product.toml"),
        "[targets]\nactive=['rust-backend']\n[targets.rust-backend]\nproduces=['routes', 42]\n",
    );
    write_file(
        &cfg.join("product/contracts/routes.toml"),
        "id='routes'\ndomain='Loans'\nbindings=[42, {target='_cross_target', role='consumer'}, {target=99}, {bad=42}]\n",
    );
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let report = tool_payload(&session.call("hachi_resolve_contract", json!({})));
    assert_eq!(report["producers"], json!(["rust-backend"]));
    assert_eq!(report["consumers"], json!(["_cross_target"]));
    assert!(
        report["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["target"] == "rust-backend" && b["provenance"] == "Unresolved")
    );
    let plan = tool_payload(&session.call("hachi_finalize_product", json!({})));
    assert_eq!(plan["operations"], json!([]));
    for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
        for key in [
            "produces[1]",
            "bindings[0]",
            "bindings[2]",
            "bindings[3].bad",
        ] {
            assert!(diagnostics.to_string().contains(key), "{diagnostics}");
        }
    }
    session.finish();
}

#[test]
fn stack_declarations_participate_in_live_verification_and_target_filtering() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config");
    let stack = cfg.join("stack/stack.toml");
    write_file(
        &cfg.join("product/contracts/routes.toml"),
        &contract("routes"),
    );
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    for (path, text) in [
        (
            stack.clone(),
            "[targets.rust-backend]\nproduces=['missing']",
        ),
        (
            stack.clone(),
            "[targets._cross_target]\nconsumes=['missing']",
        ),
        (
            cfg.join("stack.toml"),
            "[contracts.missing]\nconsumers=['_cross_target']",
        ),
    ] {
        write_file(&path, text);
        let report = tool_payload(&session.call("hachi_resolve_contract", json!({})));
        assert!(has_issue(&report["conflicts"], "missing_contract"));
        let filtered =
            tool_payload(&session.call("hachi_resolve_contract", json!({"target":"rust-backend"})));
        assert_eq!(
            has_issue(&filtered["conflicts"], "missing_contract"),
            text.contains("rust-backend")
        );
        if !text.contains("rust-backend") {
            assert_eq!(filtered["conflicts"], json!([]));
            assert!(
                filtered["bindings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|b| b["provenance"] != "Unresolved")
            );
        }
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"contracts","scope":"repository"}),
            json!({"domain":"Loans"}),
        );
        assert_eq!(result["error_code"], "VERIFICATION_FAILED", "{result}");
        fs::remove_file(path).unwrap();
    }
    write_file(&stack, "[targets.rust-backend]\nproduces=[");
    let result = verify_workflow(
        &mut session,
        tmp.path(),
        json!({"workflow":"contracts","scope":"repository"}),
        json!({"domain":"Loans"}),
    );
    assert_eq!(result["error_code"], "VERIFICATION_FAILED", "{result}");
    assert_eq!(
        session.call("hachi_resolve_contract", json!({}))["result"]["isError"],
        true
    );
    write_file(&stack, "[targets.rust-backend]\nproduces=['routes']");
    let result = verify_workflow(
        &mut session,
        tmp.path(),
        json!({"workflow":"contracts","scope":"repository"}),
        json!({"domain":"Loans"}),
    );
    assert_eq!(result["status"], "complete", "{result}");
    session.finish();
}

#[test]
fn required_domain_and_feature_answers_distinguish_absent_owners() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config/product");
    let routes = cfg.join("contracts/routes.toml");
    let features = cfg.join("features/feature-scope.toml");
    let args = json!({"feature":"LF-02"});
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    for (domain, name, expected) in [
        (
            "[fill] choose domain",
            "Borrow",
            "product/contracts/routes.toml",
        ),
        ("[FILL]", "Borrow", "product/contracts/routes.toml"),
        (
            "Loans",
            "Borrow [ FiLL ] name",
            "product/features/feature-scope.toml",
        ),
        ("Loans", "Borrow", ""),
    ] {
        write_file(&routes, &contract("routes").replace("Loans", domain));
        write_file(
            &features,
            &format!(
                "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\nname='{name}'\nowners={{backend='none'}}\n"
            ),
        );
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args.clone()));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert_eq!(
                diagnostics.as_array().unwrap().len(),
                usize::from(!expected.is_empty()),
                "{diagnostics}"
            );
            if !expected.is_empty() {
                assert!(has_issue(diagnostics, "missing_domain"));
                assert_eq!(diagnostics[0]["source"], expected);
            }
        }
    }
    write_file(
        &cfg.join("product.toml"),
        "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nfeatures=['LF-02']\n",
    );
    let report = tool_payload(&session.call("hachi_resolve_contract", args));
    assert!(has_issue(&report["conflicts"], "missing_binding"));
    write_file(
        &routes,
        &(contract("routes") + "feature='[ Fill ] feature ID'\n"),
    );
    let plan = tool_payload(&session.call("hachi_finalize_product", json!({})));
    assert!(has_issue(&plan["next_questions"], "feature_scope"));
    session.finish();
}

#[test]
fn malformed_declaration_tables_block_completion() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config");
    write_file(
        &cfg.join("product/contracts/routes.toml"),
        &contract("routes"),
    );
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    for (text, location) in [
        (
            "[[targets.rust-backend]]\nproduces=['missing']",
            "targets.rust-backend",
        ),
        (
            "[[contracts.routes]]\nproducer='missing'",
            "contracts.routes",
        ),
        ("targets.rust-backend = false", "targets.rust-backend"),
        ("contracts.routes = ['bad']", "contracts.routes"),
        ("contracts = 3", "contracts"),
        ("targets = 'bad'", "targets"),
    ] {
        write_file(&cfg.join("stack/stack.toml"), text);
        let resolution = tool_payload(&session.call("hachi_resolve_contract", json!({})));
        let plan = tool_payload(&session.call("hachi_finalize_product", json!({})));
        for diagnostics in [&resolution["conflicts"], &plan["next_questions"]] {
            assert!(has_issue(diagnostics, "invalid_binding"), "{diagnostics}");
            assert!(diagnostics.to_string().contains(location), "{diagnostics}");
        }
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"contracts","scope":"repository"}),
            json!({"domain":"Loans"}),
        );
        assert_eq!(
            result["error_code"], "VERIFICATION_FAILED",
            "{text} {result}"
        );
    }
    session.finish();
}

#[test]
fn feature_markers_are_scoped_to_the_selected_row_and_include_comments() {
    let tmp = workflow_repo();
    let product = tmp.path().join(".code-generation-config/product");
    write_file(&product.join("contracts/routes.toml"), &contract("routes"));
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let args = json!({"feature":"LF-02"});
    for (field, answer, pending) in [
        ("feature_flag", "'[fill] choose value'", true),
        ("phase", "1 # [ FiLl ] choose phase", true),
        ("channel", "'web' # [fill]", true),
        ("enabled", "true # [FILL]", true),
        ("approval_kinds", "[] # [fill]", true),
        ("task_kind", "['one', '[fill] choose another']", true),
        ("task_kind", "[\n 'one', # [fill]\n 'two',\n]", true),
        ("phase", "1 # [filled] agreed", false),
    ] {
        write_file(
            &product.join("features/feature-scope.toml"),
            &format!(
                "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-01'\nphase=1 # [fill]\n[[features]]\nid='LF-02'\nname='Borrow'\n{field}={answer}\n[[features]]\nid='LF-03'\nchannel='[fill]'\n"
            ),
        );
        let resolution = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args.clone()));
        for diagnostics in [&resolution["conflicts"], &plan["next_questions"]] {
            assert_eq!(
                diagnostics.as_array().unwrap().len(),
                usize::from(pending),
                "{field} {diagnostics}"
            );
            if pending {
                assert!(has_issue(diagnostics, "feature_scope"));
                assert!(diagnostics.to_string().contains(field), "{diagnostics}");
            }
        }
    }
    write_file(
        &product.join("features/feature-scope.toml"),
        "[phases]\nphase_1=['LF-02']\n[[features]] # [fill] choose scope\nid='LF-02'\nname='Borrow'\n[features.owners]\nbackend='none' # [fill] choose owner\n",
    );
    let plan = tool_payload(&session.call("hachi_finalize_product", args));
    assert_eq!(plan["next_questions"].as_array().unwrap().len(), 2);
    session.finish();
}

#[test]
fn malformed_product_containers_block_contract_completion() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product/contracts");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    write_file(&dir.join("books.toml"), &contract("books"));
    for invalid in [
        "[[contract]]\nproducer='missing'",
        "[[metadata]]\nproducer='missing'",
        "contract = false",
        "metadata = 'invalid'",
        "[[targets]]\ntarget='rust-backend'",
        "[[bindings]]\ntarget='rust-backend'",
        "bindings = 3",
        "metadata.targets = false",
        "contract.bindings = 'rust-backend'",
    ] {
        write_file(&dir.join("routes.toml"), &(contract("routes") + invalid));
        let args = json!({"contract":"routes"});
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert!(
                has_issue(diagnostics, "invalid_binding"),
                "{invalid} {diagnostics}"
            );
        }
        assert_eq!(plan["operations"], json!([]), "{invalid}");
        let other =
            tool_payload(&session.call("hachi_resolve_contract", json!({"contract":"books"})));
        assert_eq!(other["conflicts"], json!([]));
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"contracts","scope":"repository"}),
            json!({"domain":"Loans"}),
        );
        assert_eq!(
            result["error_code"], "VERIFICATION_FAILED",
            "{invalid} {result}"
        );
    }
    write_file(
        &dir.join("routes.toml"),
        &(contract("routes")
            + "targets=['rust-backend']\nbindings=[{target='_cross_target',role='consumer'}]"),
    );
    let report = tool_payload(&session.call("hachi_resolve_contract", json!({})));
    assert_eq!(report["conflicts"], json!([]));
    session.finish();
}

#[test]
fn inline_feature_comments_belong_to_the_selected_row_and_contract_answers_keep_comments() {
    let tmp = workflow_repo();
    let product = tmp.path().join(".code-generation-config/product");
    let routes = product.join("contracts/routes.toml");
    let features = product.join("features/feature-scope.toml");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let args = json!({"feature":"LF-02"});
    write_file(&routes, &contract("routes"));
    for (suffix, expected) in [
        (", # [fill] choose phase\n {id='LF-03'},", true),
        (", # [ FILL ] choose phase", true),
        (" # [fill] choose phase", true),
        (", {id='LF-03'}, # [fill]", false),
        (", # [filled] decided", false),
    ] {
        write_file(
            &features,
            &format!(
                "features = [\n {{id='LF-01'}}, # [fill]\n {{id='LF-02',name='Borrow',phase=1}}{suffix}\n]\n[phases]\nphase_1=['LF-02']\n"
            ),
        );
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args.clone()));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert_eq!(
                has_issue(diagnostics, "feature_scope"),
                expected,
                "{suffix} {diagnostics}"
            );
        }
    }
    for (prefix, key) in [
        ("", "domain"),
        ("[contract]\n", "domain"),
        ("", "owner"),
        ("", "consumers"),
    ] {
        let text = contract("routes")
            .lines()
            .map(|line| {
                if line.starts_with(key) {
                    format!("{line} # [FiLL] choose {key}\n")
                } else {
                    format!("{line}\n")
                }
            })
            .collect::<String>();
        write_file(&routes, &format!("{prefix}{text}"));
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args.clone()));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert!(
                diagnostics.to_string().contains(key),
                "{text} {diagnostics}"
            );
        }
    }
    session.finish();
}

#[test]
fn canonical_feature_owner_must_be_unique_and_active() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let lock = repo.join("product/features/feature-scope.toml");
    let manifest = repo.join("product/product.toml");
    let features = fs::read_to_string(&lock).unwrap();
    let product = fs::read_to_string(&manifest).unwrap();
    let mut session = McpSession::spawn(|c| {
        c.current_dir(&repo);
    });
    let args = json!({"feature":"LF-02"});
    for (scope, modules, expected) in [
        (
            features.replace(
                "backend = \"dueback\",",
                "backend = \"dueback\", rust_backend = \"holdings\",",
            ),
            product.clone(),
            "conflicting_owners",
        ),
        (
            features.clone(),
            product.replace(
                "name = \"dueback\"\ntarget = \"rust-backend\"\nphase = 1",
                "name = \"dueback\"\ntarget = \"rust-backend\"\nphase = 2",
            ),
            "missing_binding",
        ),
        (
            features.replace(
                "phase_2_backend_modules = []",
                "phase_2_backend_modules = ['dueback']",
            ),
            product.clone(),
            "missing_binding",
        ),
    ] {
        write_file(&lock, &scope);
        write_file(&manifest, &modules);
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args.clone()));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert!(has_issue(diagnostics, expected), "{diagnostics}");
            assert!(diagnostics.to_string().contains("rust-backend"));
        }
        assert!(
            !report["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["target"] == "rust-backend" && b["module"].is_string())
        );
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"kind":"artifact", "name":"Borrow","target":"rust-backend","feature":"LF-02"}),
        ));
        assert_eq!(plan["operations"], json!([]));
        assert_eq!(plan["next_questions"][0]["kind"], "missing_owner");
    }
    session.finish();
}

#[test]
fn tagged_bindings_reject_extra_keys_and_unrecognized_roles() {
    let tmp = workflow_repo();
    let routes = tmp
        .path()
        .join(".code-generation-config/product/contracts/routes.toml");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    for invalid in [
        "[targets]\ntarget='rust-backend'\nrole='producer'\nmissing='consumer'",
        "targets=[{target='rust-backend',role='producerr'}]",
        "bindings={rust-backend='producerr'}",
        "bindings={rust-backend={role='producerr'}}",
    ] {
        write_file(&routes, &(contract("routes") + invalid));
        let report = tool_payload(&session.call("hachi_resolve_contract", json!({})));
        let plan = tool_payload(&session.call("hachi_finalize_product", json!({})));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert!(
                has_issue(diagnostics, "invalid_binding"),
                "{invalid} {diagnostics}"
            );
        }
        assert_eq!(plan["operations"], json!([]), "{invalid}");
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"contracts","scope":"repository"}),
            json!({"domain":"Loans"}),
        );
        assert_eq!(
            result["error_code"], "VERIFICATION_FAILED",
            "{invalid} {result}"
        );
    }
    for valid in [
        "[targets]\ntarget='rust-backend'\nrole='producer'",
        "targets=[{target='rust-backend'}]",
        "bindings={rust-backend='produces',_cross_target={role='consumes'}}",
    ] {
        write_file(&routes, &(contract("routes") + valid));
        let report = tool_payload(&session.call("hachi_resolve_contract", json!({})));
        assert_eq!(report["conflicts"], json!([]), "{valid}");
    }
    session.finish();
}

#[test]
fn phase_markers_follow_the_selected_feature_in_the_array() {
    let tmp = workflow_repo();
    let product = tmp.path().join(".code-generation-config/product");
    write_file(&product.join("contracts/routes.toml"), &contract("routes"));
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let args = json!({"feature":"LF-02"});
    for (values, pending) in [
        ("'LF-01',\n 'LF-02', # [fill] choose phase\n 'LF-03',", true),
        ("'LF-01',\n 'LF-02' # [ FiLL ]", true),
        ("'LF-01', # [fill]\n 'LF-02',\n 'LF-03', # [fill]", false),
    ] {
        write_file(
            &product.join("features/feature-scope.toml"),
            &format!(
                "[phases]\nphase_1=[\n {values}\n]\n[[features]]\nid='LF-01'\n[[features]]\nid='LF-03'\n[[features]]\nid='LF-02'\nname='Borrow'\n"
            ),
        );
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args.clone()));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert_eq!(
                has_issue(diagnostics, "feature_scope"),
                pending,
                "{values} {diagnostics}"
            );
        }
    }
    session.finish();
}

#[test]
fn contract_header_and_inline_table_markers_trigger_questions() {
    let tmp = workflow_repo();
    let routes = tmp
        .path()
        .join(".code-generation-config/product/contracts/routes.toml");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    for text in [
        format!("[contract] # [fill] choose scope\n{}", contract("routes")),
        "contract={id='routes',domain='Loans',owner='rust-backend',consumers=['_cross_target']} # [fill] choose domain".to_owned(),
    ] {
        write_file(&routes, &text);
        let report = tool_payload(&session.call("hachi_resolve_contract", json!({})));
        let plan = tool_payload(&session.call("hachi_finalize_product", json!({})));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert!(has_issue(diagnostics, "incomplete_contract"), "{text} {diagnostics}");
        }
    }
    session.finish();
}

#[test]
fn android_owner_must_be_active_generated_and_in_settings() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let modules = repo.join("product/contracts/kotlin-app-modules.toml");
    let original = fs::read_to_string(&modules).unwrap();
    let mut session = McpSession::spawn(|c| {
        c.current_dir(&repo);
    });
    let args = json!({"feature":"LF-02"});
    for (setting, disabled) in [
        ("phase = 1", "phase = 2"),
        ("generated = true", "generated = false"),
        (
            "included_in_settings = true",
            "included_in_settings = false",
        ),
    ] {
        write_file(&modules, &original.replace(setting, disabled));
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args.clone()));
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert!(
                has_issue(diagnostics, "missing_binding"),
                "{disabled} {diagnostics}"
            );
            assert!(diagnostics.to_string().contains("kotlin-app"));
        }
        assert!(
            !report["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["target"] == "kotlin-app" && b["module"] == "shelving")
        );
    }
    session.finish();
}

#[test]
fn target_filter_scopes_invalid_binding_diagnostics_to_matching_contracts() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let dir = repo.join("product/contracts");
    write_file(&dir.join("loans.toml"), &contract("loans"));
    write_file(
        &dir.join("reader.toml"),
        &(contract("reader").replace("rust-backend", "kotlin-sdk") + "targets = false\n"),
    );
    let mut session = McpSession::spawn(|c| {
        c.current_dir(&repo);
    });
    for (target, invalid) in [("rust-backend", false), ("kotlin-sdk", true)] {
        let args = json!({"target":target});
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args));
        assert_eq!(
            report["contracts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == "reader"),
            invalid
        );
        for diagnostics in [&report["conflicts"], &plan["next_questions"]] {
            assert_eq!(
                has_issue(diagnostics, "invalid_binding"),
                invalid,
                "{target} {diagnostics}"
            );
        }
    }
    session.finish();
}

#[test]
fn malformed_contract_fields_block_verification_and_preview() {
    let tmp = workflow_repo();
    let path = tmp
        .path()
        .join(".code-generation-config/product/contracts/routes.toml");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for (field, value, issue) in [
        ("id", "false", "invalid_contract"),
        ("id", "''", "invalid_contract"),
        ("domain", "{}", "missing_domain"),
        ("domain", "false", "missing_domain"),
        ("feature", "42", "feature_scope"),
        ("features", "['LF-01', 42]", "feature_scope"),
    ] {
        let mut source = contract("routes")
            .lines()
            .filter(|line| !line.starts_with(field))
            .collect::<Vec<_>>()
            .join("\n");
        source.push_str(&format!("\n{field}={value}\n"));
        write_file(&path, &source);
        let args = json!({"contract":"routes"});
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args));
        assert!(has_issue(&report["conflicts"], issue), "{source} {report}");
        assert!(has_issue(&plan["next_questions"], issue));
        assert_eq!(plan["operations"], json!([]));
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"contracts","scope":"repository"}),
            json!({"domain":"Loans"}),
        );
        assert_eq!(
            result["error_code"], "VERIFICATION_FAILED",
            "{source} {result}"
        );
    }
    session.finish();
}

#[test]
fn phase_container_markers_block_resolution_and_finalization() {
    let tmp = workflow_repo();
    let product = tmp.path().join(".code-generation-config/product");
    write_file(&product.join("contracts/routes.toml"), &contract("routes"));
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for header in [
        "[phases] # [fill] choose phases\nphase_1 = [",
        "[phases]\nphase_1 = [ # [fill] choose phase",
    ] {
        write_file(
            &product.join("features/feature-scope.toml"),
            &format!("{header}\n 'LF-01', 'LF-02',\n]\n[[features]]\nid='LF-02'\nname='Borrow'\n"),
        );
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report = tool_payload(&session.call(tool, json!({"feature":"LF-02"})));
            assert!(
                has_issue(&report[key], "feature_scope"),
                "{header} {report}"
            );
        }
    }
    session.finish();
}

#[test]
fn android_ownership_requires_feature_membership() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let modules = repo.join("product/contracts/kotlin-app-modules.toml");
    write_file(
        &modules,
        &fs::read_to_string(&modules)
            .unwrap()
            .replace("LF-02", "LF-020"),
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (tool, key) in [
        ("hachi_resolve_contract", "conflicts"),
        ("hachi_finalize_product", "next_questions"),
    ] {
        let report = tool_payload(&session.call(tool, json!({"feature":"LF-02"})));
        assert!(has_issue(&report[key], "missing_binding"));
    }
    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"feature":"LF-02","name":"Borrow","kind":"artifact","target":"kotlin-app"}),
    ));
    assert_eq!(plan["operations"], json!([]));
    assert!(has_issue(&plan["next_questions"], "missing_binding"));
    session.finish();
}

#[test]
fn pending_contract_values_cannot_be_verified_or_finalized() {
    let tmp = workflow_repo();
    let path = tmp
        .path()
        .join(".code-generation-config/product/contracts/routes.toml");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    let marker = "confirm";
    for source in [
        contract("[fill]"),
        contract("routes") + "terms=[\"\\u005bconfirm]\"]\n",
        contract("routes") + "terms=[{choice=\"\\u005bfill]\"}]\n",
        contract("routes") + "producer='_cross_target'\n",
        contract("routes") + "feature='LF-02 '\n",
        contract("routes").replace("'routes'", "'routes' # [fill]"),
        contract("routes").replace("'Loans'", &format!("'Loans' # [{marker}]")),
        contract("routes") + "feature='LF-02' # [fill]\n",
        format!(
            "feature='LF-02' # [{marker}]\n[contract]\n{}",
            contract("routes")
        ),
        format!(
            "[contract]\n{}features=[\n'LF-02', # [fill]\n]",
            contract("routes")
        ),
        contract("routes") + "feature='[fill]'\n",
        format!("feature='[fill]'\n[contract]\n{}", contract("routes")),
        format!(
            "[contract]\n{}features=['LF-02', '[ FiLL ]']",
            contract("routes")
        ),
    ] {
        write_file(&path, &source);
        let args = json!({"contract":"routes"});
        let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
        let plan = tool_payload(&session.call("hachi_finalize_product", args));
        assert_ne!(report["conflicts"], json!([]), "{source}");
        assert_ne!(plan["next_questions"], json!([]), "{source}");
        assert_eq!(plan["operations"], json!([]), "{source}");
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"contracts","scope":"repository"}),
            json!({"domain":"Loans"}),
        );
        assert_eq!(
            result["error_code"], "VERIFICATION_FAILED",
            "{source} {result}"
        );
    }
    session.finish();
}

#[test]
fn only_nested_feature_selects_a_nested_contract() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for nested in ["", "feature='LF-02'\n"] {
        write_file(
            &dir.join("contracts/routes.toml"),
            &format!(
                "feature='LF-03'\n[contract]\n{nested}{}",
                contract("routes")
            ),
        );
        for feature in ["LF-02", "LF-03"] {
            let report =
                tool_payload(&session.call("hachi_resolve_contract", json!({"feature":feature})));
            assert_eq!(
                report["contracts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|c| c["id"] == "routes"),
                !nested.is_empty() && feature == "LF-02",
                "{nested} {feature}"
            );
        }
    }
    session.finish();
}

#[test]
fn malformed_phase_lists_and_module_phases_block_generation() {
    let tmp = workflow_repo();
    let product = tmp.path().join(".code-generation-config/product");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    for (phases, phase) in [
        ("phase_1 = '[fill] decide active'", "1"),
        ("phase_2 = 'LF-02'", "1"),
        ("split = [true]", "1"),
        ("phase_1 = ['LF-02']", "false"),
        ("phase_1 = ['LF-02']", "1 # [fill]"),
        ("phase_2 = []", "1"),
        ("phase_1 = ['LF-02']\nphase_2 = ['LF-02 ']", "1"),
        ("phase_1 = ['LF-02']\nsplit = ['LF-99']", "1"),
    ] {
        write_file(
            &product.join("features/feature-scope.toml"),
            &format!(
                "[phases]\n{phases}\n[[features]]\nid='LF-02'\nname='Borrow'\nowners={{backend='loans'}}"
            ),
        );
        write_file(
            &product.join("product.toml"),
            &format!(
                "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nfeatures=['LF-02']\nphase={phase}"
            ),
        );
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report = tool_payload(&session.call(tool, json!({"feature":"LF-02"})));
            assert!(
                has_issue(&report[key], "feature_scope"),
                "{tool} {}",
                report[key]
            );
        }
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"kind":"artifact","name":"Borrow","feature":"LF-02","target":"rust-backend"}),
        ));
        assert_eq!(plan["operations"], json!([]));
        assert!(has_issue(&plan["next_questions"], "feature_scope"));
    }
    session.finish();
}

#[test]
fn unfiltered_generation_validates_feature_rows_and_module_membership() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for (phase, membership) in [
        ("1 # [fill]", "['LF-02']"),
        ("'1'", "['LF-02']"),
        ("2", "'LF-02'"),
        ("2", "[false]"),
        ("2", "[]"),
        ("2", "['LF-02', false]"),
    ] {
        let phases = if phase == "2" {
            "phase_1=[]\nphase_2=['LF-02']"
        } else {
            "phase_1=['LF-02']"
        };
        write_file(
            &repo.join("product/features/feature-scope.toml"),
            &format!("[phases]\n{phases}\n[[features]]\nid='LF-02'\nname='Borrow'\nphase={phase}"),
        );
        write_file(
            &repo.join("product/product.toml"),
            &format!(
                "[targets]\nactive=['rust-backend']\n[[modules]]\nname='dueback'\ntarget='rust-backend'\nphase=1\nfeatures={membership}\nlayers=['domain']"
            ),
        );
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let result = tool_payload(&session.call(tool, json!({})));
            assert!(
                has_issue(&result[key], "feature_scope"),
                "{phase} {membership} {tool}"
            );
        }
        for kind in ["target", "repo", "artifact"] {
            let plan = tool_payload(&session.call(
                "hachi_scaffold",
                json!({"kind":kind,"name":"Borrow","target":"rust-backend"}),
            ));
            assert!(
                has_issue(&plan["next_questions"], "feature_scope"),
                "{phase} {membership} {kind}"
            );
            assert_eq!(plan["operations"], json!([]));
        }
    }
    session.finish();
}

#[test]
fn external_binding_decisions_block_preview_and_verification() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product");
    write_file(
        &dir.join("contracts/routes.toml"),
        "id='routes'\ndomain='Loans'\nconsumers=['_cross_target']",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    let marker = "confirm";
    for declaration in [
        format!("[contracts.routes]\nproducer='rust-backend' # [{marker}]"),
        "[contracts.routes] # [fill]\nowner='rust-backend'".to_owned(),
        format!("[targets.rust-backend]\nproduces=['routes'] # [{marker}]"),
        format!("[targets.rust-backend]\nproduces=[ # [{marker}]\n'routes']"),
        format!("[targets.rust-backend]\nproduces=[\n'routes', # [{marker}]\n]"),
    ] {
        write_file(
            &dir.join("product.toml"),
            &format!("[targets]\nactive=['rust-backend']\n{declaration}\n"),
        );
        let report =
            tool_payload(&session.call("hachi_resolve_contract", json!({"contract":"routes"})));
        assert!(
            has_issue(&report["conflicts"], "invalid_binding"),
            "{declaration}"
        );
        let plan = tool_payload(&session.call("hachi_finalize_product", json!({})));
        assert_eq!(plan["operations"], json!([]));
        assert!(has_issue(&plan["next_questions"], "invalid_binding"));
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"contracts","scope":"repository"}),
            json!({"domain":"Loans"}),
        );
        assert_eq!(result["error_code"], "VERIFICATION_FAILED", "{declaration}");
    }
    session.finish();
}

#[test]
fn padded_selectors_are_diagnosed_even_in_filtered_results() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    write_file(
        &dir.join("features/feature-scope.toml"),
        "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\nname='Borrow'",
    );
    for field in ["feature='LF-02 '", "feature_ids=[' LF-02']"] {
        write_file(
            &dir.join("contracts/routes.toml"),
            &(contract("routes") + field),
        );
        for args in [json!({}), json!({"feature":"LF-02"})] {
            let report = tool_payload(&session.call("hachi_resolve_contract", args));
            assert_eq!(report["contracts"][0]["id"], "routes");
            assert!(has_issue(&report["conflicts"], "feature_scope"));
        }
    }
    session.finish();
}

#[test]
fn module_and_feature_decisions_reach_all_planners() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let product = repo.join("product/product.toml");
    let features = repo.join("product/features/feature-scope.toml");
    let manifest = fs::read_to_string(&product).unwrap();
    let lock = fs::read_to_string(&features).unwrap();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let marker = "confirm";
    for (file, original, field) in [
        (&product, &manifest, "name = \"dueback\""),
        (&product, &manifest, "target = \"rust-backend\""),
        (&product, &manifest, "features = [\"LF-02\", \"LF-03\"]"),
        (&product, &manifest, "features = [\"LF-02\","),
        (&features, &lock, "id = \"LF-02\""),
        (&features, &lock, "name = \"Borrow and return\""),
        (&features, &lock, "phase_2_backend_modules = []"),
    ] {
        let answer = if field.starts_with("phase_2") {
            format!("phase_2_backend_modules = [\n'dueback', # [{marker}]\n]")
        } else {
            format!("{field} # [{marker}]\n")
        };
        write_file(file, &original.replacen(field, &answer, 1));
        let args = json!({"feature":"LF-02"});
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report = tool_payload(&session.call(tool, args.clone()));
            assert!(
                has_issue(&report[key], "feature_scope"),
                "{field} {}",
                report[key]
            );
        }
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"feature":"LF-02","kind":"artifact","target":"rust-backend","name":"Borrow"}),
        ));
        assert_eq!(plan["operations"], json!([]), "{field}");
        assert!(
            has_issue(&plan["next_questions"], "feature_scope"),
            "{field}"
        );
        write_file(file, original);
    }
    session.finish();
}

#[test]
fn whole_product_checks_every_feature_without_merging_owners() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product");
    write_file(&dir.join("contracts/routes.toml"), &contract("routes"));
    write_file(
        &dir.join("product.toml"),
        "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nfeatures=['LF-02']\nlayers=['domain']",
    );
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(tmp.path());
    });
    let marker = "confirm";
    let channel = format!("name='Borrow'\nchannel='[{marker}]'");
    for (answer, expected) in [
        ("name='Borrow'\nowners={backend='loans'}", ""),
        ("name='Borrow' # [fill]", "feature_scope"),
        (&channel, "feature_scope"),
        (
            "name='Borrow'\n[[features]]\nid='LF-02'\nname='Duplicate'",
            "feature_scope",
        ),
        ("name='Borrow'\nowners={backend='ghost'}", "missing_binding"),
    ] {
        write_file(
            &dir.join("features/feature-scope.toml"),
            &format!(
                "[phases]\nphase_1=['LF-01','LF-02']\n[[features]]\nid='LF-01'\nname='Search'\n[[features]]\nid='LF-02'\n{answer}"
            ),
        );
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report = tool_payload(&session.call(tool, json!({})));
            if expected.is_empty() {
                assert_eq!(report[key], json!([]));
            } else {
                assert!(
                    has_issue(&report[key], expected),
                    "{answer} {}",
                    report[key]
                );
            }
        }
    }
    session.finish();
}

#[test]
fn standalone_binding_comments_block_resolution_and_verification() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config");
    write_file(
        &cfg.join("product/contracts/routes.toml"),
        "id='routes'\ndomain='Loans'\nconsumers=['_cross_target']\n",
    );
    let marker = "confirm";
    write_file(
        &cfg.join("product/product.toml"),
        &format!(
            "[targets]\nactive=['rust-backend']\n[targets.rust-backend]\nproduces = [\n  # [{marker}] contract owner\n  'routes',\n]\n"
        ),
    );
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let report =
        tool_payload(&session.call("hachi_resolve_contract", json!({"contract":"routes"})));
    assert!(
        has_issue(&report["conflicts"], "invalid_binding"),
        "{report}"
    );
    let plan = tool_payload(&session.call("hachi_finalize_product", json!({})));
    assert_eq!(plan["operations"], json!([]));
    assert!(has_issue(&plan["next_questions"], "invalid_binding"));
    let result = verify_workflow(
        &mut session,
        tmp.path(),
        json!({"workflow":"contracts","scope":"repository"}),
        json!({"domain":"Loans"}),
    );
    assert_eq!(result["error_code"], "VERIFICATION_FAILED", "{result}");
    session.finish();
}

#[test]
fn unknown_module_feature_memberships_are_rejected_in_whole_product_checks() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config");
    write_file(
        &cfg.join("product/contracts/routes.toml"),
        "id='routes'\ndomain='Loans'\nowner='rust-backend'\nconsumers=['_cross_target']\n",
    );
    let features = cfg.join("product/features/feature-scope.toml");
    let product = cfg.join("product/product.toml");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    for membership in [
        "['LF-02','LF-20']",
        "['LF-02','TODO']",
        "['LF-02','?']",
        "['LF-99']",
    ] {
        write_file(
            &features,
            "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\nname='Borrow'\nowners={backend='loans'}\n",
        );
        write_file(
            &product,
            &format!(
                "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nphase=1\nfeatures={membership}\nlayers=['domain']\n"
            ),
        );
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report = tool_payload(&session.call(tool, json!({})));
            assert!(
                has_issue(&report[key], "feature_scope"),
                "{membership} {tool} {report}"
            );
            if membership == "['LF-99']" {
                assert!(
                    has_issue(&report[key], "missing_owner"),
                    "{membership} {tool} {report}"
                );
            }
        }
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"kind":"repo","target":"rust-backend","name":"Borrow"}),
        ));
        assert!(
            has_issue(&plan["next_questions"], "feature_scope"),
            "{plan}"
        );
        assert_eq!(plan["operations"], json!([]));
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"kind":"artifact","target":"rust-backend","name":"Borrow","feature":"LF-02"}),
        ));
        assert!(
            !plan["next_questions"].as_array().unwrap().is_empty(),
            "{plan}"
        );
        assert_eq!(plan["operations"], json!([]));
    }
    // Selecting the undefined feature directly reports the same scope and owner gaps.
    write_file(
        &product,
        "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nphase=1\nfeatures=['LF-99']\nlayers=['domain']\n",
    );
    let report = tool_payload(&session.call("hachi_resolve_contract", json!({"feature":"LF-99"})));
    assert!(has_issue(&report["conflicts"], "feature_scope"));
    assert!(has_issue(&report["conflicts"], "missing_owner"));
    let plan = tool_payload(&session.call("hachi_finalize_product", json!({"feature":"LF-99"})));
    assert!(!plan["next_questions"].as_array().unwrap().is_empty());
    session.finish();
}

#[test]
fn combined_feature_and_target_queries_do_not_leak_other_targets() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(&repo);
    });
    let args = json!({"feature":"LF-02","target":"rust-backend"});
    let report = tool_payload(&session.call("hachi_resolve_contract", args.clone()));
    assert_eq!(report["conflicts"], json!([]), "{report}");
    let owners: Vec<_> = report["owners"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(owners.contains(&"rust-backend"), "{report}");
    for other in ["kotlin-app", "kotlin-sdk", "rust-sdk"] {
        assert!(!owners.contains(&other), "{report}");
    }
    for binding in report["bindings"].as_array().unwrap() {
        if binding["module"].is_string() {
            assert_eq!(binding["target"], "rust-backend", "{binding}");
        }
    }
    let plan = tool_payload(&session.call("hachi_finalize_product", args));
    assert_eq!(plan["next_questions"], json!([]), "{plan}");
    session.finish();
}

#[test]
fn malformed_module_rows_are_surfaced_and_plural_owners_are_not_duplicated() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config");
    let product = cfg.join("product/product.toml");
    let base =
        "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\n";
    write_file(
        &product,
        &format!(
            "{base}[[modules]]\nname='broken'\ntarget=42\nphase=1\nfeatures=['LF-02']\nlayers=['domain']\n"
        ),
    );
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let report = tool_payload(&session.call("hachi_resolve_contract", json!({})));
    assert!(has_issue(&report["conflicts"], "feature_scope"), "{report}");
    assert!(!report["warnings"].as_array().unwrap().is_empty());
    let plan = tool_payload(&session.call("hachi_finalize_product", json!({})));
    assert!(
        has_issue(&plan["next_questions"], "feature_scope"),
        "{plan}"
    );
    let scaffold = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"kind":"artifact","name":"Borrow","target":"rust-backend","feature":"LF-02"}),
    ));
    assert!(
        has_issue(&scaffold["next_questions"], "feature_scope"),
        "{scaffold}"
    );
    let result = verify_workflow(
        &mut session,
        tmp.path(),
        json!({"scope":"module","target":"rust-backend","module":"loans","workflow":"scaffold"}),
        json!({"layout":"stub"}),
    );
    assert_eq!(result["status"], "failed", "{result}");
    assert!(
        result["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["id"] == "architecture" && o["status"] == "failed"),
        "{result}"
    );
    write_file(&product, base);
    write_file(
        &cfg.join("product/contracts/dup-owners.toml"),
        "id='dup-owners'\ndomain='Loans'\nowners=['rust-backend']\n",
    );
    let plan =
        tool_payload(&session.call("hachi_finalize_product", json!({"contract":"dup-owners"})));
    let content = plan["operations"][0]["content"].as_str().unwrap();
    assert!(
        !content
            .lines()
            .any(|line| line.trim_start().starts_with("owner =")
                || line.trim_start().starts_with("owner=")),
        "{content}"
    );
    assert!(content.contains("owners=['rust-backend']"), "{content}");
    assert!(
        content.contains("producers = [\"rust-backend\"]"),
        "{content}"
    );
    let repeat = preview(
        &mut session,
        tmp.path(),
        "hachi_finalize_product",
        json!({"contract":"dup-owners"}),
    );
    assert_eq!(
        repeat["operations"][0]["content"].as_str().unwrap(),
        content
    );
    session.finish();
}

#[test]
fn inline_list_and_layers_decisions_block_every_planner() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config");
    let product = cfg.join("product/product.toml");
    let features = cfg.join("product/features/feature-scope.toml");
    write_file(
        &cfg.join("product/contracts/routes.toml"),
        "id='routes'\ndomain='Loans'\nowner='rust-backend'\nconsumers=['_cross_target']\n",
    );
    let base_product = "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nphase=1\nfeatures=['LF-02']\nlayers=['domain']\n";
    let lock = "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\nname='Borrow'\nowners={backend='loans'}\n";
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let marker = "confirm";
    for (product_text, lock_text, label) in [
        (
            base_product.to_owned(),
            format!(
                "features=[{{id='LF-02',name='Borrow',phase=1,owners={{backend='loans'}}}}] # [{marker}]\n[phases]\nphase_1=['LF-02']\n"
            ),
            "inline feature list",
        ),
        (
            format!(
                "modules=[{{name='loans',target='rust-backend',phase=1,features=['LF-02'],layers=['domain']}}] # [{marker}]\n[targets]\nactive=['rust-backend']\n"
            ),
            lock.to_owned(),
            "inline module list",
        ),
        (
            base_product.replace(
                "layers=['domain']",
                &format!("layers=['domain'] # [{marker}]"),
            ),
            lock.to_owned(),
            "layers marker",
        ),
        (
            base_product.replace(
                "layers=['domain']",
                "layers=['domain','presentation','[fill]']",
            ),
            lock.to_owned(),
            "layers fill",
        ),
    ] {
        write_file(&product, &product_text);
        write_file(&features, &lock_text);
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            for args in [json!({}), json!({"feature":"LF-02"})] {
                let report = tool_payload(&session.call(tool, args));
                assert!(
                    has_issue(&report[key], "feature_scope"),
                    "{label} {tool} {report}"
                );
            }
        }
        let response = session.call(
            "hachi_scaffold",
            json!({"kind":"artifact","name":"Borrow","feature":"LF-02","target":"rust-backend"}),
        );
        assert_ne!(response["result"]["isError"], true, "{label} {response}");
        let plan = tool_payload(&response);
        assert_eq!(plan["operations"], json!([]), "{label} {plan}");
        assert!(
            has_issue(&plan["next_questions"], "feature_scope"),
            "{label} {plan}"
        );
    }
    session.finish();
}

#[test]
fn pending_empty_bindings_block_contract_workflows() {
    let tmp = workflow_repo();
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let marker = "confirm";
    for list in [
        &format!("produces=[] # [{marker}]"),
        "consumes=[\n # [fill]\n]",
        "produces=[# [fill]\n]",
    ] {
        write_file(
            &tmp.path()
                .join(".code-generation-config/product/product.toml"),
            &format!("[targets]\nactive=['rust-backend']\n[targets.rust-backend]\n{list}\n"),
        );
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report = tool_payload(&session.call(tool, json!({"target":"rust-backend"})));
            assert!(
                has_issue(&report[key], "invalid_binding"),
                "{list} {report}"
            );
        }
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"contracts","scope":"repository"}),
            json!({"domain":"Loans"}),
        );
        assert_eq!(result["status"], "failed", "{list} {result}");
    }
    session.finish();
}

#[test]
fn rust_sdk_export_decisions_match_the_presentation_layer() {
    let tmp = workflow_repo();
    let repo = tmp.path();
    let config = repo.join(".code-generation-config");
    let manifest = config.join("product/product.toml");
    write_file(
        &config.join("stack/_cross_target/folder-structures/repo.toml"),
        "[targets.rust-sdk]\nstatus='active'\n[targets.rust-backend]\nstatus='active'\n",
    );
    write_file(
        &config.join("product/features/feature-scope.toml"),
        "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\nname='Borrow'\nowners={rust_sdk='loans'}\n",
    );
    let valid = "[targets]\nactive=['rust-sdk']\n[[modules]]\nname='loans'\ntarget='rust-sdk'\nphase=1\nfeatures=['LF-02']\nlayers=['domain','application','presentation']\nexports = true\n";
    let mut session = McpSession::spawn(|c| {
        c.current_dir(repo);
    });
    for (product, blocked) in [
        (valid.replace("exports = true", "exports = false"), true),
        (valid.replace(",'presentation'", ""), true),
        (valid.replace("true", "'true'"), true),
        (valid.replace("true", "true # [fill]"), true),
        (valid.replace("exports = true", ""), true),
        (
            valid
                .replace(",'presentation'", "")
                .replace("true", "false"),
            false,
        ),
        (valid.to_string(), false),
    ] {
        write_file(&manifest, &product);
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report =
                tool_payload(&session.call(tool, json!({"target":"rust-sdk","feature":"LF-02"})));
            assert_eq!(
                has_issue(&report[key], "feature_scope"),
                blocked,
                "{product} {report}"
            );
        }
        let workflow = verify_workflow(
            &mut session,
            repo,
            json!({"workflow":"scaffold","scope":"target","target":"rust-sdk"}),
            json!({"layout":"stub"}),
        );
        assert_eq!(
            workflow["status"],
            if blocked { "failed" } else { "complete" },
            "{product} {workflow}"
        );
    }
    session.finish();
}

#[test]
fn invalid_module_answers_block_planning_and_verification() {
    let tmp = workflow_repo();
    let cfg = tmp.path().join(".code-generation-config");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    write_file(
        &cfg.join("product/features/feature-scope.toml"),
        "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\nname='Borrow'\nowners={backend='loans'}\n",
    );
    let base = "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nfeatures=['LF-02']\nlayers=['domain']\n";
    let marker = "confirm";
    for product in [
        "name=42",
        "",
        "name=''",
        "name='?'",
        "name='TODO'",
        "name='TBD'",
        "name=' loans'",
        "name='due back'",
        "name='../x'",
        "name='a/b'",
    ]
    .map(|answer| base.replace("name='loans'", answer))
    .into_iter()
    .chain([
        base.replace("layers=['domain']", ""),
        format!("{base}[[modules]]\nname='loans'\ntarget='rust-backend'\nfeatures=['LF-01']\nlayers=['domain']\n"),
        format!("{base}{}", &base[base.find("[[modules]]").unwrap()..]),
    ])
    .chain(
        ["[]", "['domain','domain']", "['domain','bogus']"]
            .map(|answer| base.replace("['domain']", answer)),
    )
    .chain(
        ["[]", "'LF-02'", "[123]", "['LF-02','LF-55']"]
            .map(|answer| base.replace("['LF-02']", answer)),
    )
    .chain([format!(
        "modules=[] # [{marker}]\n[targets]\nactive=['rust-backend']\n"
    )]) {
        write_file(&cfg.join("product/product.toml"), &product);
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report = tool_payload(
                &session.call(tool, json!({"feature":"LF-02","target":"rust-backend"})),
            );
            assert!(
                has_issue(&report[key], "feature_scope"),
                "{product} {report}"
            );
        }
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"kind":"artifact","name":"Borrow","target":"rust-backend","feature":"LF-02"}),
        ));
        assert!(
            has_issue(&plan["next_questions"], "feature_scope"),
            "{product} {plan}"
        );
        assert_eq!(plan["operations"], json!([]));
        let result = verify_workflow(
            &mut session,
            tmp.path(),
            json!({"workflow":"scaffold","scope":"repository"}),
            json!({"layout":"stub"}),
        );
        assert_eq!(result["status"], "failed", "{product} {result}");
    }
    session.finish();
}

#[test]
fn deferred_owners_and_other_targets_do_not_block_active_modules() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let product = repo.join("product/product.toml");
    let features = repo.join("product/features/feature-scope.toml");
    let original = fs::read_to_string(&product).unwrap();
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    write_file(
        &features,
        &(fs::read_to_string(&features)
            .unwrap()
            .replace("phase_2 = []", "phase_2 = ['LF-04']")
            + "\n[[features]]\nid='LF-04'\nname='Renew'\nphase=2\nowners={backend='renewals'}\n"),
    );
    write_file(
        &product,
        &format!(
            "{original}\n[[modules]]\nname='renewals'\ntarget='rust-backend'\nphase=2\nfeatures=['LF-04']\nlayers=['domain']\n"
        ),
    );
    for (tool, key) in [
        ("hachi_resolve_contract", "conflicts"),
        ("hachi_finalize_product", "next_questions"),
    ] {
        assert_eq!(tool_payload(&session.call(tool, json!({})))[key], json!([]));
    }
    let marker = "confirm";
    for changed in [
        format!("{} # [{marker}]\n", original.trim_end()),
        original.replace(
            "features = [\"LF-01\", \"LF-02\", \"LF-03\"]",
            "features = ['LF-02','LF-55']",
        ),
    ] {
        write_file(&product, &changed);
        let report = tool_payload(&session.call(
            "hachi_resolve_contract",
            json!({"feature":"LF-02","target":"rust-backend"}),
        ));
        assert_eq!(report["conflicts"], json!([]));
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"kind":"artifact","name":"Borrow","target":"rust-backend","feature":"LF-02"}),
        ));
        assert_eq!(plan["summary"]["create"], 6, "{}", plan["next_questions"]);
    }
    session.finish();
}

#[test]
fn developer_identity_changes_invalidate_workflow_tokens() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    let start = budgeted(&session.call(
        "hachi_workflow_start",
        json!({"workflow":"scaffold","scope":"repository","repo_dir":repo}),
    ));
    write_file(
        &repo.join("config/developer.toml"),
        "[developer]\nteam='Another Team'\n",
    );
    let status = workflow_event(&mut session, &start["token"], "status");
    assert_eq!(status["error_code"], "STALE_CONTRACT", "{status}");
    session.finish();
}

#[test]
fn product_decisions_block_planning_and_both_workflows() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let product = "[targets]\nactive=['rust-backend']\n[[modules]]\nname='loans'\ntarget='rust-backend'\nphase=1\nfeatures=['LF-02']\nlayers=['domain']\n[[modules]]\nname='renewals'\ntarget='rust-backend'\nphase=2\nfeatures=['LF-04']\nlayers=['domain']\n";
    let features = "[phases]\nphase_1=['LF-02']\nphase_2=['LF-04']\n[[features]]\nid='LF-02'\nname='Borrow'\nowners={backend='loans'}\n[[features]]\nid='LF-04'\nname='Renew'\nphase=2\nowners={backend='renewals'}\n";
    write_file(&dir.join("contracts/routes.toml"), &contract("routes"));
    let marker = "confirm";
    for (manifest, scope) in [
        (
            product.replace("active=[", "active=[false,"),
            features.to_owned(),
        ),
        (
            product.to_owned(),
            features.replace("phase_1=['LF-02']", "phase_1='LF-02'"),
        ),
        (
            product.to_owned(),
            features.replace("phase_2=['LF-04']", "phase_2=['LF-99']"),
        ),
        (
            product.to_owned(),
            features.replace("name='Borrow'", "name='Borrow'\nphase=3"),
        ),
        (
            product.to_owned(),
            features.replace("[[features]]", &format!("[[features]] # [{marker}]")),
        ),
        (
            product.to_owned(),
            features.replace("backend='loans'}", "backend='loans'} # [fill]"),
        ),
        (
            product.to_owned(),
            format!("{features}[[features]]\nid='LF-02'\nname='Duplicate'\n"),
        ),
        (
            product.replace(
                "active=['rust-backend']",
                &format!("active=['rust-backend'] # [{marker}]"),
            ),
            features.to_owned(),
        ),
        (
            product.replace(
                "active=['rust-backend']",
                "active=['rust-backend'] # [fill]",
            ),
            features.to_owned(),
        ),
        (
            product.to_owned(),
            features.replace(
                "phase_1=['LF-02']",
                &format!("phase_1=['LF-02'] # [{marker}]"),
            ),
        ),
        (
            product.replace("features=['LF-02']", "features=['LF-02','LF-04']"),
            features.to_owned(),
        ),
    ] {
        write_file(&dir.join("product.toml"), &manifest);
        write_file(&dir.join("features/feature-scope.toml"), &scope);
        for (tool, key) in [
            ("hachi_resolve_contract", "conflicts"),
            ("hachi_finalize_product", "next_questions"),
        ] {
            let report = tool_payload(&session.call(tool, json!({})));
            assert!(has_issue(&report[key], "feature_scope"), "{report}");
        }
        let plan = tool_payload(&session.call(
            "hachi_scaffold",
            json!({"target":"rust-backend","kind":"artifact","name":"Borrow","feature":"LF-02"}),
        ));
        assert_eq!(plan["operations"], json!([]));
        assert!(has_issue(&plan["next_questions"], "feature_scope"));
        for (workflow, answer) in [
            ("contracts", json!({"domain":"Loans"})),
            ("scaffold", json!({"layout":"stub"})),
        ] {
            let result = verify_workflow(
                &mut session,
                tmp.path(),
                json!({"workflow":workflow,"scope":"repository"}),
                answer,
            );
            assert_eq!(result["status"], "failed", "{result}");
        }
    }
    session.finish();
}

#[test]
fn workflows_distinguish_phase_prose_from_unanswered_feature_fields() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product");
    write_file(&dir.join("contracts/routes.toml"), &contract("routes"));
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    let marker = "confirm";
    for (fields, status) in [
        ("id='LF-02'\nname='Borrow'", "complete"),
        ("id='LF-02'\nname='[fill]'", "failed"),
        ("id='LF-02'", "failed"),
        (
            "id='LF-02'\nname='Borrow'\n[[features]]\nid='TODO'\nname='Other'",
            "failed",
        ),
    ] {
        write_file(
            &dir.join("features/feature-scope.toml"),
            &format!(
                "[phases]\n# The owner will [{marker}] and [fill] this in later.\nphase_1=['LF-02']\n[[features]]\n{fields}\n"
            ),
        );
        for (workflow, answer) in [
            ("contracts", json!({"domain":"Loans"})),
            ("scaffold", json!({"layout":"stub"})),
        ] {
            let result = verify_workflow(
                &mut session,
                tmp.path(),
                json!({"workflow":workflow,"scope":"repository"}),
                answer,
            );
            assert_eq!(result["status"], status, "{fields} {result}");
        }
    }
    session.finish();
}

#[test]
fn kotlin_package_names_block_planning_before_generation() {
    let tmp = library_repo();
    let repo = tmp.path().join("examples/library");
    let mut session = McpSession::spawn(|cmd| {
        cmd.current_dir(&repo);
    });
    for file in [
        "product/product.toml",
        "product/features/feature-scope.toml",
    ] {
        let path = repo.join(file);
        write_file(
            &path,
            &fs::read_to_string(&path)
                .unwrap()
                .replace("colophon", "loan-ui"),
        );
    }
    for (tool, key) in [
        ("hachi_resolve_contract", "conflicts"),
        ("hachi_finalize_product", "next_questions"),
    ] {
        let result =
            tool_payload(&session.call(tool, json!({"feature":"LF-02","target":"kotlin-sdk"})));
        assert!(has_issue(&result[key], "feature_scope"), "{result}");
    }
    for (workflow, answer) in [
        ("contracts", json!({"domain":"Loans"})),
        ("scaffold", json!({"layout":"stub"})),
    ] {
        let result = verify_workflow(
            &mut session,
            &repo,
            json!({"workflow":workflow,"scope":"repository"}),
            answer,
        );
        assert_eq!(result["status"], "failed", "{result}");
    }
    let plan = tool_payload(&session.call(
        "hachi_scaffold",
        json!({"kind":"target","name":"Borrow","target":"kotlin-sdk"}),
    ));
    assert!(has_issue(&plan["next_questions"], "feature_scope"));
    assert_eq!(plan["operations"], json!([]));
    session.finish();
}

#[test]
fn contract_selectors_and_root_fields_survive_finalization() {
    let tmp = workflow_repo();
    let dir = tmp.path().join(".code-generation-config/product");
    let mut session = McpSession::spawn(|c| {
        c.current_dir(tmp.path());
    });
    write_file(
        &dir.join("features/feature-scope.toml"),
        "[phases]\nphase_1=['LF-02']\n[[features]]\nid='LF-02'\nname='Borrow'\n",
    );
    let file = dir.join("contracts/routes.toml");
    write_file(&file, &(contract("routes") + "feature='LF-29'\n"));
    for (tool, key) in [
        ("hachi_resolve_contract", "conflicts"),
        ("hachi_finalize_product", "next_questions"),
    ] {
        let report = tool_payload(&session.call(tool, json!({})));
        assert!(has_issue(&report[key], "feature_scope"), "{report}");
    }
    let result = verify_workflow(
        &mut session,
        tmp.path(),
        json!({"workflow":"contracts","scope":"repository"}),
        json!({"domain":"Loans"}),
    );
    assert_eq!(result["status"], "failed");
    write_file(
        &file,
        "id='routes'\nproducers=['rust-backend']\nconsumers=['_cross_target']\n[contract]\ndomain='Loans'\n",
    );
    let plan = preview(
        &mut session,
        tmp.path(),
        "hachi_finalize_product",
        json!({"contract":"routes"}),
    );
    let doc: toml::Value = plan["operations"][0]["content"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    for key in ["id", "producers", "consumers"] {
        assert!(
            doc.get(key).is_some() && doc["contract"].get(key).is_none(),
            "{doc}"
        );
    }
    session.finish();
}
