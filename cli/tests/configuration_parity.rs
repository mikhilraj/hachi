//! Portable regression inputs for configuration checks 1 through 18, binds and todo.
//! The cases come from 2b7cbd2e's scripts/test_check_config.py and
//! scripts/tests/test_declaration_lexer.py. Supplement rows were evaluated
//! with the same archived checker. Each JSON line names its source scenario.
//! The tests only call native APIs. The pack escapes path separators and
//! marker delimiters where the checker would otherwise read its own inputs.
//!
//! For isolated data mutations we compare exact diagnostics without copying
//! unrelated stack notes or counting prose in the developer's checkout.
//! TOML parser wording varies by implementation. Check rejection and the
//! affected filename while retaining exact checker-owned messages.
use configuration_infrastructure::{
    context::Context,
    inventory::Inventory,
    options::{Plan, binds},
    product::{confirm_markers, data_refs, fill_markers, ledger, overrides},
    references::{citations, comment_refs, includes, toml_parse},
    rules::{compliance_rows, literal_names, rule_ids},
    targets::{manifest, mirrors, product_words, registry, scopes},
};
use shared_serialization_infrastructure::serde_json;
#[path = "configuration_parity/fixture.rs"]
mod fixture;
#[path = "configuration_parity/profiles.rs"]
mod profiles;
use configuration_application::Report;
use configuration_presentation::options as display;
use fixture::{Fixture, library, patched};

use serde_json::Value as Json;
use std::{collections::BTreeMap, path::Path};

fn label(v: &Json) -> &str {
    v.as_str().unwrap()
}
fn list(v: &Json) -> &[Json] {
    if v.is_null() {
        &[]
    } else {
        v.as_array().unwrap()
    }
}
fn entries(v: &Json) -> impl Iterator<Item = (&str, &Json)> {
    assert!(v.is_null() || v.is_object());
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v))
}
fn check(name: &str, c: &Context<'_>) -> Report {
    match name.replace('_', "-").as_str() {
        "toml-parse" => toml_parse(c),
        "citations" => citations(c),
        "comment-refs" => comment_refs(c),
        "rule-ids" => rule_ids(c),
        "compliance-rows" => compliance_rows(c),
        "literal-names" => literal_names(c),
        "includes" => includes(c),
        "mirrors" => mirrors(c),
        "registry" => registry(c),
        "scopes" => scopes(c),
        "product-words" => product_words(c),
        "manifest" => manifest(c),
        "ledger" => ledger(c),
        "data-refs" => data_refs(c),
        "overrides" => overrides(c),
        "confirm-markers" => confirm_markers(c),
        "fill-markers" => fill_markers(c),
        "stack-and-app-files" => Report {
            name: "stack-and-app".into(),
            failures: [
                "examples/library/config/project.toml: stack example",
                "templates/product/contracts/kotlin-app-modules.toml: stack template",
                "config/project.toml: app file",
            ]
            .map(String::from)
            .to_vec(),
            ..Report::default()
        },
        _ => panic!("unknown check {name}"),
    }
}

fn replay(case: &Json, inventory: &Inventory) -> Vec<String> {
    let mut differences = Vec::new();
    let mut compare = |field: &str, l: &str, r: &str| {
        if l != r {
            differences.push(format!("{field}\n  oracle {l:?}\n  native {r:?}"));
        }
    };
    let ctx = inventory.primary();
    let mut docs = BTreeMap::new();
    if case["base"] != "sample" {
        for (path, edits) in entries(&case["patch"]) {
            docs.insert(
                path,
                patched(ctx.toml.get(path).map_or("", |doc| doc.raw()), edits),
            );
        }
    }
    let mut ctx = ctx;
    ctx.toml.extend(docs.iter().map(|(&p, d)| (p, d)));
    for (path, reason) in entries(&case["app_errors"]) {
        ctx.app_errors.insert(path, label(reason));
    }
    // Colons are valid logical names but cannot be opened portably.
    for layer in ["stack", "app"] {
        for (path, data) in entries(&case[layer]).filter(|(p, _)| p.contains(':')) {
            ctx.files.insert(path, label(data));
            ctx.citation_files.insert(path, label(data));
            if layer == "app" {
                ctx.app_files.insert(path);
            }
        }
    }
    ctx.app_root = "<app>".to_owned();
    if case["no_citations"] == true
        || case["base"] == "library" && case["expected"]["name"] == "manifest"
    {
        ctx.citation_files.clear();
    }
    for (file, reason) in entries(&case["parse_errors"]) {
        ctx.toml_errors.insert(file, label(reason));
    }
    let expected = &case["expected"];
    if let Some(option) = case["option"].as_str() {
        let (code, out, err) = if option == "binds" {
            let target = label(&case["target"]);
            display::bindings("check_config.py", target, binds(&ctx, target))
        } else {
            assert_eq!(option, "todo");
            let mut reports = Vec::new();
            let result = Plan::prepare(&ctx).map(|plan| {
                for name in list(&case["checks"]) {
                    reports.push(check(label(name), &ctx));
                }
                plan.finish(&reports)
            });
            display::todo("check_config.py", result, &reports)
        };
        compare("code", &case["code"].to_string(), &code.to_string());
        compare("out", label(&case["out"]), &out);
        compare("err", label(&case["err"]), &err);
    } else {
        let name = label(&expected["name"]);
        let result = if name == "examples" {
            inventory.examples(|view| {
                list(&case["checks"])
                    .iter()
                    .map(|n| check(label(n), view))
                    .collect()
            })
        } else {
            check(name, &ctx)
        };
        compare("name", name, &result.name);
        if let Some(summary) = expected["summary"].as_str() {
            compare("summary", summary, &result.summary);
        }
        for (key, actual) in [
            ("failures", result.failures),
            ("pending", result.pending),
            ("notes", result.notes),
            ("findings", result.findings),
        ] {
            if key == "notes" && case["base"] == "library" {
                continue;
            }
            let desired = list(&expected[key]).iter().map(label).collect::<Vec<_>>();
            let lines = actual
                .iter()
                .map(|line| {
                    if name == "toml-parse" {
                        line.split_once(": ")
                            .map_or(line.as_str(), |(file, _)| file)
                    } else if name == "product-words" {
                        line.split_once("does not parse: ")
                            .map_or(line.as_str(), |(prefix, _)| {
                                &line[..prefix.len() + "does not parse".len()]
                            })
                    } else {
                        line.as_str()
                    }
                })
                .collect::<Vec<_>>();
            compare(key, &desired.join("\n"), &lines.join("\n"));
        }
    }
    differences
}

#[test]
fn only_rust_sdk_consumers_need_the_rust_sdk_module_declaration() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let inventory = Inventory::open(root, &root.join("examples/library-runtime")).unwrap();
    let path = "product/contracts/rust-sdk-modules.toml";
    let mut ctx = inventory.primary();
    assert!(ctx.app_files.remove(path));
    ctx.files.remove(path);
    ctx.citation_files.remove(path);
    ctx.toml.remove(path);
    let report = compliance_rows(&ctx);
    assert!(report.passed(), "{:?}", report.failures);

    // The same omission must still fail when the SDK's own prompts are active.
    let sdk = configuration_infrastructure::context::Document::parse(
        "[targets]\nactive = ['_cross_target', 'rust-sdk']".to_owned(),
    )
    .unwrap();
    ctx.toml.insert("product/product.toml", &sdk);
    let report = compliance_rows(&ctx);
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.starts_with("rust-sdk/") && failure.contains(path)),
        "{:?}",
        report.failures
    );
}

#[test]
fn configuration_reports_match_archived_fixtures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut cached = None;
    let mut count = 0;
    for (group, lines) in [
        (
            "contracts",
            include_str!("configuration_parity/contracts.cases"),
        ),
        (
            "options",
            include_str!("configuration_parity/options.cases"),
        ),
        (
            "product",
            include_str!("configuration_parity/product.cases"),
        ),
        (
            "references",
            include_str!("configuration_parity/references.cases"),
        ),
        (
            "targets",
            include_str!("configuration_parity/targets.cases"),
        ),
    ] {
        for (index, line) in lines.lines().enumerate() {
            let case: Json = serde_json::from_str(line).unwrap();
            let name = label(&case["origin"]);
            let differences = if case["base"] == "library" {
                replay(&case, cached.get_or_insert_with(|| library(root)))
            } else {
                let fixture = Fixture::new(&case, root);
                replay(&case, &fixture.open(&case))
            };
            assert!(
                differences.is_empty(),
                "{group}.cases line {} ({name})\n{}",
                index + 1,
                differences.join("\n")
            );
            count += 1;
        }
    }
    assert_eq!(count, 295);
}
