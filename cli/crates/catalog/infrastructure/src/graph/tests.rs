use super::*;
use serde_json::{Value, json};
use shared_serialization_infrastructure::serde_json;

struct Repo(PathBuf);

impl Repo {
    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(".code-generation-config").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn backend_and_app() -> Self {
        let repo = Self(std::env::temp_dir().join(
            shared_platform_infrastructure::publication::temp_name("graph"),
        ));
        repo.write(
            "stack/_cross_target/folder-structures/repo.toml",
            "[targets.rust-backend]\nroots=['backend/']\n[targets.app]\nroots=['android/']",
        );
        repo.write(
            "product/product.toml",
            "[targets]\nactive=['rust-backend','app']",
        );
        repo
    }

    fn new() -> Self {
        let repo = Self(std::env::temp_dir().join(
            shared_platform_infrastructure::publication::temp_name("graph"),
        ));
        repo.write(
            "stack/_cross_target/folder-structures/repo.toml",
            "[targets.api]\nroots=['backend/']\n[targets.app]\nroots=['android/']\n",
        );
        repo.write("product/product.toml", "[targets]\nactive=['api','app']\n");
        repo.write(
            "stack/_cross_target/design-rules/shared.toml",
            "[metadata]\nbinds=['api']\ncategory='network'\n[rule]\nname='Shared'\n",
        );
        repo.write(
            "stack/api/design-rules/a.toml",
            r#"
[metadata]
category="network"
rule_id="alpha"
[rule]
name='Café "needle" 🐝'
[cross_cutting]
must_read=["./b.toml","../code-structures/item.toml","absent.toml"]
inherit_from="b.toml"
"#,
        );
        repo.write(
            "stack/api/design-rules/b.toml",
            r#"
[cross_cutting]
must_read=["a.toml","c.toml",".code-generation-config/stack/api/code-structures/item.toml"]
inherit_from=["a.toml"]
"#,
        );
        repo.write("stack/api/design-rules/c.toml", "must_read='d.toml'");
        repo.write("stack/api/design-rules/d.toml", "inherit_from='d.toml'");
        repo.write(
            "stack/api/design-rules/invalid.toml",
            "hidden = 'private-value",
        );
        repo.write(
            "stack/api/code-structures/item.toml",
            "[metadata]\ncategory='network'",
        );
        repo.write(&format!("stack/api/{CHECKLIST}/checks.md"),
            "# Check\n| ID | Test |\n|---|---|\n| alpha | Check handler |\n```\n| fake | skipped |\n```");
        repo.write(
            "product/contracts/loans.toml",
            "producer='api'\nconsumers=['app','unknown']",
        );
        repo
    }

    fn pack(&self, cache: &GraphCache, max: usize) -> Value {
        let filter = TaskPackFilter {
            task: "needle",
            files: &["backend/file.rs"],
            max_bytes: Some(max),
            ..Default::default()
        };
        let text = cache.pack(&self.0, &filter).unwrap();
        let payload: Value = serde_json::from_str(&text).unwrap();
        assert!(text.len() <= max);
        assert_eq!(payload["budget"]["used_bytes"], text.len());
        assert_eq!(
            payload["rules"].as_array().unwrap().len(),
            payload["budget"]["returned_rules"]
        );
        payload
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn task_mandates_survive_a_keyword_match_without_crossing_scope() {
    let repo = Repo::backend_and_app();
    for (name, title) in [
        ("ledger", "Ledger"),
        ("layer-dependencies", "Boundaries"),
        ("external-crates", "Libraries"),
    ] {
        repo.write(
            &format!("stack/rust-backend/design-rules/{name}.toml"),
            &format!("[metadata]\nrule_id='{name}'\ncategory='policy'\n[rule]\nname='{title}'"),
        );
    }
    repo.write(
        "product/overrides/rust-backend/design-rules/masking.toml",
        "[metadata]\nrule_id='masking'\ncategory='privacy'\n[rule]\nname='Private'",
    );
    repo.write(
        "stack/app/design-rules/layer-dependencies.toml",
        "[metadata]\nrule_id='layer-dependencies'",
    );
    repo.write(
        "stack/_cross_target/design-rules/security-privacy.toml",
        "[metadata]\nrule_id='security-privacy'\nbinds=['app']",
    );
    let cache = GraphCache::default();
    let request = |task: &str, category: Option<&str>, max| {
        let filter = TaskPackFilter {
            task,
            target: Some("rust-backend"),
            category,
            max_bytes: Some(max),
            ..Default::default()
        };
        let raw = cache.pack(&repo.0, &filter).unwrap();
        let doc: Value = serde_json::from_str(&raw).unwrap();
        assert!(raw.len() <= max);
        assert_eq!(doc["budget"]["used_bytes"], raw.len());
        assert_eq!(doc["budget"]["estimated_tokens"], raw.len().div_ceil(4));
        doc
    };
    let task = "Import ledger security";
    let full = request(task, None, 4096);
    let rules = full["rules"].as_array().unwrap();
    assert!(rules.iter().all(|r| r["target"] == "rust-backend"));
    let ids: Vec<_> = rules
        .iter()
        .map(|r| r["rule_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        ["layer-dependencies", "masking", "external-crates", "ledger"]
    );
    assert!(rules[..3].iter().all(|r| r["mandatory"] == true));
    assert_eq!(rules[3]["mandatory"], false);
    assert_eq!(full["mandatory_context_complete"], true);
    let narrow = request(task, Some("privacy"), 4096);
    assert_eq!(narrow["rules"].as_array().unwrap().len(), 1);
    assert_eq!(narrow["rules"][0]["rule_id"], "masking");
    let tight = request(task, None, 1024);
    assert_eq!(tight["budget"]["truncated"], true);
    assert_eq!(tight["mandatory_context_complete"], false);
    assert!(!tight["unresolved_mandatory"].as_array().unwrap().is_empty());
}

#[test]
fn canonical_nodes_edges_provenance_and_two_hop_frontier() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    let payload = repo.pack(&cache, MAX_BYTES);
    assert_eq!(payload["targets"], json!([ARBITER, "api"]));
    assert_eq!(payload["graph_stats"]["inherit_cycles"], 2);
    let rules = payload["rules"].as_array().unwrap();
    assert_eq!(rules.len(), 4);
    // S-73 separates authority (`precedence`: 0 for _cross_target, 1 for target) from search order.
    let arbiter_rule = rules.iter().find(|r| r["target"] == ARBITER).unwrap();
    assert_eq!(arbiter_rule["precedence"], 0);
    let api_rules: Vec<_> = rules.iter().filter(|r| r["target"] == "api").collect();
    assert_eq!(api_rules.len(), 3);
    assert_eq!(api_rules[0]["hop"], 0);
    assert_eq!(api_rules[1]["hop"], 1);
    assert_eq!(api_rules[2]["hop"], 2);
    assert_eq!(api_rules[2]["path"], "api/design-rules/c.toml");
    assert_eq!(payload["templates"].as_array().unwrap().len(), 1);
    assert_eq!(payload["compliance"].as_array().unwrap().len(), 1);
    assert_eq!(payload["compliance"][0]["category"], "network");
    assert_eq!(payload["contracts"][0]["provenance"], "declared");
    let warnings = payload["warnings"].to_string();
    for term in [
        "absent.toml",
        "unknown",
        "inherit_from cycle",
        "invalid.toml",
    ] {
        assert!(warnings.contains(term), "{warnings}");
    }
    assert!(!warnings.contains("private-value"));
    let arch = cache
        .resource_snapshot(payload["snapshot_id"].as_str().unwrap())
        .unwrap();
    assert_eq!(arch.index.len(), arch.graph.node_count());
    let item = arch.index["Template:api:api/code-structures/item.toml"];
    assert_eq!(
        arch.graph
            .edges_directed(item, directed::Incoming)
            .filter(|e| e.weight().relation == Relation::MustRead)
            .count(),
        2
    );
    for tier in [Declared, Derived, Inferred, Unresolved] {
        assert!(arch.graph.edge_weights().any(|e| e.provenance == tier));
    }
    for relation in [
        Relation::Produces,
        Relation::Consumes,
        Relation::Governs,
        Relation::AppliesTo,
    ] {
        assert!(
            arch.graph
                .edge_weights()
                .any(|e| e.relation == relation && e.provenance != Unresolved)
        );
    }
}

#[test]
fn snapshot_is_content_based_and_cache_detects_creation_edit_and_removal() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    let initial = repo.pack(&cache, MAX_BYTES);
    assert_eq!(initial["graph_stats"]["cache_hit"], false);
    let warm = repo.pack(&cache, MAX_BYTES);
    assert_eq!(warm["graph_stats"]["cache_hit"], true);
    assert_eq!(warm, repo.pack(&cache, MAX_BYTES));
    let mut previous = initial["snapshot_id"].clone();
    assert_eq!(previous.as_str().unwrap().len(), 64);
    let other = Repo::new();
    assert_eq!(
        previous,
        other.pack(&GraphCache::default(), MAX_BYTES)["snapshot_id"]
    );
    for (path, text) in [
        ("stack/api/design-rules/c.toml", "must_read='a.toml'"),
        ("product/contracts/loans.toml", "producer='app'"),
        (
            "stack/api/code-structures/item.toml",
            "[metadata]\ncategory='other'",
        ),
        ("stack/api/comment-structures/new.toml", ""),
        ("product/compliance/api.md", "- [ ] audit"),
        ("product/product.toml", "[targets]\nactive=['api']"),
    ] {
        repo.write(path, text);
        let after = repo.pack(&cache, MAX_BYTES);
        assert_eq!(after["graph_stats"]["cache_hit"], false, "{path}");
        assert_ne!(after["snapshot_id"], previous, "{path}");
        previous = after["snapshot_id"].clone();
    }
    fs::remove_file(
        repo.0
            .join(".code-generation-config/product/contracts/loans.toml"),
    )
    .unwrap();
    assert_ne!(repo.pack(&cache, MAX_BYTES)["snapshot_id"], previous);
}

#[test]
fn an_invalid_contract_entry_cannot_reuse_a_workspace_snapshot() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    let original = cache.snapshot(&repo.0).unwrap();
    for name in [
        "contracts.lock.json",
        ".code-generation-config/contracts.toml",
    ] {
        let file = repo.0.join(name);
        fs::create_dir(&file).unwrap();
        assert!(cache.snapshot(&repo.0).is_err(), "{name}");
        assert!(GraphCache::default().snapshot(&repo.0).is_err(), "{name}");
        fs::remove_dir(&file).unwrap();
        assert_eq!(
            cache.snapshot(&repo.0).unwrap().snapshot_id,
            original.snapshot_id
        );
    }
}

#[test]
fn contract_pins_bind_snapshots_and_expansion_respects_the_repository() {
    let first = Repo::new();
    let second = Repo::new();
    let cache = GraphCache::default();
    let original = cache.snapshot(&first.0).unwrap();
    let lock = first.0.join("contracts.lock.json");
    fs::write(&lock, "{}").unwrap();
    let locked = cache.snapshot(&first.0).unwrap();
    assert_ne!(locked.contract_fingerprint, original.contract_fingerprint);
    first.write("contracts.toml", "mode = 'artifact'");
    let pinned = cache.snapshot(&first.0).unwrap();
    assert_ne!(locked.snapshot_id, pinned.snapshot_id);
    let ids = ["api:design-rules/a.toml#/rule".to_owned()];
    assert!(
        cache
            .expand_sections(&second.0, &ids, Some(&pinned.snapshot_id), None)
            .is_err()
    );
    assert!(
        cache
            .expand_sections(&first.0, &ids, Some(&pinned.snapshot_id), None)
            .is_ok()
    );
    fs::remove_file(lock).unwrap();
    assert!(
        GraphCache::default()
            .expand_sections(&first.0, &ids, Some(&pinned.snapshot_id), None)
            .is_err()
    );
}

#[test]
fn budgets_count_escaped_bytes_and_validation_precedes_resolution() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    for size in [
        1024, 1025, 1099, 1200, 1320, 1499, 1600, 2048, 9999, 10000, 65536,
    ] {
        let out = repo.pack(&cache, size);
        if size == 1024 {
            assert_eq!(out["budget"]["truncated"], true);
        }
        if size == MAX_BYTES {
            assert_eq!(out["budget"]["truncated"], false);
        }
    }
    for invalid in ["../x", "C:\\dir", "/abs", "a\\..\\b", "x:stream", ".", ""] {
        let f = TaskPackFilter {
            task: "test",
            files: &[invalid],
            ..Default::default()
        };
        assert!(task_pack(&repo.0, &f, true).is_err());
    }
    let _cancel = shared_platform_infrastructure::proc::CancelScope::enter(Arc::new(
        std::sync::atomic::AtomicBool::new(true),
    ));
    assert!(matches!(
        task_pack(
            &repo.0,
            &TaskPackFilter {
                task: "test",
                ..Default::default()
            },
            true
        ),
        Err(HachiError::Cancelled)
    ));
}

#[cfg(unix)]
#[test]
fn a_link_never_redirects_a_pack_or_retains_stale_nodes() {
    use std::os::unix::fs::symlink;
    let repo = Repo::new();
    let cache = GraphCache::default();
    repo.pack(&cache, MAX_BYTES);
    let rule = repo
        .0
        .join(".code-generation-config/stack/api/design-rules/c.toml");
    fs::remove_file(&rule).unwrap();
    let outside = repo.0.join("private.toml");
    fs::write(&outside, "[rule]\nname='do not expose'").unwrap();
    symlink(&outside, rule).unwrap();
    let pack = repo.pack(&cache, MAX_BYTES);
    assert_eq!(pack["graph_stats"]["cache_hit"], false);
    assert!(pack["warnings"].to_string().contains("c.toml"));
    assert!(!pack.to_string().contains("do not expose"));
    symlink(&outside, repo.0.join("link")).unwrap();
    let f = TaskPackFilter {
        task: "read",
        files: &["link"],
        ..Default::default()
    };
    assert!(matches!(
        task_pack(&repo.0, &f, true),
        Err(HachiError::PathEscape(_))
    ));
    fs::create_dir_all(repo.0.join(".code-generation-config/stack/app")).unwrap();
    symlink(
        &repo.0,
        repo.0
            .join(".code-generation-config/stack/app/code-structures"),
    )
    .unwrap();
    assert!(matches!(
        task_pack(
            &repo.0,
            &TaskPackFilter {
                task: "read",
                ..Default::default()
            },
            true
        ),
        Err(HachiError::PathEscape(_))
    ));
}

fn bounded(text: String, max: usize) -> Value {
    let value: Value = serde_json::from_str(&text).unwrap();
    assert!(text.len() <= max, "{text}");
    assert_eq!(value["budget"]["used_bytes"], text.len());
    assert_eq!(value["budget"]["max_bytes"], max);
    value
}

#[test]
fn file_review_uses_the_longest_layout_and_ranks_bound_rules() {
    let repo = Repo::new();
    repo.write("product/product.toml",
        "[targets]\nactive=['api','app']\n[[modules]]\nname='loans'\ntarget='api'\nlayers=['domain']");
    repo.write(
        "product/compliance/api.md",
        &"- [ ] Check domain\n".repeat(12),
    );
    let path = "backend/loans/domain/needle.rs";
    let file = repo.0.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "unchanged").unwrap();
    let cache = GraphCache::default();
    let run = |path, max| bounded(cache.check_file(&repo.0, path, max).unwrap(), max);
    let full = run(path, DEFAULT_BYTES);
    assert_eq!(full, run(path, DEFAULT_BYTES));
    assert_eq!(full["exists"], true);
    assert_eq!(
        full["ownership"],
        json!({"targets":["api"],"provenance":"Derived","layer":"domain","is_contract":false})
    );
    let review_rules = full["rules"].as_array().unwrap();
    assert!(review_rules.iter().any(|r| r["target"] == ARBITER));
    assert!(review_rules.iter().any(|r| r["target"] == "api"));
    assert!(full["templates"].to_string().contains("item.toml"));
    assert_eq!(full["compliance"].as_array().unwrap().len(), 10);
    assert_eq!(full["budget"]["truncated"], true);
    assert!(full["findings"].to_string().contains("unresolved_rule"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "unchanged");
    let contract = run(
        ".code-generation-config/product/contracts/loans.toml",
        DEFAULT_BYTES,
    );
    assert_eq!(contract["ownership"]["targets"], json!(["api", "app"]));
    assert_eq!(contract["ownership"]["is_contract"], true);
    assert_eq!(contract["ownership"]["provenance"], "Declared");
    assert_eq!(contract["snapshot_id"], full["snapshot_id"]);
    let unowned = run("backend-other/no.rs", DEFAULT_BYTES);
    assert_eq!(unowned["exists"], false);
    assert_eq!(unowned["findings"][0]["severity"], "warning");
    assert_eq!(unowned["findings"][0]["provenance"], "Inferred");
    assert_eq!(run(path, MIN_BYTES)["budget"]["truncated"], true);
    assert_eq!(
        run(&format!("missing/{}.rs", "🦀".repeat(400)), MIN_BYTES)["budget"]["truncated"],
        true
    );
}

#[test]
fn feature_review_keeps_cross_cutting_rules_and_their_checks() {
    let repo = Repo::backend_and_app();
    repo.write(
        "stack/_cross_target/folder-structures/repo.toml",
        "[targets.kotlin-app]\nroots=['android/feature/']",
    );
    repo.write(
        "product/product.toml",
        "[targets]\nactive=['kotlin-app']\n[[modules]]\nname='shelving'\ntarget='kotlin-app'\nlayers=['presentation']",
    );
    let rule = "kotlin-app/design-rules/_cross_cutting/no-inline-literals.toml";
    repo.write(
        "stack/kotlin-app/design-rules/screens.toml",
        "layer='presentation'",
    );
    repo.write(
        "product/compliance/kotlin-app.md",
        "| ID | Test |\n|---|---|\n| no-inline-literals | No inline user text |",
    );
    let cache = GraphCache::default();
    for layer in ["cross_cutting", "Cross-Cutting", "CROSS_CUTTING", "domain"] {
        repo.write(
            &format!("stack/{rule}"),
            &format!("[metadata]\nrule_id='no-inline-literals'\nlayer='{layer}'"),
        );
        let review = bounded(
            cache
                .check_file(
                    &repo.0,
                    "android/feature/shelving/no-inline-literals.kt",
                    DEFAULT_BYTES,
                )
                .unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(review["ownership"]["layer"], "presentation");
        let rules = review["rules"].as_array().unwrap();
        assert!(
            rules
                .iter()
                .any(|r| r["path"] == "kotlin-app/design-rules/screens.toml")
        );
        assert_eq!(
            rules.iter().any(|r| r["path"] == rule),
            layer != "domain",
            "{review}"
        );
        if layer == "domain" {
            assert_eq!(review["compliance"], json!([]));
        } else {
            assert_eq!(review["compliance"][0]["rule_id"], "no-inline-literals");
        }
    }
}

#[test]
fn inferred_and_unknown_module_layers_do_not_exclude_other_rules() {
    let repo = Repo::backend_and_app();
    repo.write("product/product.toml",
        "[targets]\nactive=['rust-backend','app']\n[[modules]]\nname='shell'\ntarget='app'\nlayers=['domain']");
    repo.write(
        "stack/rust-backend/design-rules/records.toml",
        "layer='domain'",
    );
    repo.write("stack/app/design-rules/widgets.toml", "layer='ui'");
    repo.write("stack/app/design-rules/render.toml", "layer='presentation'");
    repo.write(
        "product/compliance/app.md",
        "| ID | Test |\n|---|---|\n| render | Check rendering |",
    );
    let cache = GraphCache::default();
    for (path, provenance) in [
        ("android/ui/render.kt", "Inferred"),
        ("android/shell/domain/render.kt", "Derived"),
    ] {
        let review = bounded(
            cache.check_file(&repo.0, path, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(review["ownership"]["provenance"], provenance);
        assert_eq!(review["rules"][0]["path"], "app/design-rules/render.toml");
        assert_eq!(review["compliance"][0]["rule_id"], "render");
    }
}

#[test]
fn test_and_resource_paths_add_guidance_without_changing_the_source_layer() {
    let repo = Repo::backend_and_app();
    repo.write(
        "product/product.toml",
        "[targets]\nactive=['app']\n[[modules]]\nname='shell'\ntarget='app'\nlayers=['ui']",
    );
    repo.write(
        "stack/app/design-rules/testing.toml",
        "[metadata]\nlayer='testing'",
    );
    repo.write("stack/app/design-rules/ui.toml", "[metadata]\nlayer='ui'");
    repo.write("stack/app/design-rules/assets.toml", "layer='resources'");
    let cache = GraphCache::default();
    for file in [
        "src/test/Helper.kt",
        "src/androidTest/Helper.kt",
        "src/screenshotTest/Helper.kt",
        "tests/helper.rs",
        "__tests__/helper.ts",
        "LoansTest.kt",
        "LoansTests.swift",
        "loans_test.rs",
        "loans.test.ts",
        "loans.spec.ts",
        "test_loans.py",
        "src/main/Contest.kt",
        "latest/loans.test.ts.map",
    ] {
        let path = format!("android/shell/ui/{file}");
        let review = bounded(
            cache.check_file(&repo.0, &path, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(review["ownership"]["layer"], "ui");
        let rules = review["rules"].as_array().unwrap();
        assert!(
            rules
                .iter()
                .any(|r| r["path"] == "app/design-rules/ui.toml")
        );
        assert_eq!(
            rules
                .iter()
                .any(|r| r["path"] == "app/design-rules/testing.toml"),
            !matches!(file, "src/main/Contest.kt" | "latest/loans.test.ts.map"),
            "{path}"
        );
    }
    for (file, expected) in [
        ("res/drawable/icon.xml", true),
        ("resources/text.json", true),
        ("Resources/text.json", true),
        ("strings.xml", true),
        ("Localizable.xcstrings", true),
        ("resolvers/strings.xml.bak", false),
        ("Localizable.xcstrings.swift", false),
    ] {
        let path = format!("android/shell/ui/{file}");
        let review = bounded(
            cache.check_file(&repo.0, &path, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(review["ownership"]["layer"], "ui");
        assert_eq!(
            review["rules"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["path"] == "app/design-rules/assets.toml"),
            expected,
            "{path}"
        );
    }
}

#[test]
fn review_rejects_unsafe_paths_including_missing_children() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    #[cfg(unix)]
    std::os::unix::fs::symlink(repo.0.parent().unwrap(), repo.0.join("escape")).unwrap();
    for path in [
        "",
        ".",
        "../file",
        "a\\..\\file",
        "/tmp/file",
        "x\0y",
        "C:\\root",
        #[cfg(unix)]
        "escape/missing.rs",
        #[cfg(unix)]
        "escape",
    ] {
        assert!(
            cache.check_file(&repo.0, path, MIN_BYTES).is_err(),
            "{path}"
        );
        let paths = [path];
        let filter = ImpactFilter {
            paths: &paths,
            ..Default::default()
        };
        assert!(
            cache.impact(&repo.0, &filter, 2, MIN_BYTES).is_err(),
            "{path}"
        );
    }
}

#[test]
fn derived_source_ownership_takes_precedence_over_rule_shorthand() {
    let repo = Repo::backend_and_app();
    repo.write(
        "product/product.toml",
        "[targets]\nactive=['rust-backend','app']\n[targets.app]\nroots=['rust-backend/']\n[[modules]]\nname='design-rules'\ntarget='app'\nlayers=['domain']",
    );
    let path = "rust-backend/design-rules/domain/formatting.toml";
    repo.write(&format!("stack/{path}"), "");
    let graph = GraphCache::default().snapshot(&repo.0).unwrap();
    let owner = graph.ownership(path, false).unwrap();
    assert_eq!(owner.targets, BTreeMap::from([("app", Derived)]));
    assert!(owner.document.is_none());
    assert_eq!(owner.layer, Some("domain"));
}

#[test]
fn task_pack_keeps_zero_score_contract_citations_within_two_hops() {
    let repo = Repo::backend_and_app();
    // A summary match scores six, exhausted after two hops.
    repo.write(
        "stack/app/design-rules/start.toml",
        "must_read='middle.toml'\n[metadata]\nsummary='Inventory'",
    );
    repo.write(
        "stack/app/design-rules/middle.toml",
        "must_read='end.toml'\ndata.market='.code-generation-config/product/contracts/market.toml'",
    );
    repo.write(
        "stack/app/design-rules/end.toml",
        "data.other='.code-generation-config/product/contracts/other.toml'",
    );
    for name in ["app-routes", "market", "other"] {
        repo.write(&format!("product/contracts/{name}.toml"), "");
    }
    let filter = TaskPackFilter {
        task: "inventory",
        target: Some("app"),
        ..Default::default()
    };
    let pack = bounded(
        GraphCache::default().pack(&repo.0, &filter).unwrap(),
        DEFAULT_BYTES,
    );
    let contracts = pack["contracts"].as_array().unwrap();
    assert_eq!(contracts.len(), 2, "{pack}");
    let market = contracts
        .iter()
        .find(|c| c["path"] == "product/contracts/market.toml")
        .expect("declared 2-hop contract must be retained");
    assert_eq!(market["provenance"], "declared");
    let routes = contracts
        .iter()
        .find(|c| c["path"] == "product/contracts/app-routes.toml")
        .expect("inferred target contract must be retained");
    assert_eq!(routes["provenance"], "inferred");
    // S-73: Declared contract on the matching rule outranks unrelated inferred target contract.
    assert_eq!(contracts[0]["path"], "product/contracts/market.toml");
}

#[test]
fn template_data_reads_only_top_level_contract_paths() {
    let repo = Repo::backend_and_app();
    repo.write("product/contracts/market.toml", "");
    repo.write("product/contracts/other.toml", "");
    repo.write("product/features/feature-scope.toml", "");
    let template = "app/code-structures/item.toml";
    repo.write(
        &format!("stack/{template}"),
        r#"
[data]
market = "../../../product/contracts/market.toml"
required_market = [".code-generation-config/product/contracts/other.toml"]
required_other = ".code-generation-config/product/contracts/other.toml"
features = ".code-generation-config/product/features/feature-scope.toml"
[example.data]
other = ".code-generation-config/product/contracts/other.toml"
"#,
    );
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        paths: &[template],
        ..Default::default()
    };
    let impact = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(impact["warnings"], json!([]));
    assert_eq!(
        impact["affected_contracts"],
        json!([{"path":"product/contracts/market.toml","provenance":"Declared"}])
    );
    let graph = cache.snapshot(&repo.0).unwrap();
    let market = graph.contract_resource("market").unwrap();
    assert_eq!(
        market["bindings"],
        json!([{"target":ARBITER,"role":"producer","provenance":"inferred"}])
    );
}

#[test]
fn data_requires_product_files_even_when_must_read_accepts_other_documents() {
    let repo = Repo::backend_and_app();
    repo.write(
        "stack/_cross_target/folder-structures/repo.toml",
        "[targets.app]\n[targets.api]",
    );
    repo.write("product/product.toml", "[targets]\nactive=['app']");
    repo.write("config/project.toml", "");
    repo.write("stack/api/design-rules/other.toml", "");
    repo.write(
        "stack/_cross_target/design-rules/filtered.toml",
        "[metadata]\nbinds=['api']",
    );
    repo.write("product/features/feature-scope.toml", "");
    let rule = "app/design-rules/formatting.toml";
    let cache = GraphCache::default();
    for (destination, valid_data) in [
        ("config/project.toml", false),
        ("product/../config/project.toml", false),
        ("stack/api/design-rules/other.toml", false),
        ("stack/_cross_target/design-rules/filtered.toml", false),
        ("product/features/feature-scope.toml", true),
    ] {
        let reference = format!(".code-generation-config/{destination}");
        let path = format!("stack/{rule}");
        repo.write(&path, &format!("must_read=['{reference}']"));
        let graph = cache.snapshot(&repo.0).unwrap();
        assert!(graph.warnings.is_empty(), "{:?}", graph.warnings);

        repo.write(&path, &format!("[data]\nitem='{reference}'"));
        let review = bounded(
            cache
                .check_file(
                    &repo.0,
                    &format!(".code-generation-config/{path}"),
                    DEFAULT_BYTES,
                )
                .unwrap(),
            DEFAULT_BYTES,
        );
        if valid_data {
            assert_eq!(review["warnings"], json!([]), "{review}");
            assert_eq!(review["findings"], json!([]), "{review}");
        } else {
            assert_eq!(
                review["warnings"],
                json!([format!("unresolved MustRead in {rule}: {reference}")]),
                "{review}"
            );
            assert_eq!(review["findings"][0]["code"], "unresolved_rule", "{review}");
        }
    }
}

const BASE_RULE: &str = "app/design-rules/common/base.toml";
const PRICE_CONTRACT: &str = "product/contracts/billing/price.toml";

#[test]
fn contract_impact_reports_reader_owners_without_expanding_them() {
    for (folder, field) in [
        ("code-structures", "affected_templates"),
        ("comment-structures", "affected_templates"),
        ("folder-structures", "affected_folder_structures"),
    ] {
        let repo = Repo::backend_and_app();
        repo.write(PRICE_CONTRACT, "producer='rust-backend'");
        repo.write(&format!("stack/{BASE_RULE}"), "");
        let reader = format!("app/{folder}/item.toml");
        repo.write(
            &format!("stack/{reader}"),
            &format!("[data]\nprice='.code-generation-config/{PRICE_CONTRACT}'"),
        );
        let cache = GraphCache::default();
        let filter = ImpactFilter {
            contract: Some(PRICE_CONTRACT),
            ..Default::default()
        };
        for depth in 1..=4 {
            let impact = bounded(
                cache
                    .impact(&repo.0, &filter, depth, DEFAULT_BYTES)
                    .unwrap(),
                DEFAULT_BYTES,
            );
            assert_eq!(
                impact[field],
                json!([{"path":reader,"provenance":"Declared"}])
            );
            assert_eq!(impact["affected_rules"], json!([]), "{impact}");
            let producer =
                json!({"target":"rust-backend","role":"producer","provenance":"Declared"});
            let mut owner = json!({"target":"app","role":"owner","provenance":"Derived"});
            if depth == 1 {
                assert_eq!(impact["affected_targets"], json!([producer]), "{impact}");
            } else {
                assert_eq!(
                    impact["affected_targets"],
                    json!([producer, owner]),
                    "{impact}"
                );
                owner["kind"] = json!("target");
                owner["depth"] = json!(2);
                assert!(
                    impact["declared_impacts"]
                        .as_array()
                        .unwrap()
                        .contains(&owner),
                    "{impact}"
                );
            }
        }
    }
}

#[test]
fn contract_impact_keeps_reader_ownership_advisory_after_an_inferred_producer() {
    let repo = Repo::backend_and_app();
    repo.write("product/contracts/rust-backend-other.toml", "");
    repo.write(PRICE_CONTRACT, "producer='rust-backend'");
    repo.write(
        "stack/app/code-structures/item.toml",
        &format!("[data]\nprice='.code-generation-config/{PRICE_CONTRACT}'"),
    );
    let filter = ImpactFilter {
        contract: Some("rust-backend-other"),
        ..Default::default()
    };
    let impact = bounded(
        GraphCache::default()
            .impact(&repo.0, &filter, 4, DEFAULT_BYTES)
            .unwrap(),
        DEFAULT_BYTES,
    );
    let owner = json!({
        "kind":"target", "target":"app", "role":"owner", "provenance":"Inferred", "depth":4
    });
    assert!(
        impact["advisory_impacts"]
            .as_array()
            .unwrap()
            .contains(&owner),
        "{impact}"
    );
}

fn template_neighbors(cache: &GraphCache, repo: &Path, path: &str) -> BTreeSet<String> {
    let filter = ImpactFilter {
        paths: &[path],
        ..Default::default()
    };
    // The full set of readers of a shared template exceeds one MCP response.
    let max = 512 * 1024;
    let impact = bounded(cache.impact(repo, &filter, 1, max).unwrap(), max);
    assert_eq!(impact["budget"]["truncated"], false);
    assert_eq!(impact["warnings"], json!([]));
    impact["declared_impacts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| {
            item["kind"] == "template" && item["depth"] == 1 && item["provenance"] == "Declared"
        })
        .map(|item| item["path"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn library_comment_templates_have_bidirectional_declared_impact() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(4)
        .unwrap()
        .join("examples/library");
    let cache = GraphCache::default();
    let shared = "_cross_target/comment-structures/_stakeholder_metadata.toml";
    let class = "kotlin-app/comment-structures/composition_root/class.toml";
    let app = "kotlin-app/code-structures/kotlin/composition_root/_template/application.toml";
    let readers = template_neighbors(&cache, &repo, shared);
    assert_eq!(readers.len(), 681);
    assert!(readers.contains(class));
    let neighbors = template_neighbors(&cache, &repo, class);
    assert!(neighbors.contains(shared));
    assert!(neighbors.contains(app));
    assert_eq!(
        template_neighbors(&cache, &repo, app),
        ["file", "class", "method"]
            .map(|name| format!("kotlin-app/comment-structures/composition_root/{name}.toml"))
            .into()
    );

    let graph = cache.snapshot(&repo).unwrap();
    let mut sources = BTreeSet::new();
    for edge in graph.graph.edge_references() {
        let source = &graph.graph[edge.source()];
        let dest = &graph.graph[edge.target()];
        if source.path.contains("/code-structures/") && dest.path.contains("/comment-structures/") {
            assert_eq!(edge.weight().provenance, Declared);
            assert_eq!(edge.weight().relation, Relation::MustRead);
            sources.insert(&source.path);
        }
    }
    assert_eq!(sources.len(), 308);
}

#[test]
fn include_sections_resolve_relative_and_anchored_paths_and_report_invalid_entries() {
    let repo = Repo::backend_and_app();
    let cache = GraphCache::default();
    let source = "app/comment-structures/group/class.toml";
    let shared = "_cross_target/comment-structures/shared.toml";
    let local = "app/comment-structures/part.toml";
    let body = format!(
        r#"
[[sections]]
type = "include"
path = "../part.toml"
[[sections]]
type = "text"
path = "ignored.toml"
[[nested.sections]]
type = "include"
path = ".code-generation-config/stack/{shared}"
"#
    );
    repo.write(&format!("stack/{source}"), &body);
    for path in [shared, local] {
        repo.write(&format!("stack/{path}"), "");
    }
    assert_eq!(
        template_neighbors(&cache, &repo.0, source),
        [shared.into(), local.into()].into()
    );
    for path in [shared, local] {
        assert!(template_neighbors(&cache, &repo.0, path).contains(source));
    }

    repo.write(
        &format!("stack/{source}"),
        &format!(
            r#"{body}
[[sections]]
type = "include"
path = "absent.toml"
[[sections]]
type = "include"
[[sections]]
type = "include"
path = 7
[[sections]]
type = "include"
path = " "
[[sections]]
type = "include"
path = "../group/"
"#
        ),
    );
    let path = format!(".code-generation-config/stack/{source}");
    let review = bounded(
        cache.check_file(&repo.0, &path, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(review["findings"][0]["code"], "unresolved_rule");
    let warnings = review["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 5);
    for problem in [
        "absent.toml",
        "sections[3]",
        "sections[4]",
        "sections[5]",
        "../group/",
    ] {
        assert!(
            warnings
                .iter()
                .any(|warning| warning.as_str().unwrap().contains(problem)),
            "{review}"
        );
    }
}

#[test]
fn markdown_section_includes_track_existence_across_snapshots() {
    let repo = Repo::backend_and_app();
    let cache = GraphCache::default();
    let source = "product/overrides/app/comment-structures/class.toml";
    let path = format!(".code-generation-config/{source}");
    let include = "product/DECISIONS.md";
    repo.write(source, &format!(
        "[metadata]\nrule_id='class'\n[[sections]]\ntype='include'\npath='.code-generation-config/{include}'"
    ));
    let review = || {
        bounded(
            cache.check_file(&repo.0, &path, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        )
    };
    repo.write(include, "# Decisions");
    let present = review();
    assert_eq!(present["findings"], json!([]), "{present}");
    assert_eq!(present["warnings"], json!([]));
    fs::remove_file(repo.0.join(".code-generation-config").join(include)).unwrap();
    let missing = review();
    assert_eq!(missing["findings"][0]["code"], "unresolved_rule");
    assert!(missing["warnings"][0].as_str().unwrap().contains(include));
    assert_ne!(missing["snapshot_id"], present["snapshot_id"]);
    repo.write(include, "# Decisions");
    let restored = review();
    assert_eq!(restored["findings"], json!([]));
    assert_eq!(restored["warnings"], json!([]));
    assert_eq!(restored["snapshot_id"], present["snapshot_id"]);
}

#[test]
fn comment_references_select_elements_and_prefer_direct_folders_to_mirrors() {
    let repo = Repo::backend_and_app();
    let cache = GraphCache::default();
    let code = "app/code-structures/kotlin/shared/_template/domain/item.toml";
    let mirror = "app/comment-structures/shared/_template/domain/item";
    let direct = "app/comment-structures/domain/item";
    let path = format!(".code-generation-config/stack/{code}");
    let review = || {
        bounded(
            cache.check_file(&repo.0, &path, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        )
    };
    let body = "[documentation]\ncomment_structure_ref='comment-structures/domain/item/'\nelements=['file','class']";
    repo.write(&format!("stack/{code}"), body);
    let missing = review();
    assert_eq!(missing["findings"][0]["code"], "unresolved_rule");
    assert!(
        missing["warnings"][0]
            .as_str()
            .unwrap()
            .contains("comment_structure_ref comment-structures/domain/item/")
    );
    for folder in [mirror, direct] {
        let file = format!("{folder}/file.toml");
        let class = format!("{folder}/class.toml");
        repo.write(&format!("stack/{file}"), "");
        let missing = review();
        assert_eq!(missing["findings"][0]["code"], "unresolved_rule");
        assert!(missing["warnings"][0].as_str().unwrap().contains(&class));
        assert_eq!(missing["warnings"].as_array().unwrap().len(), 1);
        repo.write(&format!("stack/{class}"), "");
        repo.write(&format!("stack/{folder}/other.toml"), "");
        assert_eq!(
            template_neighbors(&cache, &repo.0, code),
            [file.clone(), class.clone()].into()
        );
        for element in [file, class] {
            assert!(template_neighbors(&cache, &repo.0, &element).contains(code));
        }
    }
    repo.write(
        &format!("stack/{code}"),
        &format!("[template]\ncomment_structure_ref='.code-generation-config/stack/{mirror}/'"),
    );
    repo.write(&format!("stack/{mirror}/nested/deeper.toml"), "");
    assert_eq!(
        template_neighbors(&cache, &repo.0, code),
        ["class", "file", "other"]
            .map(|name| format!("{mirror}/{name}.toml"))
            .into()
    );
}

#[test]
fn product_comment_elements_leave_unmatched_names_to_the_mirror() {
    let repo = Repo::backend_and_app();
    let cache = GraphCache::default();
    let code = "app/code-structures/kotlin/shared/_template/domain/item.toml";
    let mirror = "app/comment-structures/shared/_template/domain/item";
    let product = "product/overrides/app/comment-structures/domain/item";
    let reference = "comment_structure_ref='comment-structures/domain/item/'";
    repo.write(&format!("stack/{code}"), reference);
    repo.write(&format!("{product}/nested/other.toml"), "");
    for name in ["file", "class"] {
        repo.write(&format!("stack/{mirror}/{name}.toml"), "");
    }
    let neighbors = || template_neighbors(&cache, &repo.0, code);
    let mirrored = [
        format!("{mirror}/file.toml"),
        format!("{mirror}/class.toml"),
    ]
    .into();
    assert_eq!(neighbors(), mirrored);
    repo.write(
        &format!("stack/{code}"),
        &format!("{reference}\nelements=['file','class']"),
    );
    repo.write(&format!("{product}/other.toml"), "");
    repo.write(
        "stack/app/comment-structures/composition_root/class.toml",
        "",
    );
    assert_eq!(neighbors(), mirrored);
    let replacement = format!("{product}/file.toml");
    repo.write(&replacement, "[metadata]\nrule_id='local-file'");
    assert_eq!(
        neighbors(),
        [replacement, format!("{mirror}/class.toml")].into()
    );
}

#[test]
fn checklist_category_matches_only_applicable_members_of_a_shared_folder() {
    let repo = Repo::backend_and_app();
    repo.write(
        "product/compliance/_cross_target.md",
        "# Shared checks\n| Rule ID | Test |\n|---|---|\n| audit | Review logs |",
    );
    for (target, category) in [("app", "mobile"), ("rust-backend", "server")] {
        repo.write(
            &format!("stack/_cross_target/design-rules/audit/{target}.toml"),
            &format!("[metadata]\nbinds=['{target}']\ncategory='{category}'"),
        );
    }
    let cache = GraphCache::default();
    for category in ["mobile", "server"] {
        let filter = TaskPackFilter {
            task: "audit",
            target: Some("app"),
            category: Some(category),
            ..Default::default()
        };
        let pack = bounded(cache.pack(&repo.0, &filter).unwrap(), DEFAULT_BYTES);
        if category == "mobile" {
            assert_eq!(pack["compliance"][0]["rule_id"], "audit");
            assert_eq!(pack["compliance"][0]["category"], "Shared checks");
        } else {
            assert_eq!(pack["compliance"], json!([]), "{pack}");
        }
    }
}

#[test]
fn checklist_folders_use_path_membership_explicit_id_precedence_and_shared_bindings() {
    let repo = Repo::backend_and_app();
    let checklist = "product/compliance/app.md";
    repo.write(
        checklist,
        "| Rule ID | Test |
|---|---|
| conventions (group) | Local members |
| audit | Shared members |
| priority | Explicit ID |
| hidden | Inactive members |",
    );
    for (path, meta) in [
        (
            "stack/app/design-rules/outer/conventions/a.toml",
            "category='other'",
        ),
        (
            "stack/app/design-rules/outer/conventions/nested/b.toml",
            "rule_id='b-id'",
        ),
        (
            "product/overrides/app/design-rules/conventions/c.toml",
            "rule_id='c-id'",
        ),
        (
            "stack/app/design-rules/unrelated.toml",
            "category='conventions'",
        ),
        ("stack/app/design-rules/priority/shadowed.toml", ""),
        (
            "stack/_cross_target/design-rules/policy.toml",
            "rule_id='priority'",
        ),
        (
            "stack/_cross_target/design-rules/audit/visible.toml",
            "binds=['app']",
        ),
        (
            "stack/_cross_target/design-rules/audit/backend.toml",
            "binds=['rust-backend']",
        ),
        (
            "stack/_cross_target/design-rules/hidden/inactive.toml",
            "binds=['inactive']",
        ),
    ] {
        repo.write(path, &format!("[metadata]\n{meta}"));
    }
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        paths: &[checklist],
        ..Default::default()
    };
    let impact = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(
        impact["affected_rules"],
        json!([
            {"path":"_cross_target/design-rules/audit/visible.toml","provenance":"Derived"},
            {"path":"_cross_target/design-rules/policy.toml","provenance":"Derived"},
            {"path":"app/design-rules/outer/conventions/a.toml","provenance":"Derived"},
            {"path":"app/design-rules/outer/conventions/nested/b.toml","provenance":"Derived"},
            {"path":"product/overrides/app/design-rules/conventions/c.toml","provenance":"Derived"}
        ])
    );
    assert_eq!(
        cache
            .snapshot(&repo.0)
            .unwrap()
            .target_resource("app")
            .unwrap()["compliance_count"],
        3
    );
}

fn assert_document_citations(text: &str, expected: &[&str], unresolved: usize) {
    for folder in [
        "design-rules",
        "folder-structures",
        "code-structures",
        "comment-structures",
    ] {
        let repo = Repo::backend_and_app();
        repo.write(&format!("stack/{BASE_RULE}"), "");
        repo.write(PRICE_CONTRACT, "");
        let source = format!("app/{folder}/item.toml");
        repo.write(&format!("stack/{source}"), text);
        let cache = GraphCache::default();
        let path = format!(".code-generation-config/stack/{source}");
        let review = bounded(
            cache.check_file(&repo.0, &path, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        if unresolved == 0 {
            assert_eq!(review["findings"], json!([]), "{text}: {review}");
        } else {
            assert_eq!(
                review["findings"][0]["code"], "unresolved_rule",
                "{text}: {review}"
            );
        }
        assert_eq!(
            review["warnings"].as_array().unwrap().len(),
            unresolved,
            "{text}: {review}"
        );
        let arch = cache.snapshot(&repo.0).unwrap();
        let citations: Vec<_> = arch
            .graph
            .edges(arch.document_at(&source).unwrap())
            .filter(|edge| {
                edge.weight().provenance == Declared
                    && matches!(
                        edge.weight().relation,
                        Relation::MustRead | Relation::InheritsFrom
                    )
            })
            .map(|edge| arch.graph[edge.target()].path.as_str())
            .collect();
        assert_eq!(citations, expected, "{source}: {text}");
    }
}

#[cfg(unix)]
#[test]
fn document_citations_do_not_treat_backslashes_as_separators() {
    for key in ["must_read", "inherit_from"] {
        for reference in [
            r".code-generation-config/stack/app/design-rules/common\base.toml",
            r".code-generation-config\stack\app\design-rules\common\base.toml",
            r"..\design-rules\common\base.toml",
        ] {
            assert_document_citations(&format!("{key}='{reference}'"), &[], 1);
        }
        assert_document_citations(
            &format!("{key}='.code-generation-config/stack/{BASE_RULE}'"),
            &[BASE_RULE],
            0,
        );
    }
    assert_document_citations(
        r"data.price='.code-generation-config/product/contracts\billing\price.toml'",
        &[],
        1,
    );
}

#[test]
fn document_citations_reject_rooted_anchor_tails() {
    for key in ["must_read", "data.price"] {
        assert_document_citations(
            &format!("{key}='.code-generation-config//../{PRICE_CONTRACT}'"),
            &[],
            1,
        );
        assert_document_citations(
            &format!("{key}='.code-generation-config/stack/../{PRICE_CONTRACT}'"),
            &[PRICE_CONTRACT],
            0,
        );
    }
    assert_document_citations(
        &format!("inherit_from='.code-generation-config//{BASE_RULE}'"),
        &[],
        1,
    );
    assert_document_citations(
        &format!("inherit_from='.code-generation-config/stack/../stack/{BASE_RULE}'"),
        &[BASE_RULE],
        0,
    );
}

#[test]
fn document_citations_report_non_strings_and_keep_valid_entries() {
    for key in ["must_read", "inherit_from"] {
        assert_document_citations(&format!("{key}=42"), &[], 1);
        assert_document_citations(
            &format!("{key}=[false, '.code-generation-config/{BASE_RULE}', 42]"),
            &[BASE_RULE],
            2,
        );
    }
}

#[test]
fn data_requires_a_single_nonempty_path() {
    let path = format!("'.code-generation-config/{PRICE_CONTRACT}'");
    for value in [
        "42",
        "'  '",
        "[]",
        &format!("[{path}]"),
        &format!("[false, {path}, 42]"),
    ] {
        assert_document_citations(&format!("[data]\nprice={value}"), &[], 1);
    }
    assert_document_citations(&format!("[data]\nprice={path}"), &[PRICE_CONTRACT], 0);
}

#[test]
fn document_citations_reject_shorthand_roots() {
    for key in ["must_read", "inherit_from"] {
        for path in [
            BASE_RULE,
            &format!("stack/{BASE_RULE}"),
            "design-rules/common/base.toml",
        ] {
            assert_document_citations(&format!("{key}='{path}'"), &[], 1);
        }
        assert_document_citations(
            &format!("{key}='../design-rules/common/base.toml'"),
            &[BASE_RULE],
            0,
        );
    }
    assert_document_citations(&format!("must_read='{PRICE_CONTRACT}'"), &[], 1);
}

#[test]
fn document_citations_require_a_toml_suffix_before_normalization() {
    for key in ["must_read", "inherit_from"] {
        for suffix in ["/", "/."] {
            assert_document_citations(
                &format!("{key}='.code-generation-config/stack/{BASE_RULE}{suffix}'"),
                &[],
                1,
            );
            assert_document_citations(
                &format!("{key}='../design-rules/common/base.toml{suffix}'"),
                &[],
                1,
            );
        }
    }
}

#[test]
fn malformed_contract_bindings_report_the_field_and_keep_valid_targets() {
    let repo = Repo::backend_and_app();
    let cache = GraphCache::default();
    let path = "product/contracts/price.toml";
    for (bindings, relation, location, consumers) in [
        ("producer=42", "Produces", "producer", json!([])),
        (
            "consumers=['app',42]",
            "Consumes",
            "consumers[1]",
            json!(["app"]),
        ),
    ] {
        repo.write(path, bindings);
        let review = bounded(
            cache
                .check_file(
                    &repo.0,
                    &format!(".code-generation-config/{path}"),
                    DEFAULT_BYTES,
                )
                .unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(
            review["findings"][0]["code"], "unresolved_target",
            "{review}"
        );
        assert_eq!(
            review["warnings"],
            json!([format!("unresolved {relation} in {path}: {location}")])
        );
        let graph = cache.snapshot(&repo.0).unwrap();
        let contract = graph.contract_resource("price").unwrap();
        assert_eq!(contract["producers"], json!([]));
        assert_eq!(contract["consumers"], consumers);
    }
}

#[test]
fn data_references_report_invalid_destinations_and_missing_metadata() {
    let repo = Repo::backend_and_app();
    let rule = "app/design-rules/data.toml";
    let outside = "../../../../product/contracts/price.toml";
    let feature = ".code-generation-config/product/features/scope.toml";
    let missing = ".code-generation-config/product/overrides/app/design-rules/local.toml";
    repo.write("product/contracts/price.toml", "");
    repo.write(
        &format!("stack/{rule}"),
        &format!("[data]\nprice='{outside}'\nfeature='{feature}'\nlocal='{missing}'\nempty=''\ninvalid=42"),
    );
    let cache = GraphCache::default();
    let graph = cache.snapshot(&repo.0).unwrap();
    for reference in [outside, feature, missing, "[data] empty", "[data] invalid"] {
        assert!(
            graph
                .warnings
                .contains(&format!("unresolved MustRead in {rule}: {reference}")),
            "{:?}",
            graph.warnings
        );
    }
    repo.write("product/features/scope.toml", "");
    let present = cache.snapshot(&repo.0).unwrap();
    assert_ne!(present.snapshot_id, graph.snapshot_id);
    assert_eq!(present.warnings.len(), 4);
    assert!(
        !present
            .warnings
            .iter()
            .any(|warning| warning.contains(feature))
    );
}

#[test]
fn impact_honors_binds_contract_roles_and_inferred_paths() {
    let repo = Repo::new();
    repo.write(
        "stack/_cross_target/design-rules/global.toml",
        "[metadata]\nbinds=['api','app','_cross_target','inactive']",
    );
    repo.write(
        "product/contracts/other.toml",
        "[contract]\nid='wire-v2'\nproducer='api'\nconsumer='app'",
    );
    repo.write("product/contracts/api-inferred.toml", "");
    let cache = GraphCache::default();
    let run = |filter: ImpactFilter<'_>, depth, max| {
        bounded(cache.impact(&repo.0, &filter, depth, max).unwrap(), max)
    };
    let all = run(
        ImpactFilter {
            rule: Some("_cross_target/design-rules/global.toml"),
            ..Default::default()
        },
        1,
        DEFAULT_BYTES,
    );
    assert_eq!(all["affected_targets"].as_array().unwrap().len(), 3);
    assert!(
        all["affected_targets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["role"] == "governed" && v["provenance"] == "Declared")
    );
    let narrow = run(
        ImpactFilter {
            rule: Some("_cross_target/design-rules/shared.toml"),
            ..Default::default()
        },
        2,
        DEFAULT_BYTES,
    );
    assert_eq!(
        narrow["affected_targets"],
        json!([{"target":"api","role":"governed","provenance":"Declared"}])
    );
    let by_id = run(
        ImpactFilter {
            contract: Some("wire-v2"),
            ..Default::default()
        },
        1,
        DEFAULT_BYTES,
    );
    let by_path = run(
        ImpactFilter {
            paths: &["product/contracts/other.toml"],
            ..Default::default()
        },
        1,
        DEFAULT_BYTES,
    );
    assert_eq!(by_id, by_path);
    assert_eq!(
        by_id["affected_targets"],
        json!([
            {"target":"api","role":"producer","provenance":"Declared"},
            {"target":"app","role":"consumer","provenance":"Declared"}
        ])
    );
    let advisory = run(
        ImpactFilter {
            paths: &["api/src/new.rs"],
            ..Default::default()
        },
        4,
        DEFAULT_BYTES,
    );
    assert_eq!(advisory["declared_impacts"], json!([]));
    assert!(
        advisory["advisory_impacts"]
            .to_string()
            .contains("api-inferred.toml")
    );
    assert!(
        advisory["advisory_impacts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["provenance"] == "Inferred")
    );
    let mixed = run(
        ImpactFilter {
            contract: Some("loans"),
            paths: &["api/src/new.rs"],
            ..Default::default()
        },
        3,
        DEFAULT_BYTES,
    );
    assert!(
        mixed["declared_impacts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["provenance"] != "Inferred")
    );
    assert!(!mixed["affected_targets"].to_string().contains("unknown"));
    let same_depth = run(
        ImpactFilter {
            paths: &["api/src/new.rs", "backend/foo.rs"],
            ..Default::default()
        },
        2,
        DEFAULT_BYTES,
    );
    assert_eq!(same_depth["affected_targets"][0]["provenance"], "Declared");
    assert_eq!(same_depth["affected_rules"][0]["provenance"], "Declared");
}

#[test]
fn impact_keeps_the_shorter_rule_path_when_a_source_owner_is_also_seeded() {
    let repo = Repo::backend_and_app();
    let start = "rust-backend/design-rules/start.toml";
    let bridge = "rust-backend/design-rules/bridge.toml";
    let end = "app/design-rules/end.toml";
    repo.write(&format!("stack/{start}"), "must_read='bridge.toml'");
    repo.write(
        &format!("stack/{bridge}"),
        &format!("must_read='.code-generation-config/stack/{end}'"),
    );
    repo.write(&format!("stack/{end}"), "");
    let cache = GraphCache::default();
    let checklist = "product/compliance/rust-backend.md";
    repo.write(
        checklist,
        "| ID | Test |\n|---|---|\n| bridge | Verify bridge |",
    );
    for paths in [
        &[start][..],
        &[start, "backend/foo.rs"],
        &[checklist, "backend/foo.rs"],
    ] {
        let filter = ImpactFilter {
            paths,
            ..Default::default()
        };
        let result = bounded(
            cache.impact(&repo.0, &filter, 2, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        let hits = result["declared_impacts"].as_array().unwrap();
        // The checklist path still reaches the end when the stronger path
        // from the source owner uses the entire depth budget at the bridge.
        let (bridge_depth, end_evidence) = if paths[0] == start {
            (1, "Declared")
        } else {
            (2, "Derived")
        };
        for (path, depth, evidence) in [(bridge, bridge_depth, "Declared"), (end, 2, end_evidence)]
        {
            let hit = hits.iter().find(|hit| hit["path"] == path).unwrap();
            assert_eq!(hit["depth"], depth, "{result}");
            assert_eq!(hit["provenance"], evidence);
        }
    }
}

#[test]
fn impact_keeps_the_strongest_path_within_each_depth_limit() {
    let repo = Repo::backend_and_app();
    let start = "rust-backend/design-rules/start.toml";
    let last = "app/design-rules/last.toml";
    repo.write(&format!("stack/{start}"), "must_read='bridge.toml'");
    repo.write(
        "stack/rust-backend/design-rules/bridge.toml",
        "must_read='next.toml'",
    );
    repo.write(
        "stack/rust-backend/design-rules/next.toml",
        &format!("must_read='.code-generation-config/stack/{last}'"),
    );
    repo.write(&format!("stack/{last}"), "");
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        paths: &[start, "app/readme.kt"],
        ..Default::default()
    };
    for limit in 2..=4 {
        let result = bounded(
            cache
                .impact(&repo.0, &filter, limit, DEFAULT_BYTES)
                .unwrap(),
            DEFAULT_BYTES,
        );
        let impacts = |field: &str| {
            result[field]
                .as_array()
                .unwrap()
                .iter()
                .filter(|hit| {
                    hit["path"] == last || hit["target"] == "app" && hit["role"] == "governed"
                })
                .map(|hit| {
                    (
                        hit["kind"].as_str().unwrap(),
                        hit["provenance"].as_str().unwrap(),
                        hit["depth"].as_u64().unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let mut declared = vec![];
        let mut advisory = vec![];
        if limit >= 3 {
            declared.push(("rule", "Declared", 3));
        } else {
            advisory.push(("rule", "Inferred", 2));
        }
        if limit == 4 {
            declared.insert(0, ("target", "Declared", 4));
        } else if limit == 3 {
            advisory.push(("target", "Inferred", 3));
        }
        assert_eq!(impacts("declared_impacts"), declared, "{result}");
        assert_eq!(impacts("advisory_impacts"), advisory, "{result}");
    }
}

#[test]
fn impact_depth_limits_cycles_and_citations_with_exact_budgets() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        rule: Some("api/design-rules/a.toml"),
        ..Default::default()
    };
    let run = |depth, max| bounded(cache.impact(&repo.0, &filter, depth, max).unwrap(), max);
    for depth in 1..=4 {
        let v = run(depth, DEFAULT_BYTES);
        assert_eq!(
            v["affected_rules"].as_array().unwrap().len(),
            (depth + 1).min(4)
        );
        assert_eq!(v["affected_templates"].as_array().unwrap().len(), 1);
        assert_eq!(v, run(depth, DEFAULT_BYTES));
    }
    assert_eq!(run(4, 1024)["budget"]["truncated"], true);
    assert!(
        cache
            .impact(&repo.0, &ImpactFilter::default(), 2, DEFAULT_BYTES)
            .is_err()
    );
    for depth in [0, 5] {
        assert!(
            cache
                .impact(&repo.0, &filter, depth, DEFAULT_BYTES)
                .is_err()
        );
    }
}

#[test]
fn snapshot_views_keep_scope_precedence_and_binding_evidence() {
    let repo = Repo::new();
    repo.write("product/contracts/app-new.toml", "");
    let cache = GraphCache::default();
    let pack = repo.pack(&cache, MAX_BYTES);
    let graph = cache.snapshots().pop().unwrap();
    let summary = graph.summary();
    assert_eq!(summary["snapshot_id"], pack["snapshot_id"]);
    assert_eq!(summary["inherit_cycles"], 2);
    assert!(
        summary["warnings"]
            .to_string()
            .contains("inherit_from cycle")
    );
    assert_eq!(summary["contracts"], json!(["app-new", "loans"]));
    let api = graph.target_resource("api").unwrap();
    assert_eq!(api["roots"], json!(["backend"]));
    assert_eq!(api["precedence"], json!([ARBITER, "api"]));
    assert_eq!(api["rules"][0]["target"], ARBITER);
    assert_eq!(api["rules"][1]["target"], "api");
    assert_eq!(api["templates"][0]["path"], "api/code-structures/item.toml");
    assert_eq!(api["compliance_count"], 1);
    assert_eq!(api["contracts"], json!(["loans"]));
    let app = graph.target_resource("app").unwrap();
    assert_eq!(app["rules"], json!([]));
    assert_eq!(app["contracts"], json!(["loans"]));
    assert!(graph.target_resource("disabled").is_none());
    let loans = graph.contract_resource("loans").unwrap();
    assert_eq!(loans["producers"], json!(["api"]));
    assert_eq!(loans["consumers"], json!(["app"]));
    assert_eq!(
        loans["bindings"],
        json!([
            {"target":"api","role":"producer","provenance":"declared"},
            {"target":"app","role":"consumer","provenance":"declared"}
        ])
    );
    assert_eq!(loans["provenance"], "declared");
    let inferred = graph.contract_resource("app-new").unwrap();
    assert_eq!(inferred["producers"], json!(["app"]));
    assert_eq!(inferred["provenance"], "inferred");
}

#[test]
fn contract_resource_names_are_unique_safe_and_resolve_to_their_documents() {
    let repo = Repo::new();
    repo.write("product/contracts/second.toml", "id='loans'");
    repo.write("product/contracts/third.toml", "id='../loans'");
    repo.write("product/contracts/duplicate.toml", "id='same'");
    repo.write("product/contracts/other.toml", "id='same'");
    repo.write("product/contracts/fourth.toml", "id='~1'");
    repo.write("product/contracts/billing/market.toml", "");
    repo.write("product/contracts/market.toml", "");
    repo.write("product/contracts/billing/rates.toml", "");
    repo.write("product/contracts/orders/rates.toml", "");
    let cache = GraphCache::default();
    repo.pack(&cache, MAX_BYTES);
    let graph = cache.snapshots().pop().unwrap();
    let mut paths = BTreeSet::new();
    for name in graph.contract_names() {
        assert!(dir::component_problem(name).is_none());
        let item = graph.contract_resource(name).unwrap();
        assert!(paths.insert(item["path"].as_str().unwrap().to_owned()));
    }
    assert_eq!(paths.len(), 10);
    assert_eq!(graph.contract_index("market"), None);
    assert_eq!(graph.contract_index("rates"), None);
    for path in ["market", "billing/market", "billing/rates", "orders/rates"] {
        let document = format!("product/contracts/{path}.toml");
        assert_eq!(
            graph.contract_index(&document),
            graph.document_at(&document)
        );
    }
    assert_eq!(
        graph.contract_resource("market").unwrap()["path"],
        "product/contracts/market.toml"
    );
    assert_eq!(
        graph.contract_resource("loans").unwrap()["path"],
        "product/contracts/second.toml"
    );
    assert_eq!(
        graph.contract_resource("same").unwrap()["path"],
        "product/contracts/duplicate.toml"
    );
    assert!(
        graph
            .warnings
            .iter()
            .any(|w| w.contains("ambiguous contract ID 'same'"))
    );
    assert!(graph.contract_resource("../loans").is_none());
}

#[test]
fn reloading_identical_content_refreshes_a_single_snapshot_slot() {
    let repo = Repo::new();
    let other = Repo::new();
    let cache = GraphCache::default();
    let first = repo.pack(&cache, MAX_BYTES);
    let mut ids = vec![first["snapshot_id"].clone()];
    for i in 1..MAX_SNAPSHOTS {
        repo.write("product/contracts/new.toml", &format!("id='name{i}'"));
        ids.push(repo.pack(&cache, MAX_BYTES)["snapshot_id"].clone());
    }
    let refreshed = other.pack(&cache, MAX_BYTES);
    assert_eq!(refreshed["snapshot_id"], first["snapshot_id"]);
    assert_eq!(cache.snapshots().len(), MAX_SNAPSHOTS);
    repo.write("product/contracts/new.toml", "id='last'");
    repo.pack(&cache, MAX_BYTES);
    let snapshots = cache.snapshots();
    assert_eq!(snapshots.len(), MAX_SNAPSHOTS);
    assert!(!snapshots.iter().any(|g| ids[1] == g.snapshot_id));
    let saved = snapshots.iter().find(|g| ids[0] == g.snapshot_id).unwrap();
    assert_eq!(saved.summary()["repo_dir"], refreshed["repo_dir"]);
}

#[test]
fn resource_access_refreshes_the_oldest_snapshot_before_eviction() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    let mut ids = Vec::new();
    for i in 0..MAX_SNAPSHOTS {
        repo.write("product/contracts/new.toml", &format!("id='name{i}'"));
        ids.push(cache.snapshot(&repo.0).unwrap().snapshot_id.clone());
    }
    assert!(cache.resource_snapshot(&ids[0]).is_some());
    repo.write("product/contracts/new.toml", "id='last'");
    cache.snapshot(&repo.0).unwrap();
    assert!(cache.resource_snapshot(&ids[0]).is_some());
    assert!(cache.resource_snapshot(&ids[1]).is_none());
    assert_eq!(cache.snapshots().len(), MAX_SNAPSHOTS);
}

#[test]
fn declared_ids_outrank_nested_stems_but_filenames_select_the_file() {
    let repo = Repo::backend_and_app();
    let billing = "product/contracts/billing/invoice.toml";
    let orders = "product/contracts/orders/purchase.toml";
    repo.write(billing, "id='billing'");
    repo.write(orders, "id='invoice'");
    let graph = GraphCache::default().snapshot(&repo.0).unwrap();
    assert_eq!(graph.contract_index("invoice"), graph.document_at(orders));
    assert_eq!(
        graph.contract_index("invoice.toml"),
        graph.document_at(billing)
    );
    assert_eq!(graph.contract_index("billing"), graph.document_at(billing));
    assert_eq!(graph.contract_index("purchase"), graph.document_at(orders));
    assert!(
        graph
            .contract_index("product/contracts/invoice.toml")
            .is_none()
    );
}

#[test]
fn contract_ids_win_over_stems_but_paths_select_the_named_file() {
    let repo = Repo::new();
    repo.write(
        "product/contracts/wire.toml",
        "id='billing'\nproducer='app'",
    );
    repo.write(
        "product/contracts/invoice.toml",
        "id='wire'\nproducer='api'",
    );
    repo.write("product/product.toml", "[targets]\nactive=['api','app']\n[targets.app]\nconsumes=['wire']\n[targets.api]\nconsumes=['wire.toml']");
    let cache = GraphCache::default();
    let graph = cache.snapshot(&repo.0).unwrap();
    let wire = graph.contract_resource("wire").unwrap();
    assert_eq!(wire["path"], "product/contracts/invoice.toml");
    assert_eq!(wire["producers"], json!(["api"]));
    assert_eq!(wire["consumers"], json!(["app"]));
    let billing = graph.contract_resource("billing").unwrap();
    assert_eq!(billing["path"], "product/contracts/wire.toml");
    assert_eq!(billing["consumers"], json!(["api"]));
    let impact = |name: &str| {
        let filter = ImpactFilter {
            contract: Some(name),
            ..Default::default()
        };
        bounded(
            cache.impact(&repo.0, &filter, 1, MAX_BYTES).unwrap(),
            MAX_BYTES,
        )
    };
    let by_id = impact("wire");
    assert!(
        by_id["warnings"]
            .to_string()
            .contains("ambiguous contract 'wire'")
    );
    assert_eq!(by_id["seeds"][0], wire["path"]);
    assert_eq!(
        by_id["affected_targets"][0],
        json!({"target":"api","role":"producer","provenance":"Declared"})
    );
    assert_eq!(by_id, impact("invoice"));
    for name in [
        "billing",
        "wire.toml",
        "./wire",
        "product/contracts/wire",
        ".code-generation-config/product/contracts/wire.toml",
    ] {
        assert_eq!(impact(name)["seeds"][0], billing["path"]);
    }
}

#[test]
fn same_path_override_keeps_a_single_rule_only_for_matching_ids_and_bindings() {
    let repo = Repo::new();
    let path = "product/overrides/_cross_target/design-rules/shared.toml";
    let cache = GraphCache::default();
    for (id, binds, count) in [
        ("shared", "'api','inactive'", 1),
        ("different", "'api'", 2),
        ("shared", "'app'", 2),
    ] {
        repo.write(
            path,
            &format!("[metadata]\nrule_id='{id}'\nbinds=[{binds}]"),
        );
        let graph = cache.snapshot(&repo.0).unwrap();
        let original = graph
            .document_at("_cross_target/design-rules/shared.toml")
            .unwrap();
        let product = graph.document_at(path).unwrap();
        assert_eq!(original == product, count == 1);
        assert_eq!(
            graph
                .graph
                .node_weights()
                .filter(|n| n.kind == Kind::Rule && n.target == ARBITER)
                .count(),
            count
        );
        if count == 1 {
            assert_eq!(
                graph.target_resource("api").unwrap()["rules"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|n| n["target"] == ARBITER)
                    .count(),
                1
            );
        }
    }
}

#[test]
fn folder_structures_connect_rules_layouts_and_active_overrides() {
    let repo = Repo::backend_and_app();
    let rule = "app/design-rules/formatting.toml";
    let layout = "app/folder-structures/presentation/formatting.toml";
    let base = "app/folder-structures/base.toml";
    let local = "product/overrides/app/folder-structures/presentation/formatting.toml";
    let contract = "product/contracts/market.toml";
    repo.write(
        &format!("stack/{rule}"),
        &format!("must_read='.code-generation-config/stack/{layout}'"),
    );
    repo.write(&format!("stack/{base}"), "");
    repo.write(
        &format!("stack/{layout}"),
        &format!(
            "[links]\ninherit_from='../base.toml'\nmust_read='.code-generation-config/{local}'"
        ),
    );
    repo.write(
        local,
        "[metadata]\nrule_id='formatting'\n[data]\nmarket='../../../../contracts/market.toml'",
    );
    repo.write(contract, "");
    repo.write(
        "product/overrides/_cross_target/folder-structures/unused.toml",
        "[metadata]\nbinds=['inactive']\n[data]\nbad='missing.toml'",
    );
    let cache = GraphCache::default();
    let graph = cache.snapshot(&repo.0).unwrap();
    assert!(graph.warnings.is_empty(), "{:?}", graph.warnings);
    for (from, to, relation) in [
        (rule, layout, Relation::MustRead),
        (layout, base, Relation::InheritsFrom),
        (layout, local, Relation::MustRead),
        (local, contract, Relation::MustRead),
    ] {
        assert!(
            graph
                .graph
                .edges_connecting(
                    graph.document_at(from).unwrap(),
                    graph.document_at(to).unwrap(),
                )
                .any(|edge| edge.weight().relation == relation
                    && edge.weight().provenance == Declared),
            "{from} -> {to}"
        );
    }
    let filter = ImpactFilter {
        contract: Some(contract),
        ..Default::default()
    };
    let reverse = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(
        reverse["affected_folder_structures"],
        json!([{"path":local,"provenance":"Declared"}])
    );
    assert_eq!(
        reverse["affected_rules"],
        reverse["affected_folder_structures"]
    );
}

#[test]
fn citations_resolve_only_relative_to_the_declaration_or_explicit_anchor() {
    let repo = Repo::backend_and_app();
    let rule = "_cross_target/design-rules/index.toml";
    let siblings = [
        "product/feature-scope.toml",
        "stack/feature-scope.toml",
        "design-rules/feature-scope.toml",
        "nested/design-rules/feature-scope.toml",
        "app/design-rules/item.toml",
        "product/overrides/app/design-rules/shadowed.toml",
    ];
    let local = "product/overrides/app/design-rules/local.toml";
    repo.write(
        &format!("stack/{rule}"),
        &format!(
            "must_read=['{}','.code-generation-config/{local}']",
            siblings.join("','")
        ),
    );
    for path in siblings {
        repo.write(&format!("stack/_cross_target/design-rules/{path}"), "");
    }
    repo.write(local, "");
    repo.write("product/overrides/app/design-rules/shadowed.toml", "");
    repo.write("stack/app/design-rules/item.toml", "");
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        rule: Some(rule),
        ..Default::default()
    };
    let result = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(result["warnings"], json!([]));
    let rules = result["affected_rules"].as_array().unwrap();
    assert_eq!(rules.len(), siblings.len() + 2, "{result}");
    for path in [rule, local] {
        assert!(rules.iter().any(|r| r["path"] == path), "{result}");
    }
    for sibling in siblings {
        let path = format!("_cross_target/design-rules/{sibling}");
        assert!(rules.iter().any(|r| r["path"] == path), "{result}");
    }
    let sibling = "app/design-rules/item.toml";
    fs::remove_file(
        repo.0
            .join(".code-generation-config/stack/_cross_target/design-rules")
            .join(sibling),
    )
    .unwrap();
    let graph = cache.snapshot(&repo.0).unwrap();
    assert_eq!(
        graph.warnings,
        [format!("unresolved MustRead in {rule}: {sibling}")]
    );
    assert!(
        graph
            .graph
            .find_edge(
                graph.document_at(rule).unwrap(),
                graph.document_at(sibling).unwrap()
            )
            .is_none()
    );
}

#[test]
fn citations_to_inactive_rules_resolve_without_traversal() {
    let repo = Repo::backend_and_app();
    repo.write("product/product.toml", "[targets]\nactive=['rust-backend']");
    let dir = "_cross_target/design-rules/contracts";
    let rule = format!("{dir}/error-code-registry.toml");
    repo.write(
        &format!("stack/{rule}"),
        &format!(
            "must_read=['.code-generation-config/stack/{dir}/c-abi-contract.toml']\ninherit_from='uniffi-contract.toml'"
        ),
    );
    for name in ["c-abi-contract", "uniffi-contract"] {
        repo.write(
            &format!("stack/{dir}/{name}.toml"),
            "[metadata]\nbinds=['rust-sdk']",
        );
    }
    let cache = GraphCache::default();
    let review = bounded(
        cache
            .check_file(
                &repo.0,
                &format!(".code-generation-config/stack/{rule}"),
                DEFAULT_BYTES,
            )
            .unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(review["warnings"], json!([]));
    assert_eq!(review["findings"], json!([]));
    assert_eq!(review["rules"][0]["path"], rule);
    let filter = ImpactFilter {
        rule: Some(&rule),
        ..Default::default()
    };
    let impact = bounded(
        cache.impact(&repo.0, &filter, 4, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(
        impact["affected_rules"],
        json!([{"path": rule, "provenance": "Declared"}])
    );
}

#[test]
fn comment_template_inheritance_respects_filtered_and_inactive_targets() {
    let repo = Repo::backend_and_app();
    repo.write("product/product.toml", "[targets]\nactive=['rust-backend']");
    let template = "rust-backend/comment-structures/item.toml";
    let active = "rust-backend/design-rules/parent.toml";
    let inactive = "app/design-rules/other.toml";
    let filtered = "_cross_target/design-rules/mobile.toml";
    repo.write(&format!("stack/{active}"), "");
    repo.write(&format!("stack/{inactive}"), "");
    repo.write(&format!("stack/{filtered}"), "[metadata]\nbinds=['app']");
    repo.write(&format!("stack/{template}"), &format!(
        "[[sections]]\ninherit_from='../design-rules/parent.toml'\nmust_read=['../../{inactive}','../../{filtered}']"
    ));
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        paths: &[template],
        ..Default::default()
    };
    let result = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(result["warnings"], json!([]));
    assert_eq!(
        result["affected_rules"],
        json!([{"path":active, "provenance":"Declared"}])
    );
}

#[test]
fn inactive_target_citations_track_existence_without_adding_nodes() {
    let repo = Repo::backend_and_app();
    repo.write("product/product.toml", "[targets]\nactive=['rust-backend']");
    let inactive = "app/design-rules/layout.toml";
    repo.write(
        "stack/rust-backend/design-rules/index.toml",
        &format!("inherit_from='../../{inactive}'"),
    );
    let cache = GraphCache::default();
    let missing = cache.snapshot(&repo.0).unwrap();
    assert_eq!(missing.warnings.len(), 1);
    assert!(missing.warnings[0].contains("unresolved InheritsFrom"));
    repo.write(&format!("stack/{inactive}"), "must_read='missing.toml'");
    let present = cache.snapshot(&repo.0).unwrap();
    assert!(present.warnings.is_empty(), "{:?}", present.warnings);
    assert_ne!(present.snapshot_id, missing.snapshot_id);
    assert!(present.graph.node_weights().all(|n| n.target != "app"));
    let file = repo.0.join(".code-generation-config/stack").join(inactive);
    fs::remove_file(&file).unwrap();
    assert_eq!(
        cache.snapshot(&repo.0).unwrap().snapshot_id,
        missing.snapshot_id
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            repo.0.join(".code-generation-config/product/product.toml"),
            file,
        )
        .unwrap();
        assert!(matches!(
            cache.snapshot(&repo.0),
            Err(HachiError::PathEscape(_))
        ));
    }
}

#[test]
fn product_metadata_citations_track_existence_without_adding_nodes() {
    let repo = Repo::backend_and_app();
    let rule = "product/overrides/app/design-rules/presentation/index.toml";
    let feature = "product/features/feature-scope.toml";
    let anchored = ".code-generation-config/product/features/feature-scope.toml";
    let relative = "../../../../features/feature-scope.toml";
    repo.write(
        rule,
        &format!(
            "must_read=['{anchored}','{relative}','.code-generation-config/product/product.toml']"
        ),
    );
    let cache = GraphCache::default();
    let missing = cache.snapshot(&repo.0).unwrap();
    assert_eq!(missing.warnings.len(), 2, "{:?}", missing.warnings);
    for reference in [anchored, relative] {
        assert!(
            missing
                .warnings
                .contains(&format!("unresolved MustRead in {rule}: {reference}"))
        );
    }
    repo.write(feature, "");
    let present = cache.snapshot(&repo.0).unwrap();
    assert!(present.warnings.is_empty(), "{:?}", present.warnings);
    assert_ne!(present.snapshot_id, missing.snapshot_id);
    assert_eq!(present.graph.node_count(), missing.graph.node_count());
    for path in [feature, "product/product.toml"] {
        assert!(present.document_at(path).is_none());
        let file = format!(".code-generation-config/{path}");
        assert!(present.ownership(&file, true).unwrap().targets.is_empty());
    }
    let file = repo.0.join(".code-generation-config").join(feature);
    fs::remove_file(&file).unwrap();
    assert_eq!(
        cache.snapshot(&repo.0).unwrap().snapshot_id,
        missing.snapshot_id
    );
    repo.write(feature, "");
    assert_eq!(
        cache.snapshot(&repo.0).unwrap().snapshot_id,
        present.snapshot_id
    );
    #[cfg(unix)]
    {
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink("../product.toml", file).unwrap();
        assert!(matches!(
            cache.snapshot(&repo.0),
            Err(HachiError::PathEscape(_))
        ));
    }
}

#[test]
fn config_must_reads_track_application_files_only() {
    let repo = Repo::backend_and_app();
    let rule = "product/overrides/app/design-rules/presentation/index.toml";
    let mode = ".code-generation-config/config/mode.toml";
    let project = "../../../../../config/project.toml";
    repo.write(
        rule,
        &format!("[cross_cutting]\nmust_read=['{mode}','{project}']"),
    );
    repo.write("config/project.toml", "");
    repo.write("config/mode.toml", "");
    let cache = GraphCache::default();
    let present = cache.snapshot(&repo.0).unwrap();
    assert!(present.warnings.is_empty(), "{:?}", present.warnings);
    assert!(present.document_at("config/mode.toml").is_none());

    fs::remove_file(repo.0.join(mode)).unwrap();
    let missing = cache.snapshot(&repo.0).unwrap();
    assert_ne!(missing.snapshot_id, present.snapshot_id);
    assert_eq!(
        missing.warnings,
        [format!("unresolved MustRead in {rule}: {mode}")]
    );
    repo.write("config/mode.toml", "");
    let restored = cache.snapshot(&repo.0).unwrap();
    assert_eq!(restored.snapshot_id, present.snapshot_id);
    assert!(restored.warnings.is_empty());

    repo.write(
        rule,
        r#"
must_read = [
    ".code-generation-config/stack/config/mode.toml",
    "../../../../../stack/config/project.toml",
]
inherit_from = ".code-generation-config/config/mode.toml"
"#,
    );
    let invalid = cache.snapshot(&repo.0).unwrap();
    assert_eq!(invalid.warnings.len(), 3, "{:?}", invalid.warnings);
}

#[test]
fn override_relative_stack_citations_reach_the_canonical_rule() {
    let repo = Repo::backend_and_app();
    let rule = "product/overrides/rust-backend/design-rules/domain/invoices.toml";
    let parent = "rust-backend/design-rules/domain/_domain_layer_rules.toml";
    repo.write(&format!("stack/{parent}"), "");
    repo.write(
        rule,
        &format!("inherit_from='../../../../../stack/{parent}'"),
    );
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        rule: Some(rule),
        ..Default::default()
    };
    let impact = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(impact["warnings"], json!([]));
    let rules = impact["affected_rules"].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    assert!(rules.iter().any(|r| r["path"] == parent));
    for prefix in ["../../../../../../stack", "../../../../../stack/.."] {
        repo.write(rule, &format!("inherit_from='{prefix}/{parent}'"));
        let escaped = cache.snapshot(&repo.0).unwrap();
        assert!(escaped.warnings[0].contains("unresolved InheritsFrom"));
    }
}

#[test]
fn absent_root_anchored_product_overrides_are_optional() {
    let repo = Repo::backend_and_app();
    let sources = [
        "stack/rust-backend/design-rules/index.toml",
        "product/overrides/rust-backend/design-rules/other.toml",
    ];
    let local = "product/overrides/rust-backend/design-rules/local.toml";
    let cache = GraphCache::default();
    for rule in sources {
        repo.write(rule, &format!("must_read='{local}'"));
        assert!(cache.snapshot(&repo.0).unwrap().warnings[0].contains("unresolved MustRead"));
        repo.write(
            rule,
            &format!("must_read='.code-generation-config/{local}'"),
        );
        let review = bounded(
            cache
                .check_file(
                    &repo.0,
                    &format!(".code-generation-config/{rule}"),
                    DEFAULT_BYTES,
                )
                .unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(review["warnings"], json!([]));
        assert_eq!(review["findings"], json!([]));
    }
    repo.write(local, "");
    let graph = cache.snapshot(&repo.0).unwrap();
    let to = graph.document_at(local).unwrap();
    for rule in sources {
        let from = graph.document_at(rel_below(rule, "stack")).unwrap();
        assert!(graph.graph.edges_connecting(from, to).any(|edge| {
            edge.weight().relation == Relation::MustRead && edge.weight().provenance == Declared
        }));
    }
}

#[test]
fn filtered_rule_paths_report_only_the_owner_without_expanding_it() {
    let repo = Repo::backend_and_app();
    repo.write("stack/_cross_target/design-rules/other.toml", "");
    let path = "stack/_cross_target/design-rules/desktop.toml";
    repo.write(path, "[metadata]\nbinds=['desktop']");
    let physical = format!(".code-generation-config/{path}");
    let cache = GraphCache::default();
    for selected in [physical.as_str(), path] {
        let filter = ImpactFilter {
            paths: &[selected],
            ..Default::default()
        };
        let impact = bounded(
            cache.impact(&repo.0, &filter, 4, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(
            impact["affected_targets"],
            json!([{"target": ARBITER, "role": "owner", "provenance": "Derived"}])
        );
        assert_eq!(impact["affected_rules"], json!([]));
        assert_eq!(impact["warnings"], json!([]));
    }
}

#[test]
fn matching_override_keeps_citations_relative_to_each_document() {
    let repo = Repo::new();
    let rule = "_cross_target/design-rules/verify.toml";
    let alias = format!("product/overrides/{rule}");
    let metadata = "[metadata]\nrule_id='verify'\nbinds=['api']";
    repo.write(
        &format!("stack/{rule}"),
        &format!("inherit_from='./parent.toml'\n{metadata}"),
    );
    repo.write(
        &alias,
        &format!("inherit_from='./parent.toml'\nmust_read=['.code-generation-config/stack/app/design-rules/other.toml','missing.toml']\n{metadata}"),
    );
    repo.write("stack/app/design-rules/other.toml", "");
    let parent = "_cross_target/design-rules/parent.toml";
    repo.write(&format!("stack/{parent}"), "[metadata]\nbinds=['api']");
    let local_parent = format!("product/overrides/{parent}");
    repo.write(&local_parent, "[metadata]\nrule_id='local'\nbinds=['api']");

    let cache = GraphCache::default();
    let impact = |path: &str| {
        let filter = ImpactFilter {
            rule: Some(path),
            ..Default::default()
        };
        bounded(
            cache.impact(&repo.0, &filter, 2, MAX_BYTES).unwrap(),
            MAX_BYTES,
        )
    };
    let result = impact(&alias);
    assert_eq!(result, impact(rule));
    let rules = result["affected_rules"].as_array().unwrap();
    for path in [rule, parent, &local_parent, "app/design-rules/other.toml"] {
        assert!(rules.iter().any(|r| r["path"] == path), "{result}");
    }
    assert!(
        result["affected_targets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["target"] == "app" && t["role"] == "governed")
    );
    assert!(
        result["warnings"]
            .as_array()
            .unwrap()
            .contains(&json!(format!(
                "unresolved MustRead in {alias}: missing.toml"
            )))
    );
    let path = format!(".code-generation-config/{alias}");
    let review = bounded(
        cache.check_file(&repo.0, &path, MAX_BYTES).unwrap(),
        MAX_BYTES,
    );
    assert!(
        review["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| {
                finding["code"] == "unresolved_rule"
                    && finding["message"] == format!("{rule} has unresolved references")
            })
    );
    assert_eq!(
        review["rules"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["path"] == rule || r["path"] == alias)
            .count(),
        1
    );
}

#[test]
fn checklist_governance_matches_across_pack_resource_and_file_review() {
    let repo = Repo::new();
    repo.write(
        "stack/_cross_target/design-rules/disabled.toml",
        "[metadata]\nbinds=['disabled']",
    );
    let checklist = "product/compliance/_cross_target.md";
    let cache = GraphCache::default();
    for id in [
        "shared",
        "shared (parity)",
        "**shared**",
        "_shared_",
        "__shared__ (parity)",
        "*`shared`*",
    ] {
        repo.write(checklist, &format!("| ID | Test |\n|---|---|\n| {id} | Verify isolation |\n| **disabled** (parity) | Verify isolation |\n| standalone | Verify isolation |"));
        for (target, file, expected) in [
            ("api", "backend/isolation.rs", true),
            ("app", "android/isolation.kt", false),
        ] {
            let filter = TaskPackFilter {
                task: "isolation",
                target: Some(target),
                ..Default::default()
            };
            let pack = bounded(cache.pack(&repo.0, &filter).unwrap(), DEFAULT_BYTES);
            let review = bounded(
                cache.check_file(&repo.0, file, DEFAULT_BYTES).unwrap(),
                DEFAULT_BYTES,
            );
            let resource = cache
                .snapshot(&repo.0)
                .unwrap()
                .target_resource(target)
                .unwrap();
            assert_eq!(
                resource["compliance_count"],
                if expected { 3 } else { 1 },
                "{id}"
            );
            for response in [pack, review] {
                let checks = response["compliance"].as_array().unwrap();
                let includes = |id: &str| checks.iter().any(|c| c["rule_id"] == id);
                assert_eq!(includes("shared"), expected, "{id}: {response}");
                assert!(!includes("disabled"));
                assert!(includes("standalone"));
            }
        }
        let filter = ImpactFilter {
            paths: &[checklist],
            ..Default::default()
        };
        let result = bounded(
            cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(
            result["affected_rules"][0]["path"],
            "_cross_target/design-rules/shared.toml"
        );
    }
}

#[test]
fn checklist_ids_prefer_declared_underscores_and_strip_code_span_annotations() {
    let repo = Repo::backend_and_app();
    let rule = "_cross_target/design-rules/shared.toml";
    repo.write(
        &format!("stack/{rule}"),
        "[metadata]\nrule_id='_shared_'\nbinds=['rust-backend']",
    );
    repo.write(
        "stack/_cross_target/design-rules/audit.toml",
        "[metadata]\nbinds=['rust-backend']",
    );
    repo.write(
        "stack/_cross_target/design-rules/plain.toml",
        "[metadata]\nrule_id='shared'\nbinds=['app']",
    );
    let checklist = "product/compliance/_cross_target.md";
    repo.write(
        checklist,
        "| Rule ID | Test |
|---|---|
| _shared_ | Verify isolation |
| **_shared_** | Verify isolation |
| `_shared_` | Verify isolation |
| `audit (parity)` | Verify isolation |
| audit (prod \\| staging) | Verify isolation \\| logging | Extra |
| **audit** (read \\| write) | Verify isolation |
| _audit (parity)_ | Verify isolation |
| __audit (parity)__ | Verify isolation |",
    );
    let cache = GraphCache::default();
    let graph = cache.snapshot(&repo.0).unwrap();
    for (target, file, count) in [
        ("rust-backend", "backend/main.rs", 8),
        ("app", "android/main.kt", 0),
    ] {
        assert_eq!(
            graph.target_resource(target).unwrap()["compliance_count"],
            count
        );
        let filter = TaskPackFilter {
            task: "isolation",
            target: Some(target),
            ..Default::default()
        };
        for text in [
            cache.pack(&repo.0, &filter).unwrap(),
            cache.check_file(&repo.0, file, DEFAULT_BYTES).unwrap(),
        ] {
            let result = bounded(text, DEFAULT_BYTES);
            assert_eq!(result["compliance"].as_array().unwrap().len(), count);
            if count > 0 {
                let mut ids: Vec<_> = result["compliance"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["rule_id"].as_str().unwrap())
                    .collect();
                ids.sort();
                assert_eq!(
                    ids,
                    [
                        "_shared_", "_shared_", "_shared_", "audit", "audit", "audit", "audit",
                        "audit"
                    ]
                );
                assert!(
                    result["compliance"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|row| row["summary"] == "Verify isolation | logging")
                );
            }
        }
    }
    let filter = ImpactFilter {
        paths: &[checklist],
        ..Default::default()
    };
    let result = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    let rules = result["affected_rules"].as_array().unwrap();
    assert_eq!(rules.len(), 2);
    for path in [rule, "_cross_target/design-rules/audit.toml"] {
        assert!(rules.iter().any(|r| r["path"] == path));
    }
}

#[test]
fn checklist_prefers_literal_escaped_pipes_in_shared_and_local_ids() {
    let repo = Repo::backend_and_app();
    let rule = "product/overrides/_cross_target/design-rules/shared.toml";
    repo.write(
        rule,
        "[metadata]\nrule_id='audit\\|prod'\nbinds=['rust-backend']",
    );
    repo.write(
        "stack/_cross_target/design-rules/plain.toml",
        "[metadata]\nrule_id='audit|prod'\nbinds=['app']",
    );
    repo.write(
        "stack/rust-backend/design-rules/local.toml",
        "[metadata]\nrule_id='local\\|id'",
    );
    repo.write(
        "product/compliance/_cross_target.md",
        "| Rule ID | Test |\n|---|---|\n| audit\\|prod | Check audit \\| logging |",
    );
    repo.write(
        "product/compliance/rust-backend.md",
        "| Rule ID | Test |\n|---|---|\n| local\\|id | Check local |\n| other\\|id | Check other |",
    );
    let cache = GraphCache::default();
    let graph = cache.snapshot(&repo.0).unwrap();
    assert_eq!(graph.target_resource("app").unwrap()["compliance_count"], 0);
    let filter = ImpactFilter {
        paths: &["product/compliance/_cross_target.md"],
        ..Default::default()
    };
    let impact = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(
        impact["affected_rules"],
        json!([{"path":rule,"provenance":"Derived"}])
    );
    let review = bounded(
        cache
            .check_file(&repo.0, "backend/audit.rs", DEFAULT_BYTES)
            .unwrap(),
        DEFAULT_BYTES,
    );
    let rows = review["compliance"].as_array().unwrap();
    assert!(
        rows.iter().any(
            |row| row["rule_id"] == "audit\\|prod" && row["summary"] == "Check audit | logging"
        )
    );
    for id in ["local\\|id", "other|id"] {
        assert!(rows.iter().any(|row| row["rule_id"] == id), "{review}");
    }
}

#[test]
fn product_overrides_govern_checks_in_every_rule_folder() {
    for folder in [
        "design-rules",
        "folder-structures",
        "code-structures",
        "comment-structures",
        CHECKLIST,
    ] {
        let repo = Repo::backend_and_app();
        let rule = format!("product/overrides/_cross_target/{folder}/nested/policy.toml");
        repo.write(&rule, "[metadata]\nrule_id='audit'\nbinds=['rust-backend']");
        let checklist = "product/compliance/_cross_target.md";
        repo.write(
            checklist,
            "| Rule ID | Test |\n|---|---|\n| audit | Check audit |",
        );
        let cache = GraphCache::default();
        let graph = cache.snapshot(&repo.0).unwrap();
        let backend = graph.target_resource("rust-backend").unwrap();
        assert_eq!(backend["rules"][0]["rule_id"], "audit", "{folder}");
        assert_eq!(backend["rules"][0]["binds"], json!(["rust-backend"]));
        assert_eq!(backend["compliance_count"], 1);
        if matches!(folder, "code-structures" | "comment-structures") {
            assert_eq!(backend["templates"][0]["path"], rule);
        }
        let app = graph.target_resource("app").unwrap();
        assert_eq!(app["compliance_count"], 0, "{folder}");
        assert_eq!(app["templates"], json!([]));
        assert_eq!(app["rules"], json!([]));
        let filter = ImpactFilter {
            paths: &[checklist],
            ..Default::default()
        };
        let result = bounded(
            cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(
            result["affected_rules"],
            json!([{"path":rule,"provenance":"Derived"}])
        );
        assert_eq!(
            graph.graph[graph.document_at(&rule).unwrap()].kind,
            Kind::Rule
        );
    }
}

#[test]
fn template_governance_requires_a_shared_active_binding() {
    let repo = Repo::backend_and_app();
    let folder = "product/overrides/_cross_target/code-structures";
    let audit = format!("{folder}/audit.toml");
    let mobile = format!("{folder}/mobile.toml");
    for (path, id, target) in [
        (&audit, "audit", "rust-backend"),
        (&mobile, "mobile", "app"),
    ] {
        repo.write(
            path,
            &format!(
                "[metadata]\nrule_id='{id}'\ncategory='logging'\nbinds=['{target}','inactive']"
            ),
        );
    }
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        rule: Some(&audit),
        ..Default::default()
    };
    for depth in 1..=3 {
        let impact = bounded(
            cache
                .impact(&repo.0, &filter, depth, DEFAULT_BYTES)
                .unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(
            impact["affected_templates"],
            json!([{"path":audit,"provenance":"Declared"}])
        );
        assert_eq!(
            impact["affected_rules"],
            json!([{"path":audit,"provenance":"Declared"}])
        );
        assert_eq!(
            impact["affected_targets"],
            json!([{"target":"rust-backend","role":"governed","provenance":"Declared"}])
        );
    }
}

#[test]
fn indented_tables_and_fence_examples_leave_only_the_real_checklist() {
    let repo = Repo::backend_and_app();
    for (id, target) in [("example", "app"), ("audit", "rust-backend")] {
        repo.write(
            &format!("stack/_cross_target/design-rules/{id}.toml"),
            &format!("[metadata]\nbinds=['{target}']"),
        );
    }
    let checklist = "product/compliance/_cross_target.md";
    let cache = GraphCache::default();
    for example in [
        "    | Rule ID | Test |\n    |---|---|\n    | example | Ignored |",
        "    ```markdown",
    ] {
        repo.write(
            checklist,
            &format!("{example}\n\n| Rule ID | Test |\n|---|---|\n| audit | Check audit |"),
        );
        let graph = cache.snapshot(&repo.0).unwrap();
        assert_eq!(graph.target_resource("app").unwrap()["compliance_count"], 0);
        assert_eq!(
            graph.target_resource("rust-backend").unwrap()["compliance_count"],
            1
        );
        let filter = ImpactFilter {
            paths: &[checklist],
            ..Default::default()
        };
        let impact = bounded(
            cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(
            impact["affected_rules"],
            json!([{
                "path":"_cross_target/design-rules/audit.toml","provenance":"Derived"
            }])
        );
    }
}

#[test]
fn target_checklist_prefers_local_ids_then_applicable_shared_rules() {
    let repo = Repo::backend_and_app();
    repo.write(
        "stack/app/design-rules/local.toml",
        "[metadata]\ncategory='audit'",
    );
    let audit = "stack/_cross_target/design-rules/audit.toml";
    repo.write(audit, "[metadata]\nbinds=['app','rust-backend']");
    for (id, target) in [
        ("_shared_", "app"),
        ("local", "app"),
        ("backend", "rust-backend"),
        ("disabled", "inactive"),
    ] {
        repo.write(
            &format!("stack/_cross_target/design-rules/{id}.toml"),
            &format!("[metadata]\nbinds=['{target}']"),
        );
    }
    let checklist = "product/compliance/app.md";
    repo.write(
        checklist,
        "| Rule ID | Test |
|---|---|
| audit | Shared check |
| **_shared_** | Shared literal |
| local | Local check |
| backend | Other target |
| disabled | Inactive target |",
    );
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        paths: &[checklist],
        ..Default::default()
    };
    let impact = bounded(
        cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(
        impact["affected_rules"],
        json!([
            {"path":"_cross_target/design-rules/_shared_.toml","provenance":"Derived"},
            {"path":"_cross_target/design-rules/audit.toml","provenance":"Derived"},
            {"path":"app/design-rules/local.toml","provenance":"Derived"}
        ])
    );
    let review = bounded(
        cache
            .check_file(
                &repo.0,
                &format!(".code-generation-config/{checklist}"),
                DEFAULT_BYTES,
            )
            .unwrap(),
        DEFAULT_BYTES,
    );
    assert_eq!(
        review["compliance"].as_array().unwrap().len(),
        3,
        "{review}"
    );
    assert_eq!(review["rules"].as_array().unwrap().len(), 3, "{review}");
    for (files, targets) in [
        (vec![checklist], json!([ARBITER, "app"])),
        (
            vec![checklist, audit],
            json!([ARBITER, "app", "rust-backend"]),
        ),
        (
            vec![audit, checklist],
            json!([ARBITER, "app", "rust-backend"]),
        ),
    ] {
        let filter = TaskPackFilter {
            task: "review",
            files: &files,
            ..Default::default()
        };
        let pack = bounded(cache.pack(&repo.0, &filter).unwrap(), DEFAULT_BYTES);
        assert_eq!(pack["targets"], targets, "{pack}");
    }
    assert_eq!(
        cache
            .snapshot(&repo.0)
            .unwrap()
            .target_resource("app")
            .unwrap()["compliance_count"],
        3
    );
}

#[test]
fn checklist_ignores_unrelated_tables_even_when_a_cell_names_a_rule() {
    let repo = Repo::backend_and_app();
    for (rule, target) in [("audit", "rust-backend"), ("legacy", "app")] {
        repo.write(
            &format!("stack/_cross_target/design-rules/{rule}.toml"),
            &format!("[metadata]\nbinds=['{target}']"),
        );
    }
    let checklist = "product/compliance/_cross_target.md";
    let cache = GraphCache::default();
    for header in ["**Rule ID**", "`ID`", "Rule"] {
        repo.write(checklist, &format!(
            "| Version | Notes |\n| --- | --- |\n| legacy | Former layout |\n| rule | Old name |\n| legacy | Old format |\n\n| {header} | Test |\n|---|---|\n| audit | Verify isolation |"
        ));
        let graph = cache.snapshot(&repo.0).unwrap();
        assert_eq!(graph.target_resource("app").unwrap()["compliance_count"], 0);
        assert_eq!(
            graph.target_resource("rust-backend").unwrap()["compliance_count"],
            1
        );
        let filter = ImpactFilter {
            paths: &[checklist],
            ..Default::default()
        };
        let impact = bounded(
            cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(impact["affected_rules"].as_array().unwrap().len(), 1);
        assert_eq!(
            impact["affected_rules"][0]["path"],
            "_cross_target/design-rules/audit.toml"
        );
    }
}

#[test]
fn checklist_tables_allow_optional_trailing_pipes() {
    let repo = Repo::backend_and_app();
    repo.write("stack/rust-backend/design-rules/audit.toml", "");
    let checklist = "product/compliance/rust-backend.md";
    let cache = GraphCache::default();
    for end in ["", " |"] {
        repo.write(checklist, &format!("| Rule ID | Test | Expected{end}\n|---|---|---\n| audit | Verify isolation | OK{end}"));
        let result = bounded(
            cache
                .check_file(&repo.0, "backend/main.rs", DEFAULT_BYTES)
                .unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(result["compliance"][0]["rule_id"], "audit");
        assert_eq!(result["compliance"][0]["summary"], "Verify isolation");
        let filter = ImpactFilter {
            paths: &[checklist],
            ..Default::default()
        };
        let impact = bounded(
            cache.impact(&repo.0, &filter, 1, DEFAULT_BYTES).unwrap(),
            DEFAULT_BYTES,
        );
        assert_eq!(
            impact["affected_rules"][0]["path"],
            "rust-backend/design-rules/audit.toml"
        );
    }
}

#[test]
fn fixed_rule_selection_limits_report_omissions_even_with_room_left() {
    for (target, limit) in [("_cross_target", 8), ("api", 24)] {
        let repo = Repo::new();
        let cache = GraphCache::default();
        for i in 0..=limit {
            repo.write(
                &format!("stack/{target}/design-rules/isolation-{i}.toml"),
                "",
            );
        }
        let response = bounded(
            cache
                .check_file(&repo.0, "backend/isolation.rs", MAX_BYTES)
                .unwrap(),
            MAX_BYTES,
        );
        assert_eq!(response["budget"]["truncated"], true);
        let rules = response["rules"].as_array().unwrap();
        if target == ARBITER {
            assert_eq!(
                rules.iter().filter(|n| n["target"] == ARBITER).count(),
                limit
            );
        } else {
            assert_eq!(rules.len(), limit);
        }
    }
}

#[test]
fn snapshot_edges_preserve_the_exact_serialized_record() {
    let encode = |relation, provenance| {
        let edge = GraphEdge {
            relation,
            provenance,
        };
        serde_json::to_string(&(1, 2, SnapshotEdge::from(&edge))).unwrap()
    };
    assert_eq!(
        encode(Relation::InheritsFrom, Derived),
        r#"[1,2,{"relation":"InheritsFrom","provenance":"derived"}]"#
    );
    assert_eq!(
        encode(
            Relation::OwnsPath {
                root: "src/".into(),
                layer: "domain".into()
            },
            Declared
        ),
        r#"[1,2,{"relation":{"OwnsPath":{"root":"src/","layer":"domain"}},"provenance":"declared"}]"#
    );
}

#[test]
fn compact_pack_prefers_a_distinct_rule_over_a_repeated_summary() {
    let repo = Repo::backend_and_app();
    for id in [
        "layer-dependencies",
        "external-crates",
        "storage-integrity",
        "storage-retention",
        "storage-migration",
    ] {
        repo.write(
            &format!("stack/rust-backend/design-rules/policy/{id}.toml"),
            &format!(
                "[metadata]\nrule_id='{id}'\ncategory='policy'\n[rule]\nname='{id}'\ndescription='Keep storage state consistent across transactions and check every boundary before writing.'"
            ),
        );
    }
    let cache = GraphCache::default();
    let filter = TaskPackFilter {
        task: "Check storage and layer dependencies",
        target: Some("rust-backend"),
        max_bytes: Some(3600),
        ..Default::default()
    };
    let pack = cache.pack(&repo.0, &filter).unwrap();
    let doc: Value = serde_json::from_str(&pack).unwrap();
    assert_eq!(doc["mandatory_context_complete"], true);
    assert_eq!(doc["budget"]["used_bytes"], pack.len());
    assert!(pack.len() <= 3600);
    assert_eq!(doc["rules"].as_array().unwrap().len(), 5);
    assert_eq!(doc["sections"][0]["rule_id"], "layer-dependencies");
    assert_eq!(doc["rules"][1]["rule_id"], "external-crates");
    let id = doc["rules"][1]["section_ids"][0].as_str().unwrap();
    let expanded = cache
        .expand_sections(&repo.0, &[id.into()], doc["snapshot_id"].as_str(), None)
        .unwrap();
    let section: Value = serde_json::from_str(&expanded).unwrap();
    assert_eq!(section["sections"][0]["section_id"], id);

    // A different preview still contributes information in a tight pack.
    repo.write(
        "stack/rust-backend/design-rules/policy/external-crates.toml",
        "[metadata]\nrule_id='external-crates'\ncategory='policy'\n[rule]\nsummary='Storage libraries'\ndescription='Storage dependencies and storage checks'",
    );
    let pack = cache.pack(&repo.0, &filter).unwrap();
    let doc: Value = serde_json::from_str(&pack).unwrap();
    assert_eq!(
        doc["sections"][1]["snippet"],
        "Storage dependencies and storage checks"
    );
}

#[test]
fn two_projects_revalidate_independently_and_evict_only_idle_entries() {
    let (a, b, c) = (Repo::new(), Repo::new(), Repo::new());
    let cache = GraphCache::default();
    let call = |repo: &Repo, hit: bool| {
        let r = repo.pack(&cache, MAX_BYTES);
        assert_eq!(r["graph_stats"]["cache_hit"], hit);
        r["snapshot_id"].clone()
    };
    let before = call(&a, false);
    let original = cache.snapshots().pop().unwrap();
    assert_eq!(before, call(&b, false));
    assert_eq!(cache.snapshots().len(), 1);
    assert_ne!(cache.snapshots()[0].repo_dir, original.repo_dir);
    call(&a, true);
    assert!(Arc::ptr_eq(&cache.snapshots()[0], &original));
    call(&b, true);
    a.write("stack/api/design-rules/c.toml", "must_read='z.toml'");
    call(&b, true);
    assert_ne!(before, call(&a, false));
    call(&c, false);
    call(&a, true);
    call(&b, false);
    assert_eq!(cache.live.lock().unwrap().ready.len(), 2);
}

fn next_wait(cache: &GraphCache) -> std::sync::mpsc::Receiver<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    cache.live.lock().unwrap().on_wait = Some(tx);
    rx
}

#[test]
fn same_key_waits_even_with_room_for_an_independent_warm_read() {
    let (a, b) = (Repo::new(), Repo::new());
    let cache = GraphCache::default();
    let first = cache.snapshot(&a.0).unwrap();
    b.pack(&cache, MAX_BYTES);
    let held = cache.reserve(&GraphCache::resolve(&a.0).unwrap()).unwrap();
    let waiting = next_wait(&cache);
    let (tx, rx) = std::sync::mpsc::channel();
    let timeout = std::time::Duration::from_secs(5);
    std::thread::scope(|scope| {
        let same = scope.spawn(|| cache.snapshot(&a.0).unwrap());
        let entered = waiting.recv_timeout(timeout);
        scope.spawn(|| tx.send(b.pack(&cache, MAX_BYTES)).unwrap());
        let warm = rx.recv_timeout(timeout);
        // Unblock both callers before any assertion, even if the keys were serialized.
        drop(held);
        entered.unwrap();
        assert_eq!(warm.unwrap()["graph_stats"]["cache_hit"], true);
        assert!(Arc::ptr_eq(&first, &same.join().unwrap()));
    });
}

#[test]
fn cancelling_a_third_project_does_not_release_either_active_key() {
    use shared_platform_infrastructure::proc::CancelScope;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    let (a, b, c) = (Repo::new(), Repo::new(), Repo::new());
    let cache = GraphCache::default();
    let first = cache.reserve(&GraphCache::resolve(&a.0).unwrap()).unwrap();
    let second = cache.reserve(&GraphCache::resolve(&b.0).unwrap()).unwrap();
    let waiting = next_wait(&cache);
    let flag = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _scope = CancelScope::enter(flag.clone());
            tx.send(matches!(cache.snapshot(&c.0), Err(HachiError::Cancelled)))
                .unwrap();
        });
        let entered = waiting.recv_timeout(Duration::from_secs(5));
        flag.store(true, Ordering::SeqCst);
        let cancelled = rx.recv_timeout(Duration::from_secs(5));
        assert_eq!(cache.live.lock().unwrap().active.len(), 2);
        drop(first);
        drop(second);
        entered.unwrap();
        assert!(cancelled.unwrap());
    });
    assert_eq!(c.pack(&cache, MAX_BYTES)["graph_stats"]["cache_hit"], false);
}

#[test]
fn failed_rebuild_releases_the_key_without_restoring_the_stale_watch() {
    let a = Repo::new();
    let cache = GraphCache::default();
    let first = cache.snapshot(&a.0).unwrap();
    let invalid = a.0.join(".code-generation-config/contracts.toml");
    fs::create_dir(&invalid).unwrap();
    assert!(cache.snapshot(&a.0).is_err());
    {
        let live = cache.live.lock().unwrap();
        assert!(live.active.is_empty());
        assert!(live.ready.is_empty());
    }
    assert!(Arc::ptr_eq(
        &first,
        &cache.resource_snapshot(&first.snapshot_id).unwrap()
    ));
    fs::remove_dir(invalid).unwrap();
    let rebuilt = cache.snapshot(&a.0).unwrap();
    assert!(!Arc::ptr_eq(&first, &rebuilt));
    assert!(Arc::ptr_eq(&rebuilt, &cache.snapshot(&a.0).unwrap()));
}
