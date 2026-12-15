use super::*;
use serde_json::{Value, json};

struct Repo(PathBuf);

impl Repo {
    fn write(&self, path: &str, text: &str) {
        let file = self.0.join(".code-generation-config").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn new() -> Self {
        let repo = Self(std::env::temp_dir().join(crate::pin::temp_name("graph")));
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
        let text = cache.pack(&self.0, &filter, true).unwrap();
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
fn canonical_nodes_edges_provenance_and_two_hop_frontier() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    let payload = repo.pack(&cache, MAX_BYTES);
    assert_eq!(payload["targets"], json!([ARBITER, "api"]));
    assert_eq!(payload["graph_stats"]["inherit_cycles"], 2);
    assert_eq!(payload["rules"][0]["target"], ARBITER);
    assert_eq!(payload["rules"][1]["hop"], 0);
    assert_eq!(payload["rules"][2]["hop"], 1);
    assert_eq!(payload["rules"][3]["hop"], 2);
    assert_eq!(payload["rules"][3]["path"], "api/design-rules/c.toml");
    assert_eq!(payload["rules"].as_array().unwrap().len(), 4);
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
    let slot = cache.cached.lock().unwrap();
    let arch = &slot.as_ref().unwrap().graph;
    assert_eq!(arch.index.len(), arch.graph.node_count());
    let item = arch.index["Template:api:api/code-structures/item.toml"];
    assert_eq!(
        arch.graph
            .edges_directed(item, petgraph::Incoming)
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
    let _cancel =
        crate::proc::CancelScope::enter(Arc::new(std::sync::atomic::AtomicBool::new(true)));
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
    let run = |path, max| bounded(cache.check_file(&repo.0, path, max, true).unwrap(), max);
    let full = run(path, DEFAULT_BYTES);
    assert_eq!(full, run(path, DEFAULT_BYTES));
    assert_eq!(full["exists"], true);
    assert_eq!(
        full["ownership"],
        json!({"targets":["api"],"provenance":"Derived","layer":"domain","is_contract":false})
    );
    assert_eq!(full["rules"][0]["target"], ARBITER);
    assert_eq!(full["rules"][1]["target"], "api");
    assert!(full["templates"].to_string().contains("item.toml"));
    assert_eq!(full["compliance"].as_array().unwrap().len(), 10);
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
            cache.check_file(&repo.0, path, MIN_BYTES, true).is_err(),
            "{path}"
        );
        let paths = [path];
        let filter = ImpactFilter {
            paths: &paths,
            ..Default::default()
        };
        assert!(
            cache.impact(&repo.0, &filter, 2, MIN_BYTES, true).is_err(),
            "{path}"
        );
    }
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
        bounded(
            cache.impact(&repo.0, &filter, depth, max, true).unwrap(),
            max,
        )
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
}

#[test]
fn impact_depth_limits_cycles_and_citations_with_exact_budgets() {
    let repo = Repo::new();
    let cache = GraphCache::default();
    let filter = ImpactFilter {
        rule: Some("api/design-rules/a.toml"),
        ..Default::default()
    };
    let run = |depth, max| {
        bounded(
            cache.impact(&repo.0, &filter, depth, max, true).unwrap(),
            max,
        )
    };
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
            .impact(&repo.0, &ImpactFilter::default(), 2, DEFAULT_BYTES, true)
            .is_err()
    );
    for depth in [0, 5] {
        assert!(
            cache
                .impact(&repo.0, &filter, depth, DEFAULT_BYTES, true)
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
    repo.write("product/contracts/fourth.toml", "id='~1'");
    let cache = GraphCache::default();
    repo.pack(&cache, MAX_BYTES);
    let graph = cache.snapshots().pop().unwrap();
    let mut paths = BTreeSet::new();
    for name in graph.contract_names() {
        assert!(dir::component_problem(name).is_none());
        let item = graph.contract_resource(name).unwrap();
        assert!(paths.insert(item["path"].as_str().unwrap().to_owned()));
    }
    assert_eq!(paths.len(), 4);
    assert_eq!(
        graph.contract_resource("loans").unwrap()["path"],
        "product/contracts/loans.toml"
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
