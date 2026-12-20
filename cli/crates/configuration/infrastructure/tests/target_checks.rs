//! Snapshot-only regressions for the five target checks.
use configuration_domain::targets::{FEATURES, MANIFEST, REGISTRY};
use configuration_infrastructure::{
    context::{Context, Document},
    targets::{manifest, mirrors, product_words, registry, scopes},
};
use std::collections::BTreeMap;

const TARGETS: &str = r#"
[targets._cross_target]
status="active"
languages=["rust"]
roots=["contracts/"]
builds=["contracts"]
mirror=false
[targets.rust-backend]
status="active"
languages=["rust"]
roots=["backend/"]
builds=["cargo"]
mirror=true
[targets.future]
status="later"
languages=["example"]
roots=["future/"]
builds=[]
mirror=false
[tree]
root_entries=["contracts/","backend/","future/"]
"#;

fn snapshot(files: &[(&str, &str)], test: impl FnOnce(Context<'_>)) {
    let docs: BTreeMap<_, _> = files
        .iter()
        .filter(|(p, _)| p.ends_with(".toml"))
        .map(|&(path, text)| (path, Document::parse(text.to_owned()).unwrap()))
        .collect();
    let mut ctx = Context::default();
    for &(path, text) in files {
        ctx.files.insert(path, text);
        ctx.citation_files.insert(path, text);
        let app = path.starts_with("product/") || path.starts_with("config/");
        if app {
            ctx.app_files.insert(path);
        }
        for (i, _) in path.match_indices('/') {
            ctx.dirs.insert(&path[..i]);
            if !app {
                ctx.stack_dirs.insert(&path[..i]);
            }
        }
    }
    ctx.toml = docs.iter().map(|(&path, doc)| (path, doc)).collect();
    ctx.select_targets();
    test(ctx);
}

#[test]
fn mirror_normalization_is_confined_to_actual_reference_values() {
    snapshot(
        &[
            (REGISTRY, TARGETS),
            (
                "rust-backend/code-structures/rust/modules/_template/a.toml",
                "[a]\ncomment_structure_ref='comment-structures/modules/_template/a'\ncode='comment-structures/modules/_template/code'",
            ),
            (
                "rust-backend/code-structures/rust/shared/_template/a.toml",
                "[a]\ncomment_structure_ref='comment-structures/modules/_template/a'\ncode='comment-structures/shared/_template/code'",
            ),
            (
                "rust-backend/code-structures/rust/shared/_template/dependency_owner/x",
                "shared",
            ),
            ("rust-backend/comment-structures/modules/_template/a", "a"),
            ("rust-backend/comment-structures/shared/_template/a", "a"),
        ],
        |ctx| {
            let report = mirrors(&ctx);
            assert_eq!(
                report.failures,
                [
                    "rust-backend/code-structures/rust: shared/_template/a.toml:2 comment_structure_ref names the modules mirror",
                    "rust-backend/code-structures/rust: a.toml differs between the mirrors beyond mirror-specific references (first at line 3)"
                ]
            );
            assert!(report.summary.contains("(+1 in dependency_owner/)"));
        },
    );
}

#[test]
fn registry_checks_scripts_edges_and_later_targets() {
    snapshot(
        &[
            (REGISTRY, TARGETS),
            ("future/f", ""),
            ("repo-scripts/test", "source"),
            (
                "_cross_target/design-rules/organization/monorepo-layout.toml",
                "[dependency_flow.edges]\nrust-backend=['rust-backend','unknown']",
            ),
        ],
        |mut ctx| {
            ctx.repo_files.insert("scripts/test", "different");
            let report = registry(&ctx);
            assert_eq!(
                report.notes,
                ["repo-scripts: 1 file shipped, 1 compared, 0 byte-identical"]
            );
            assert!(report.failures[0].contains("differs from repo-scripts/test"));
            assert!(report.failures[1].contains("registered with status later"));
            assert!(
                report
                    .failures
                    .iter()
                    .any(|s| s.ends_with("rust-backend names itself"))
            );
            assert!(
                report
                    .failures
                    .iter()
                    .any(|s| s.contains("names unknown, which is not a registered target"))
            );
        },
    );
}

#[test]
fn exclusions_require_the_correct_ledger_row_and_scope() {
    snapshot(
        &[
            (REGISTRY, TARGETS),
            (
                "_cross_target/design-rules/r.toml",
                r#"[metadata]
rule_id="redaction"
binds=["_cross_target","rust-backend"]
excludes={future="S-5"}
[[principles]]
id="inner"
binds=["rust-backend"]
excludes={_cross_target="rust-backend \u00a71.2"}
"#,
            ),
            ("_blueprints/DECISIONS.md", "| S-5 | redaction future |"),
        ],
        |ctx| {
            let report = scopes(&ctx);
            assert!(
                !report
                    .failures
                    .iter()
                    .any(|s| s.contains("excluding future"))
            );
            assert!(
                report
                    .failures
                    .iter()
                    .any(|s| s.contains("[principles[0] (inner)]") && s.contains("cites no D#"))
            );
            assert!(
                report
                    .failures
                    .iter()
                    .any(|s| s.contains("redaction:principles[0]"))
            );
        },
    );
}

#[test]
fn split_features_still_need_a_phase_one_row() {
    snapshot(
        &[
            (REGISTRY, TARGETS),
            ("rust-backend/folder-structures/domain/x", ""),
            (
                MANIFEST,
                r#"[targets]
active=["_cross_target","rust-backend"]
exemptions=[{target="_cross_target",reason="fixed"}]
[[modules]]
name="main"
target="rust-backend"
phase=2
layers=["domain"]
features=["X"]
"#,
            ),
            (
                FEATURES,
                r#"[phases]
phase_1=["X"]
phase_2=["X"]
split=["X"]
[[features]]
id="X"
owners={backend="main"}
"#,
            ),
        ],
        |ctx| {
            let report = manifest(&ctx);
            assert_eq!(
                report.failures,
                ["product/product.toml: phase-1 feature X has no module"]
            );
            assert!(
                report
                    .notes
                    .contains(&"phase-2 rows: main/rust-backend".into())
            );
        },
    );
}

#[test]
fn supplied_expressions_have_separate_capture_namespaces() {
    snapshot(
        &[
            (
                "product/vocabulary.toml",
                r#"[words]
list=[]
[patterns]
list=['(Lion) \1']
[phrases]
hard=['(?P<p0>Other) (?P=p0)','(Zebra) \1']
weak=['(?i)(Tiger) \1']
"#,
            ),
            (
                "ZebraZebra.md",
                "Zebra Zebra\nZebra ZebraX\nLion Lion\nTiger Tiger\n",
            ),
        ],
        |ctx| {
            let report = product_words(&ctx);
            assert_eq!(report.failures.len(), 3, "{:?}", report.failures);
            assert!(report.failures[0].contains("file name: \"Zebra Zebra\""));
            assert!(report.failures[1].contains(":1: \"Zebra Zebra\""));
            assert!(report.failures[2].contains(":3: \"Lion Lion\""));
            assert!(
                report
                    .notes
                    .iter()
                    .any(|s| s.contains("weak phrases: 1 hit"))
            );
        },
    );
}

#[test]
fn only_the_exempt_span_is_hidden_and_decoded_codes_are_checked() {
    snapshot(
        &[
            (
                "product/vocabulary.toml",
                "[words]\nlist=[]\n[patterns]\nlist=[]\n[phrases]\nhard=['passive inbox']\nweak=[]",
            ),
            ("STACK.md", "`passive_inbox` and passive inbox"),
            ("catalog.json", r#"{"foo":[{"code":"\u0042AD_CODE"}]}"#),
            ("example.toml", r#"code = "\u0054OML""#),
        ],
        |ctx| {
            let report = product_words(&ctx);
            assert_eq!(report.failures.len(), 3, "{:?}", report.failures);
            assert!(
                report
                    .failures
                    .iter()
                    .any(|s| s.contains("BAD_CODE") && s.contains("foo.[0].code"))
            );
            assert!(
                report
                    .failures
                    .iter()
                    .any(|s| s.contains("\"TOML\" (code)"))
            );
            assert!(report.notes.iter().any(|s| s.contains("1 hit allowed by")));
        },
    );
}

#[test]
fn invalid_vocabulary_still_fails_on_a_cached_stack() {
    snapshot(&[("config/project.toml", "name='app'")], |mut ctx| {
        ctx.cached_pin = true;
        let report = product_words(&ctx);
        assert_eq!(
            report.failures,
            ["product/vocabulary.toml: missing required product vocabulary"]
        );
        assert!(report.summary.ends_with("(external cached stack skipped)"));
    });
}

#[test]
fn competing_terms_respect_boundaries_before_choosing_a_match() {
    snapshot(
        &[
            (
                "product/vocabulary.toml",
                r#"[words]
list=["Cat","Catfish","@marker","tag!"]
[patterns]
list=[]
[phrases]
hard=["wild","wild city"]
weak=[]
"#,
            ),
            (
                "a.md",
                "Catfish Cat @marker tag! wildCities\nskipCatfish @markerX tag!x",
            ),
        ],
        |ctx| {
            let report = product_words(&ctx);
            assert_eq!(report.failures.len(), 5, "{:?}", report.failures);
            for (line, hit) in
                report
                    .failures
                    .iter()
                    .zip(["Catfish", "Cat", "@marker", "tag!", "wildCities"])
            {
                assert!(line.contains(&format!(":1: \"{hit}\"")), "{line}");
            }
        },
    );
}

#[test]
fn global_flags_and_comments_preserve_boundaries_and_captures() {
    for pattern in [
        r"(?x) (?i) (Zebra) \s \1",
        "(?x) # comment\n (?i) (Zebra) \\s \\1 # end",
        r"(?#about)(?i)(Zebra) \s*\1",
        r"(?#escaped\) comment)(?i)(Zebra) \1",
    ] {
        let spec = format!("[words]\nlist=[]\n[patterns]\nlist=[{pattern:?}]");
        snapshot(
            &[
                ("product/vocabulary.toml", &spec),
                ("a.md", "Zebra zebra\nZebra ZebraX"),
            ],
            |ctx| {
                let report = product_words(&ctx);
                assert_eq!(report.failures.len(), 1, "{:?}", report.failures);
                assert!(
                    report.failures[0].contains(":1: \"Zebra zebra\""),
                    "{:?}",
                    report.failures
                );
            },
        );
    }
}

#[test]
fn generation_lists_literal_name_exclusions_and_requires_keys_in_product_data() {
    let guide = include_str!("../../../../../_blueprints/GENERATION.md");
    let row = |number: usize, check: &str| {
        let prefix = format!("| {number} |");
        guide
            .lines()
            .find(|line| line.starts_with(&prefix) && line.contains(check))
            .unwrap()
    };
    let names = row(6, "literal-names");
    for entry in [
        "config/",
        "product/",
        "_blueprints/",
        "scripts/",
        "cli/",
        "skills/",
        "hachi.toml",
        "contracts.toml",
        "product/contracts/providers.toml",
        "provider_words",
    ] {
        assert!(names.contains(entry), "missing {entry} in {names}");
    }
    let data = row(14, "data-refs");
    assert!(data.contains("root of the referenced product data file"));
    assert!(!data.contains("or the rule"));
}

#[test]
fn module_names_keep_literal_and_decoded_matches_in_order() {
    snapshot(
        &[
            (
                "product/vocabulary.toml",
                "[words]\nlist=[]\n[patterns]\nlist=[]",
            ),
            (MANIFEST, "[[modules]]\nname='a.b'"),
            ("a.md", "crates/a.b/ and crates/axb/"),
            ("b.toml", r#"module = "a\u002eb""#),
        ],
        |ctx| {
            let report = product_words(&ctx);
            assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
            assert!(report.failures[0].contains("a.md:1: \"crates/a.b/\""));
            assert!(report.failures[1].contains("b.toml:1: \"a.b\""));
        },
    );
}
