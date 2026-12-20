//! Test actual layers and links, not just pre-populated contexts.
use configuration_domain::report::Report;
use configuration_infrastructure::{
    inventory::Inventory, options, product::fill_markers, references, rules,
};
use shared_platform_infrastructure::publication::temp_name;
use std::{fs, path::PathBuf};

struct Tree(PathBuf);
impl Tree {
    fn new() -> Self {
        let root = std::env::temp_dir().join(temp_name("layers"));
        fs::create_dir(&root).unwrap();
        let tree = Self(root);
        tree.write(
            "stack/_cross_target/folder-structures/repo.toml",
            "[targets.demo]\nstatus='active'\nlanguages=['rust']\n",
        );
        tree.write("app/config/project.toml", "[project]\nname='demo'\n");
        tree
    }
    fn write(&self, path: &str, contents: impl AsRef<[u8]>) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }
    fn snapshot(&self, app: &str) -> Inventory {
        Inventory::open(&self.0.join("stack"), &self.0.join(app)).unwrap()
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn contract_selectors_must_be_regular_files_even_when_optional() {
    let tree = Tree::new();
    let open = || Inventory::open(&tree.0.join("stack"), &tree.0.join("app"));
    assert!(open().is_ok());
    for name in ["app/contracts.toml", "contracts.lock.json"] {
        let file = tree.0.join(name);
        fs::create_dir(&file).unwrap();
        assert!(open().is_err(), "{name}");
        fs::remove_dir(&file).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("missing", &file).unwrap();
            assert!(open().is_err(), "{name}");
            fs::remove_file(&file).unwrap();
        }
    }
}

#[test]
fn exact_templates_share_syntax_only_for_the_current_layer_and_snapshot() {
    let tree = Tree::new();
    for file in ["a", "b"] {
        tree.write(&format!("stack/demo/{file}.toml"), "i = 1\n");
    }
    tree.write("stack/demo/c.toml", "# offset\ni = 1\n");
    tree.write("app/product/extra.toml", "i = 1\n");
    let snapshot = tree.snapshot("app");
    let first = snapshot.primary();
    let original = first.toml["demo/a.toml"];
    assert!(std::ptr::eq(original, first.toml["demo/b.toml"]));
    assert!(!std::ptr::eq(original, first.toml["demo/c.toml"]));
    assert!(!std::ptr::eq(original, first.toml["product/extra.toml"]));
    tree.write("stack/demo/b.toml", "i = 2\n");
    let next = tree.snapshot("app");
    assert_eq!(next.primary().toml["demo/b.toml"].raw(), "i = 2\n");
    assert_eq!(first.toml["demo/b.toml"].raw(), "i = 1\n");
}

#[cfg(unix)]
#[test]
fn project_marker_accepts_an_internal_file_alias_but_never_an_escape() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new();
    let app = tree.0.join("app");
    let marker = app.join("config/project.toml");
    assert!(Inventory::has_project(&app).unwrap());
    fs::rename(&marker, app.join("local.toml")).unwrap();
    assert!(!Inventory::has_project(&app).unwrap());
    symlink("../local.toml", &marker).unwrap();
    assert!(Inventory::has_project(&app).unwrap());
    fs::remove_file(&marker).unwrap();
    tree.write("outside.toml", "[project]");
    symlink("../../outside.toml", &marker).unwrap();
    assert!(!Inventory::has_project(&app).unwrap());
    fs::remove_file(&marker).unwrap();
    symlink("project.toml", &marker).unwrap();
    assert!(!Inventory::has_project(&app).unwrap());
}

#[test]
fn one_snapshot_retains_source_after_edits_and_new_runs_observe_new_bytes() {
    let tree = Tree::new();
    tree.write("app/product/valid.toml", "a = { b = [\n1,\n] }");
    tree.write("app/product/missing-utf8.toml", [0xff]);
    tree.write("app/product/inline.toml", "x = { a = 1,\n b = 2 }");
    tree.write("app/product/escape.toml", r#"name="\x41""#);
    tree.write("app/stack/config/irrelevant.toml", "broken[");
    let snapshot = tree.snapshot("app");
    tree.write("app/product/inline.toml", "x = { a = 1, b = 2 }");
    let first = references::toml_parse(&snapshot.primary());
    assert_eq!(first.failures.len(), 3, "{first:?}");
    let second = tree.snapshot("app");
    assert_eq!(references::toml_parse(&second.primary()).failures.len(), 2);
    assert_eq!(first, references::toml_parse(&snapshot.primary()));
}

#[test]
fn inventory_distinguishes_valid_references_pending_targets_and_missing_files() {
    let tree = Tree::new();
    tree.write(
        "stack/_cross_target/folder-structures/repo.toml",
        "[targets.demo]\nstatus='active'\n[targets.future]\nstatus='active'",
    );
    tree.write(
        "stack/demo/design-rules/current.toml",
        r#"
[metadata]
rule_id="same"
must_read=["base.toml", "missing.toml", "../../future/rule.toml"]
[[sections]]
type="include"
path="base.toml"
[[sections]]
type="include"
path="../../../outside.toml"
"#,
    );
    tree.write(
        "stack/demo/design-rules/base.toml",
        "metadata.rule_id='same'",
    );
    tree.write(
        "stack/demo/code-structures/thing.toml",
        "comment_structure_ref='comment-structures/unknown'",
    );
    let snapshot = tree.snapshot("app");
    let ctx = snapshot.primary();
    let citations = references::citations(&ctx);
    assert_eq!(citations.failures.len(), 1, "{citations:?}");
    assert_eq!(citations.pending.len(), 1);
    assert!(citations.failures[0].contains("missing.toml"));
    assert_eq!(references::comment_refs(&ctx).failures.len(), 1);
    let includes = references::includes(&ctx);
    assert_eq!(includes.failures.len(), 1, "{includes:?}");
    assert!(includes.failures[0].contains("outside"));
    assert!(!rules::rule_ids(&ctx).passed());
}

#[test]
fn a_binding_rule_can_point_to_a_different_stack_target() {
    let tree = Tree::new();
    tree.write(
        "stack/_cross_target/comment-structures/_rendering.toml",
        "[coverage]\nrule='../../demo/mapping.toml'\ntable='fields'",
    );
    tree.write("stack/demo/mapping.toml", "metadata.binds=['demo']");
    let full = tree.snapshot("app");
    let expected = options::binds(&full.primary(), "demo").unwrap();
    let actual = Inventory::bindings(&tree.0.join("stack"), &tree.0.join("app"), "demo").unwrap();
    assert_eq!(actual.owed, expected.owed);
    assert_eq!(actual.owed.len(), 1);
}

#[test]
fn examples_never_merge_products_and_the_parent_is_checked_once() {
    let tree = Tree::new();
    for name in ["a", "b", "c"] {
        tree.write(
            &format!("stack/examples/{name}/config/project.toml"),
            format!("name='{name}'"),
        );
    }
    let snapshot = tree.snapshot("stack/examples/b");
    assert_eq!(snapshot.primary().files["config/project.toml"], "name='b'");
    let result = snapshot.examples(|ctx| {
        assert!(ctx.files.keys().all(|p| !p.starts_with("examples/")));
        let own = ctx.files["config/project.toml"];
        assert_ne!(own, "name='b'");
        vec![Report {
            name: "owned".into(),
            failures: vec![own.to_string()],
            ..Default::default()
        }]
    });
    assert_eq!(
        result.failures,
        ["a: owned: name='a'", "c: owned: name='c'"]
    );
    assert_eq!(result.notes.len(), 3);
}

#[cfg(unix)]
#[test]
fn logical_toml_links_use_the_snapshot_and_cannot_cross_the_app_boundary() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new();
    tree.write("app/config/data", "number=4");
    tree.write("outside", "number=8");
    for (name, dest) in [
        ("inside", "data"),
        ("outside", "../../outside"),
        ("cycle", "cycle.toml"),
        ("chain", "outside.toml"),
    ] {
        symlink(dest, tree.0.join(format!("app/config/{name}.toml"))).unwrap();
    }
    let snapshot = tree.snapshot("app");
    let ctx = snapshot.primary();
    assert_eq!(
        ctx.toml["config/inside.toml"]["number"].as_integer(),
        Some(4)
    );
    assert_eq!(ctx.app_errors.len(), 3);
    for name in ["outside", "chain", "cycle"] {
        let path = format!("config/{name}.toml");
        assert!(!ctx.citation_files.contains_key(path.as_str()));
        assert!(ctx.escaping_links.contains(path.as_str()));
        assert!(
            fill_markers(&ctx)
                .failures
                .iter()
                .any(|e| e.contains(&path))
        );
    }
}

#[cfg(unix)]
#[test]
fn example_links_must_stay_with_their_own_product() {
    use std::os::unix::fs::symlink;
    let tree = Tree::new();
    tree.write("stack/examples/a/config/project.toml", "name='a'");
    tree.write("stack/examples/b/config/project.toml", "name='b'");
    symlink(
        "../../b/config/project.toml",
        tree.0.join("stack/examples/a/config/other.toml"),
    )
    .unwrap();
    symlink("a", tree.0.join("stack/examples/again")).unwrap();
    let snapshot = tree.snapshot("stack/examples/a");
    let ctx = snapshot.primary();
    assert!(!ctx.files.contains_key("config/other.toml"));
    assert!(ctx.app_errors.contains_key("config/other.toml"));
    assert!(
        snapshot
            .examples(|_| vec![])
            .failures
            .iter()
            .any(|e| e.contains("examples/again: is a symbolic link"))
    );
}

#[cfg(unix)]
#[path = "inventory/manifest.rs"]
mod manifest;
