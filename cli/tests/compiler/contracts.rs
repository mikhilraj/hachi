use super::*;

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
            &format!("[[features]]\nid='LF-02'\nname='{name}'\nowners={{backend='none'}}\n"),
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
                "[[features]]\nid='LF-01'\nphase=1 # [fill]\n[[features]]\nid='LF-02'\nname='Borrow'\n{field}={answer}\n[[features]]\nid='LF-03'\nchannel='[fill]'\n"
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
        "[[features]] # [fill] choose scope\nid='LF-02'\nname='Borrow'\n[features.owners]\nbackend='none' # [fill] choose owner\n",
    );
    let plan = tool_payload(&session.call("hachi_finalize_product", args));
    assert_eq!(plan["next_questions"].as_array().unwrap().len(), 2);
    session.finish();
}
