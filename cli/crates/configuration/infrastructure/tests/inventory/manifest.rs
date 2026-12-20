//! Real app roots and inert legacy stack fixtures for configuration checks.
use super::{Inventory, Tree, fill_markers, fs, references};
use configuration_infrastructure::{
    product::{confirm_markers, ledger, ledger_rows, overrides},
    targets::registry,
};
use shared_kernel_domain::error::HachiError;
use std::{
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

fn onboarding() -> Tree {
    let tree = Tree::new();
    tree.write("stack/templates/config/project.toml", "");
    tree.write("stack/templates/onboarding.toml",
        "[[steps]]\nstep=1\ntitle='Init'\nwhy='Setup'\nfiles=['config/project.toml']\nneeds_targets=[]\nafter=[]");
    fs::create_dir_all(tree.0.join("app/product/compliance")).unwrap();
    tree
}

fn paths(errors: &[String]) -> Vec<&str> {
    errors
        .iter()
        .map(|e| e.split_once(':').unwrap().0)
        .collect()
}

// A read changes this old access time on both strictatime and relatime mounts.
// The snapshot and diagnostic assertions also run on noatime mounts.
fn assert_unread(path: &Path, check: impl FnOnce()) {
    let file = fs::File::open(path).unwrap();
    let old = UNIX_EPOCH + Duration::from_secs(946684800);
    file.set_times(fs::FileTimes::new().set_accessed(old))
        .unwrap();
    let before = file.metadata().unwrap().accessed().unwrap();
    check();
    assert_eq!(file.metadata().unwrap().accessed().unwrap(), before);
}

#[test]
fn linked_override_is_checked_under_its_logical_name() {
    let tree = Tree::new();
    tree.write(
        "stack/_cross_target/folder-structures/repo.toml",
        "[targets.rust-sdk]\nstatus='active'\nlanguages=['rust']",
    );
    fs::create_dir_all(tree.0.join("stack/rust-sdk/design-rules")).unwrap();
    let logical = "product/overrides/rust-sdk/design-rules/extra.toml";
    let link = tree.0.join("app").join(logical);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let marker = "confirm";
    tree.write(
        "app/drafts/rule.txt",
        format!("# [{marker}] undecided\nbroken = ["),
    );
    symlink("../../../../drafts/rule.txt", link).unwrap();
    let snapshot = tree.snapshot("app");
    let ctx = snapshot.primary();
    assert_eq!(paths(&references::toml_parse(&ctx).failures), [logical]);
    assert_eq!(
        overrides(&ctx).failures,
        [format!("{logical}: does not parse as a TOML file")]
    );
    assert!(confirm_markers(&ctx).failures.contains(&format!(
        "{logical}:1: marker '[{marker}]' cites no ledger row"
    )));
}

fn restricted_snapshot(
    tree: &Tree,
    path: &Path,
    mode: u32,
) -> (bool, Result<Inventory, HachiError>) {
    let original = path.metadata().unwrap().permissions();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    let denied = if mode == 0 {
        fs::read_dir(path).is_err()
    } else {
        path.join("rename.sh").symlink_metadata().is_err()
    };
    let result = Inventory::open(&tree.0.join("stack"), &tree.0.join("app"));
    fs::set_permissions(path, original).unwrap();
    (denied, result)
}

#[test]
fn fill_markers_include_tooling_names_and_directory_errors() {
    let tree = onboarding();
    let mut expected = vec![
        "config/__pycache__/notes.md",
        "product/.meta.json",
        "product/compliance/.gitkeep",
        "product/remaining.md",
    ];
    for name in &expected {
        tree.write(&format!("app/{name}"), "[fill] unanswered");
    }
    let private = tree.0.join("app/product/private");
    fs::create_dir(&private).unwrap();
    let (denied, snapshot) = restricted_snapshot(&tree, &private, 0);
    let failures = fill_markers(&snapshot.unwrap().primary()).failures;
    if denied {
        expected.push("product/private");
        expected.sort();
        assert!(
            failures
                .iter()
                .any(|e| e.starts_with("product/private: cannot scan directory")
                    && e.contains("Permission denied")),
            "{failures:?}"
        );
    }
    let mut actual = paths(&failures);
    actual.sort();
    assert_eq!(actual, expected, "{failures:?}");
}

#[test]
fn fill_markers_scan_internal_file_links_and_refuse_unwalked_links() {
    let tree = onboarding();
    tree.write("app/drafts/extra.md", "[fill] unanswered");
    tree.write("outside.md", "[fill] external content");
    let app = tree.0.join("app");
    symlink("../../outside.md", app.join("drafts/external.md")).unwrap();
    symlink("../drafts", app.join("product/additional")).unwrap();
    symlink(
        "../../drafts/extra.md",
        app.join("product/compliance/extra.md"),
    )
    .unwrap();
    symlink("loop", app.join("config/loop")).unwrap();
    let failures = fill_markers(&tree.snapshot("app").primary()).failures;
    assert_eq!(
        paths(&failures),
        [
            "config/loop",
            "product/additional",
            "product/compliance/extra.md"
        ]
    );
    assert!(failures[2].ends_with(":1: [fill] left: [fill] unanswered"));
    assert!(!failures.join("\n").contains("external content"));
}

#[test]
fn fill_markers_report_unlisted_escaping_links_without_reading_them() {
    let tree = onboarding();
    let app = tree.0.join("app");
    let secret = tree.0.join("outside/secret.md");
    tree.write("outside/secret.md", "[fill] external content");
    let links = [
        "config/extra.md",
        "product/additional",
        "product/compliance/extra.md",
    ];
    symlink(&secret, app.join(links[0])).unwrap();
    symlink(secret.parent().unwrap(), app.join(links[1])).unwrap();
    symlink(&secret, app.join(links[2])).unwrap();
    symlink("project.toml", app.join("config/internal.toml")).unwrap();
    assert_unread(&secret, || {
        let snapshot = tree.snapshot("app");
        let ctx = snapshot.primary();
        assert_eq!(
            ctx.files["config/internal.toml"],
            ctx.files["config/project.toml"]
        );
        for link in links {
            assert!(ctx.escaping_links.contains(link));
            assert!(!ctx.citation_files.contains_key(link));
        }
        let failures = fill_markers(&ctx).failures;
        assert_eq!(paths(&failures), links);
        assert!(failures.iter().all(|f| f.contains("leaves the app root")));
    });
}

#[test]
fn external_ledger_never_reaches_any_reader() {
    let row = format!("{}-909", "S");
    let marker = "confirm";
    let path = "product/DECISIONS.md";
    for linked_parent in [true, false] {
        let tree = Tree::new();
        tree.write(
            "outside/DECISIONS.md",
            format!("| {row} | x | x | x | confirm-later |\n"),
        );
        tree.write("stack/sample.md", format!("[{marker}] {row}\n"));
        let external = tree.0.join("outside/DECISIONS.md");
        let app = tree.0.join("app");
        if linked_parent {
            symlink(external.parent().unwrap(), app.join("product")).unwrap();
        } else {
            fs::create_dir(app.join("product")).unwrap();
            symlink(&external, app.join(path)).unwrap();
        }
        assert_unread(&external, || {
            let snapshot = tree.snapshot("app");
            let ctx = snapshot.primary();
            assert!(!ctx.citation_files.contains_key(path));
            assert!(ledger_rows(&ctx, path).is_none());
            assert!(
                ledger(&ctx)
                    .failures
                    .iter()
                    .any(|e| e.starts_with("product/DECISIONS.md: missing"))
            );
            assert!(
                confirm_markers(&ctx)
                    .failures
                    .iter()
                    .any(|e| e.contains(&format!("{row}, which is not a row")))
            );
        });
    }
}

#[test]
fn optional_repo_scripts_distinguish_missing_and_inaccessible_copies() {
    let tree = Tree::new();
    tree.write("stack/repo-scripts/rename.sh", "shipped");
    let copies = tree.0.join("scripts");
    let compare = || {
        registry(&tree.snapshot("app").primary())
            .failures
            .into_iter()
            .filter(|e| e.starts_with("scripts/") || e.starts_with("repo-scripts/"))
            .collect::<Vec<_>>()
    };
    assert!(compare().is_empty());
    tree.write("scripts", "not a directory");
    assert!(compare().is_empty());
    fs::remove_file(&copies).unwrap();
    fs::create_dir(&copies).unwrap();
    assert!(compare().is_empty());
    tree.write("scripts/rename.sh", "different");
    let mismatch = compare();
    assert_eq!(mismatch.len(), 1);
    assert!(mismatch[0].starts_with("scripts/rename.sh: differs from repo-scripts/rename.sh"));
    for (mode, blocked) in [(0, "scripts"), (0o444, "scripts/rename.sh")] {
        let (denied, result) = restricted_snapshot(&tree, &copies, mode);
        if denied {
            let Err(HachiError::Io { path, source }) = result else {
                panic!("expected I/O error at {blocked}")
            };
            assert!(path.ends_with(blocked), "{path:?}");
            assert_eq!(source.kind(), std::io::ErrorKind::PermissionDenied);
        }
        assert_eq!(compare(), mismatch);
    }
}

#[test]
fn repo_script_comparison_refuses_links_before_reading() {
    for base in ["stack/repo-scripts", "scripts"] {
        for directory in [true, false] {
            let tree = Tree::new();
            for dir in ["stack/repo-scripts", "scripts", "outside"] {
                tree.write(&format!("{dir}/rename.sh"), "same");
            }
            let control = registry(&tree.snapshot("app").primary());
            assert!(control.notes.iter().any(|n| n.contains("1 byte-identical")));
            let folder = tree.0.join(base);
            let source = folder.join("rename.sh");
            let outside = tree.0.join("outside/rename.sh");
            fs::remove_file(&source).unwrap();
            let diagnostic = if directory {
                fs::remove_dir(&folder).unwrap();
                symlink(outside.parent().unwrap(), &folder).unwrap();
                format!(
                    "{}/: refusing a symbolic link",
                    base.trim_start_matches("stack/")
                )
            } else {
                symlink(&outside, &source).unwrap();
                if base == "scripts" {
                    "scripts/rename.sh: refusing a symbolic link".to_owned()
                } else {
                    "repo-scripts/rename.sh: is not a regular file".to_owned()
                }
            };
            assert_unread(&outside, || {
                let snapshot = tree.snapshot("app");
                let ctx = snapshot.primary();
                if base == "scripts" {
                    assert!(!ctx.repo_files.contains_key("scripts/rename.sh"));
                } else {
                    assert!(!ctx.citation_files.contains_key("repo-scripts/rename.sh"));
                }
                let errors = registry(&ctx).failures;
                assert!(errors.contains(&diagnostic), "{errors:?}");
            });
        }
    }
}
