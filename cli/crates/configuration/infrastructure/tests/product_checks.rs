use configuration_infrastructure::{
    context::{Context, Document},
    product::*,
};
use std::collections::BTreeMap;

fn fixture(files: &[(&str, &str)], check: impl FnOnce(&Context<'_>)) {
    let docs = files
        .iter()
        .filter_map(|&(path, text)| Document::parse(text.to_owned()).ok().map(|d| (path, d)))
        .collect::<BTreeMap<_, _>>();
    let mut ctx = Context::default();
    for &(path, text) in files {
        ctx.files.insert(path, text);
        ctx.citation_files.insert(path, text);
        if path.starts_with("product/") || path.starts_with("config/") {
            ctx.app_files.insert(path);
        } else {
            for (i, _) in path.match_indices('/') {
                ctx.stack_dirs.insert(&path[..i]);
            }
        }
    }
    ctx.toml = docs.iter().map(|(&k, d)| (k, d)).collect();
    ctx.select_targets();
    check(&ctx);
}

#[test]
fn ledger_skips_fenced_and_indented_examples_but_checks_short_rows() {
    let product = "ID | Answer\n:- | -:\n| P-1 | ok |\n| typo |\n\n    P-2 | sample\n~~~md\nP-3 | sample\n~~~\nP-4 | detached";
    fixture(
        &[
            (DECISIONS_FILES[0], "| S-1 | x |\n\n| L-2 | y |"),
            (DECISIONS_FILES[1], product),
        ],
        |ctx| {
            let rows = ledger_rows(ctx, DECISIONS_FILES[1]).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows["P-1"][0].0, 3);
            assert_eq!(ledger_rows(ctx, DECISIONS_FILES[0]).unwrap().len(), 2);
            let errors = ledger(ctx).failures;
            assert_eq!(errors.len(), 4);
            assert_eq!(
                errors[0],
                "product/DECISIONS.md:4: invalid decision id 'typo' (expected P-n or a moved L-n)"
            );
            assert_eq!(split_row(r"| key | a\|b |"), ["key", r"a\|b"]);
        },
    );
}

#[test]
fn stack_citations_cannot_depend_on_product_and_fills_target_stack_rows() {
    fixture(
        &[
            (DECISIONS_FILES[0], "S-1 | x\nS-1 | y"),
            (DECISIONS_FILES[1], "ID | answer\n--|--\nP-2 | fills S-99"),
            ("templates/product/guide.md", "P-2, P-2"),
            ("examples/sample/product/guide.md", "P-2"),
        ],
        |ctx| {
            let errors = ledger(ctx).failures;
            assert_eq!(errors.len(), 4, "{errors:?}");
            assert!(errors[0].contains("lines 1, 2"));
            assert!(errors[1].contains("says fills S-99"));
            assert!(errors[2].contains("1 citation(s) name S-99"));
            assert!(errors[3].contains("P-2 2"));
        },
    );
}

#[test]
fn marker_report_only_names_the_script_on_legacy_stacks() {
    use shared_architecture_domain::gates;

    fixture(&[(gates::PATH, gates::FORMAT)], |ctx| {
        let report = confirm_markers(ctx);
        assert_eq!(
            report.notes,
            [
                "not scanned: stack/_blueprints/, product/_blueprints/, STACK.md, templates/onboarding.toml and the two ledgers"
            ]
        );
    });
    fixture(&[("scripts/check_config.py", "")], |ctx| {
        let report = confirm_markers(ctx);
        assert_eq!(
            report.notes,
            [
                "not scanned: stack/_blueprints/, product/_blueprints/, STACK.md, templates/onboarding.toml, stack/scripts/check_config.py and the two ledgers"
            ]
        );
    });
}

#[test]
fn markers_bind_visible_ids_once_and_do_not_borrow_from_previous_markers() {
    let marker = "confirm";
    let lines = format!(
        "[[{marker}]](docs/L-1) L-2\n[[{marker}]](docs/L-2) L-1\n[[{marker}]][L-1]\n[L-1](docs/L-2) [**[{marker}]**](docs/L-2)\n[[{marker}]](docs/L-2 \"see [{marker} L-2]\") L-1\n[{marker} L-1] and L-2, L-2 followed by [{marker}]\n[owner][{marker}] L-1"
    );
    fixture(
        &[
            (
                DECISIONS_FILES[0],
                "L-1 | x | x | x | confirm-later\nL-2 | x | x | x | deferred",
            ),
            ("product/guide.md", &lines),
        ],
        |ctx| {
            let report = confirm_markers(ctx);
            assert_eq!(
                report
                    .failures
                    .iter()
                    .map(|s| s.split(':').nth(1).unwrap())
                    .collect::<Vec<_>>(),
                ["1", "3", "6", "6"]
            );
            assert!(report.failures[3].ends_with("no ledger row"));
        },
    );
}

#[test]
fn override_requires_its_own_compliance_row_and_unique_id() {
    fixture(
        &[
            ("rust-sdk/design-rules/api.toml", "metadata.rule_id='one'"),
            (
                "product/overrides/rust-sdk/design-rules/local.toml",
                "metadata.rule_id='one'",
            ),
            (
                "product/overrides/rust-sdk/design-rules/extra.toml",
                "metadata.rule_id='two'",
            ),
            (
                "product/compliance/rust-sdk.md",
                "Rule ID|File\n--|--\n**two**|extra",
            ),
        ],
        |ctx| {
            let report = overrides(ctx);
            assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
            assert!(report.failures[0].contains("not unique"));
            assert!(report.failures[1].contains("has no row"));
        },
    );
}

#[test]
fn plan_checks_order_duplicate_paths_and_unknown_dependencies() {
    fixture(
        &[(
            "templates/onboarding.toml",
            r#"
[[steps]]
step=2
title="A"
why="why"
files=["config/a.toml","config/../other.toml"]
needs_targets=[]
after=[3]
[[steps]]
step=1
title="B"
why="why"
files=["config/a.toml"]
needs_targets=["unknown"]
after=[2]"#,
        )],
        |ctx| {
            let mut errors = Vec::new();
            let steps = onboarding_steps(ctx, &mut errors);
            assert_eq!(steps[0].step, 1);
            assert_eq!(errors.len(), 6, "{errors:?}");
            assert!(
                errors
                    .iter()
                    .any(|e| e.contains("already listed in step 2"))
            );
            assert!(errors.iter().any(|e| e.contains("not an earlier step")));
        },
    );
}

#[test]
fn fill_markers_include_unlisted_files_and_count_lines_once() {
    fixture(
        &[
            (
                "templates/onboarding.toml",
                "steps=[{step=1,title='one',why='why',files=['config/main.toml'],needs_targets=[],after=[]}]",
            ),
            ("templates/config/main.toml", ""),
            ("templates/product/.gitkeep", ""),
            ("config/main.toml", "value='ok'"),
            ("product/hidden.md", "first\n [ Fill ] [fill]  "),
        ],
        |ctx| {
            let report = fill_markers(ctx);
            assert_eq!(
                report.failures,
                [
                    "templates/product/.gitkeep: not listed in templates/onboarding.toml",
                    "product/hidden.md:2: [fill] left: [ Fill ] [fill]"
                ]
            );
        },
    );
}

#[test]
fn data_references_check_anchoring_dotted_keys_and_locale_order() {
    fixture(
        &[
            ("config/project.toml", "project.locales=['fr','en']"),
            (
                "product/contracts/market.toml",
                "market.locales=['en','fr']",
            ),
            (
                "rust-sdk/design-rules/api.toml",
                concat!(
                    r#"[data]
market=".hachi/product/contracts/market.toml"
required_market=["market.locales","market.missing"]
other=".code-generation-config/config/project.toml"
required_unknown=[]
escape=".hachi/product"#,
                    r#"/../../outside.toml""#
                ),
            ),
        ],
        |ctx| {
            let report = data_refs(ctx);
            assert_eq!(report.failures.len(), 5, "{:?}", report.failures);
            assert!(report.failures[0].contains("market.missing"));
            assert!(report.failures[1].contains("does not resolve under product/"));
            assert!(report.failures[3].contains("leaves the app root"));
            assert!(report.failures[4].contains("differ"));
        },
    );
}

#[test]
fn registry_rejects_non_integer_protocol_and_invalid_status() {
    fixture(
        &[
            ("config/project.toml", "project.locales=['en']"),
            ("product/contracts/market.toml", "market.locales=['en']"),
            (
                "_cross_target/design-rules/contracts/error-code-registry.toml",
                "data.registry='.hachi/product/contracts/error.toml'",
            ),
            (
                "product/contracts/error.toml",
                "registry=[{code='APP_CODE', c_status='OK', meaning='a', origin='device', http_status=200, retired=false, since=true}]",
            ),
        ],
        |ctx| {
            let report = data_refs(ctx);
            assert_eq!(
                report.failures,
                [
                    "product/contracts/error.toml: [[registry]] row 1 has missing or invalid fields c_status, http_status, since"
                ]
            );
        },
    );
}

#[test]
fn registry_ipc_requires_an_explicit_transport_and_no_http_mapping() {
    use configuration_domain::product::{C_ABI, ERROR_CODES, WIRE};

    let check = |code: &str, origin: &str, fields: &str, c_status: &str, issue: Option<&str>| {
        let data = format!(
            "[[registry]]\ncode='{code}'\norigin='{origin}'\nc_status='{c_status}'\nmeaning='a'\nretired=false\nsince=1\n{fields}"
        );
        fixture(
            &[
                ("config/project.toml", "project.locales=['en']"),
                ("product/contracts/market.toml", "market.locales=['en']"),
                (
                    ERROR_CODES,
                    "data.registry='.hachi/product/contracts/error-codes.toml'\nregistry_rules.transport='ipc'",
                ),
                (C_ABI, "status_table.codes.CONFLICT=1"),
                (WIRE, "status_mapping.409={stack_codes=['HTTP_CONFLICT']}"),
                ("product/contracts/error-codes.toml", &data),
            ],
            |ctx| {
                let errors = data_refs(ctx).failures;
                match issue {
                    Some(field) => assert!(
                        errors.len() == 1 && errors[0].contains(field),
                        "{data}: {errors:?}"
                    ),
                    None => assert!(errors.is_empty(), "{data}: {errors:?}"),
                }
            },
        );
    };
    let ipc = "transport='ipc'\nhttp_status='None'";
    for origin in ["server", "both"] {
        check("LOCAL_CONFLICT", origin, ipc, "CONFLICT", None);
        check("HTTP_CONFLICT", origin, "http_status=409", "CONFLICT", None);
        check(
            "HTTP_CONFLICT",
            origin,
            ipc,
            "CONFLICT",
            Some("status_mapping"),
        );
        for (fields, invalid) in [
            ("http_status='None'", "http_status"),
            ("transport='ipc'", "http_status"),
            ("transport='ipc'\nhttp_status=409", "http_status"),
            ("transport='ipc'\nhttp_status='none'", "http_status"),
            ("transport='IPC'\nhttp_status='None'", "transport"),
            ("transport='socket'\nhttp_status=409", "transport"),
            ("transport=true\nhttp_status=409", "transport"),
            ("transport=['http','ipc']\nhttp_status=409", "transport"),
            ("transprot='ipc'\nhttp_status=409", "transprot"),
        ] {
            check("LOCAL_CONFLICT", origin, fields, "None", Some(invalid));
        }
    }
    for origin in ["device", "plan"] {
        check("LOCAL_ONLY", origin, "http_status='None'", "None", None);
        check("LOCAL_ONLY", origin, ipc, "None", Some("transport"));
    }
    check("LOCAL_CONFLICT", "server", ipc, "UNKNOWN", Some("c_status"));
    check("LOCAL_CONFLICT", "ipc", ipc, "None", Some("origin"));
}

#[test]
fn pinned_registry_without_transport_keeps_its_http_and_metadata_rules() {
    use configuration_domain::product::{ERROR_CODES, WIRE};
    for (status, valid) in [("409", true), ("'None'", false)] {
        let data = format!(
            "[[registry]]\ncode='CONFLICT'\norigin='server'\nc_status='None'\nmeaning='a'\nretired=false\nsince=1\ncustom=42\ntransport='ipc'\nhttp_status={status}"
        );
        fixture(
            &[
                ("config/project.toml", "project.locales=['en']"),
                ("product/contracts/market.toml", "market.locales=['en']"),
                (
                    ERROR_CODES,
                    "data.registry='.hachi/product/contracts/error-codes.toml'",
                ),
                (WIRE, "status_mapping.409={}"),
                ("product/contracts/error-codes.toml", &data),
            ],
            |ctx| {
                let errors = data_refs(ctx).failures;
                if valid {
                    assert!(errors.is_empty(), "{errors:?}");
                } else {
                    assert_eq!(errors.len(), 1);
                    assert!(
                        errors[0].ends_with("invalid fields http_status"),
                        "{errors:?}"
                    );
                }
            },
        );
    }
}

#[test]
fn normalized_routes_cannot_alias_stack_endpoints() {
    fixture(
        &[
            ("config/project.toml", "project.locales=['en']"),
            ("product/contracts/market.toml", "market.locales=['en']"),
            ("product/product.toml", "targets.active=[]"),
            (
                "product/contracts/contract-inventory.toml",
                "holds.kernel_ids=['ISBNId']\napi_presentation.constants.path_constant_names=['PATH_ENTRY']",
            ),
            (
                "product/contracts/vocabularies.toml",
                "vocabulary.value_objects.files=['isbn_id.rs']",
            ),
            (
                "product/contracts/wire-routes.toml",
                "paths.PATH_ENTRY={method='GET, POST',path='/api/v1/entries/{entry}'}",
            ),
            (
                "_cross_target/design-rules/contracts/wire-contract.toml",
                "paths.PATH_READ={method='get',path='/api/v1/entries/{id}'}",
            ),
        ],
        |ctx| {
            let report = data_refs(ctx);
            assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
            assert!(
                report.failures[0]
                    .contains("PATH_ENTRY duplicates GET /api/v1/entries/{} from PATH_READ")
            );
        },
    );
}

#[test]
fn detached_and_indented_decision_rows_are_not_evidence() {
    let path = DECISIONS_FILES[1];
    for indent in ["    ", "\t", ""] {
        let text = format!(
            "| ID | Answer |\n|---|---|\n\n{indent}| P-{} | x | x | x | confirm-later |\n",
            9
        );
        fixture(&[(path, &text)], |ctx| {
            assert!(ledger_rows(ctx, path).unwrap().is_empty())
        });
    }
}

#[test]
fn stack_history_allows_row_groups_but_not_code() {
    let path = DECISIONS_FILES[0];
    let text =
        "| ID | Answer |\n|---|---|\n| L-01 | a |\n\n| L-03 | b |\n\n    | L-05 | example |\n";
    fixture(&[(path, text)], |ctx| {
        let rows = ledger_rows(ctx, path).unwrap();
        assert_eq!(rows.keys().collect::<Vec<_>>(), ["L-01", "L-03"]);
    });
}
