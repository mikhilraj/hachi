//! Check exit status, output streams, grouping and duplicate suppression.
use configuration_application::Report;
use configuration_infrastructure::{
    context::{Context, Document, REGISTRY},
    options::{self, Plan},
    product::fill_markers,
};
use std::collections::BTreeMap;

fn todo(ctx: &Context<'_>, reports: impl FnOnce() -> Vec<Report>) -> (u8, String, String) {
    let plan = Plan::prepare(ctx);
    let rows = if plan.is_ok() { reports() } else { Vec::new() };
    configuration_presentation::options::todo(
        "check_config.py",
        plan.map(|p| p.finish(&rows)),
        &rows,
    )
}
fn binds(ctx: &Context<'_>, target: &str) -> (u8, String, String) {
    configuration_presentation::options::bindings(
        "check_config.py",
        target,
        options::binds(ctx, target),
    )
}

fn fixture(files: &[(&str, &str)], check: impl FnOnce(&Context<'_>)) {
    let docs = files
        .iter()
        .filter_map(|&(path, text)| Document::parse(text.to_owned()).ok().map(|d| (path, d)))
        .collect::<BTreeMap<_, _>>();
    let mut ctx = Context {
        app_root: "/app".to_owned(),
        ..Default::default()
    };
    for &(path, text) in files {
        ctx.files.insert(path, text);
        ctx.citation_files.insert(path, text);
        if path.starts_with("product/") || path.starts_with("config/") {
            ctx.app_files.insert(path);
        }
    }
    ctx.toml = docs.iter().map(|(&k, d)| (k, d)).collect();
    ctx.select_targets();
    check(&ctx);
}

const PLAN: &str = "templates/onboarding.toml";
const SETTINGS: &str = "steps=[{step=1,title='Settings',why='set',files=['config/project.toml'],needs_targets=[],after=[]}]";

#[test]
fn invalid_plan_never_runs_the_checks() {
    fixture(&[(PLAN, "steps = []")], |ctx| {
        let (status, out, err) = todo(ctx, || panic!("must validate the plan before checks"));
        assert_eq!(status, 2);
        assert!(out.is_empty());
        assert_eq!(
            err,
            "check_config.py --todo: templates/onboarding.toml: no [[steps]] rows\n"
        );
    });
}

#[test]
fn clean_todo_runs_checks_once_and_includes_template_count() {
    fixture(
        &[
            (PLAN, SETTINGS),
            ("config/project.toml", ""),
            ("templates/config/project.toml", ""),
        ],
        |ctx| {
            let (status, out, err) = todo(ctx, || vec![fill_markers(ctx)]);
            assert_eq!(status, 0);
            assert!(err.is_empty());
            assert_eq!(
                out,
                "check_config.py --todo: fill order, app root /app\nfill order: nothing left in 1 step\ntodo: nothing left (1 step, 1 template file; 1 of 1 checks passed)\n"
            );
        },
    );
}

#[test]
fn only_app_paths_attach_to_steps_and_example_failures_stay_separate() {
    fixture(&[(PLAN, SETTINGS), ("config/project.toml", "")], |ctx| {
        let (status, out, err) = todo(ctx, || {
            vec![
                Report {
                    name: "data-refs".into(),
                    failures: vec![
                        "rule.toml: .hachi/config/project.toml: app".into(),
                        "templates/config/project.toml: template".into(),
                        "examples/library/config/project.toml: example".into(),
                    ],
                    ..Default::default()
                },
                Report {
                    name: "examples".into(),
                    failures: vec!["config/project.toml: nested check".into()],
                    ..Default::default()
                },
            ]
        });
        assert_eq!(status, 1);
        assert!(err.is_empty());
        assert!(out.contains("step 1  Settings\n  data-refs: rule.toml: .hachi/config/project.toml: app\nother checks:\n  data-refs: templates/config/project.toml: template\n  data-refs: examples/library/config/project.toml: example\n  examples: config/project.toml: nested check\n"));
        assert!(
            out.ends_with(
                "todo: no fill left; 0 of 2 checks passed (failed: data-refs, examples)\n"
            )
        );
    });
}

#[test]
fn unlisted_targets_delete_samples_last_first_without_repeating_fills() {
    let plan = r#"
[[steps]]
step=1
title="Features"
why="required"
files=["product/a:42:b.ini"]
needs_targets=[]
after=[]
[[steps]]
step=2
title="Unused"
why="extra"
files=["config/unused.toml"]
needs_targets=["rust-sdk"]
after=[1]"#;
    let samples = "[fill] retained\n# [sample target=rust-sdk]\n[fill]\n# [end sample]\n# [sample target=rust-sdk]\n[fill]\n# [end sample]";
    fixture(
        &[
            (PLAN, plan),
            ("product/product.toml", "targets.active=[]"),
            ("product/a:42:b.ini", samples),
            ("config/unused.toml", "# [fill]"),
            ("templates/product/a:42:b.ini", ""),
            ("templates/config/unused.toml", ""),
        ],
        |ctx| {
            let (status, out, _) = todo(ctx, || vec![fill_markers(ctx)]);
            assert_eq!(status, 1);
            assert!(out.find(":5-7 sample").unwrap() < out.find(":2-4 sample").unwrap());
            assert!(out.contains("delete: config/unused.toml (its target rust-sdk is not listed)"));
            assert_eq!(out.matches("[fill]").count(), 1);
            assert!(!out.contains("check failures:"));
            assert!(out.ends_with(
                "todo: 4 items left in 2 steps; 0 of 1 checks passed (failed: fill-markers)\n"
            ));
        },
    );
}

#[test]
fn nested_and_incomplete_sample_blocks_are_not_deletion_instructions() {
    fixture(
        &[
            (PLAN, SETTINGS),
            ("product/product.toml", "targets.active=[]"),
            (
                "config/project.toml",
                "# [sample target=rust-sdk]\n# [sample target=kotlin-sdk]\n# [fill]\n# [end sample]\n# [end sample]\n# [sample target=rust-sdk]",
            ),
        ],
        |ctx| {
            let (status, out, _) = todo(ctx, Vec::new);
            assert_eq!(status, 1);
            assert!(out.contains("config/project.toml:3: # [fill]"));
            assert!(!out.contains("delete:"));
        },
    );
}

#[test]
fn binds_reports_metadata_nested_array_and_coverage_in_source_order() {
    fixture(
        &[
            (
                REGISTRY,
                "[targets.demo]\nstatus='active'\nroots=['app/']\nlanguages=['swift']\nbuilds=['build']",
            ),
            (
                "_cross_target/design-rules/naming/naming-translation.toml",
                r#"
[metadata]
rule_id="names"
binds=["demo"]
[[principles]]
id="scope"
excludes.demo="application"
[[principles]]
binds=["demo"]
[coverage]
table="values""#,
            ),
        ],
        |ctx| {
            let (status, out, err) = binds(ctx, "demo");
            assert_eq!(status, 0);
            assert!(err.is_empty());
            assert!(out.contains("status active; roots app/; languages swift; builds build"));
            assert!(out.contains("bound by (2):"));
            assert!(out.contains("[principles[1]] (names)"));
            assert!(out.contains("[principles[0] (scope)] (names): application"));
            assert!(out.ends_with("naming-translation.toml [values]: swift\n"));
            let (status, out, err) = binds(ctx, "none");
            assert_eq!(status, 2);
            assert!(out.is_empty());
            assert!(err.ends_with("(registered: demo)\n"));
        },
    );
}

#[test]
fn absent_and_invalid_registries_have_distinct_usage_errors() {
    fixture(&[], |ctx| {
        assert!(binds(ctx, "demo").2.contains("is not generated yet"))
    });
    fixture(&[(REGISTRY, "invalid")], |ctx| {
        assert!(binds(ctx, "demo").2.contains("does not parse"))
    });
}
