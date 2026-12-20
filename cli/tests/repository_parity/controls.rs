use super::{Case, Repo, reader, stack};
use shared_kernel_domain::error::HachiError;
use shared_platform_infrastructure::proc::CancelScope;
use std::{
    fs,
    sync::{Arc, atomic::AtomicBool},
};

fn project() -> Repo {
    let repo = Repo::new(&Case::default());
    repo.write(
        ".hachi/config/project.toml",
        "[project]\nname='tin-boat'\ndisplay_name='Tin Boat'\nenv_prefix='TIN'\nc_prefix='tin'\n",
    );
    repo.write("sdk/src/mod.rs", "pub mod account;\n");
    repo.git(&["add", "sdk"]);
    repo
}

#[test]
fn nested_cli_uses_the_selected_project_and_cannot_skip_checks() {
    let repo = project();
    let nested = repo.0.join("child/deep");
    fs::create_dir_all(&nested).unwrap();
    let run = || {
        repo.cli()
            .current_dir(&nested)
            .args(["--repo-dir", "../..", "boundaries"])
            .env("CHECK_BOUNDARIES_SELF_TEST_NESTED", "1")
            .env("CHECK_BOUNDARIES_SELF_TEST_TOKEN", "test-marker")
            .env("CHECK_BOUNDARIES_SELF_TEST_MARKER", repo.0.join("marker"))
            .output()
            .unwrap()
    };
    let clean = run();
    assert!(clean.status.success(), "{clean:?}");
    assert_eq!(clean.stdout, b"check-boundaries: OK\n");
    repo.write("marker", "test-marker\n");
    repo.write(
        "backend/Cargo.toml",
        "[dependencies]\nclient={path='../sdk'}\n",
    );
    repo.git(&["add", "backend"]);
    let blocked = run();
    assert_eq!(blocked.status.code(), Some(1), "{blocked:?}");
    assert!(
        String::from_utf8_lossy(&blocked.stdout).contains("rust-backend -> rust-sdk"),
        "{blocked:?}"
    );
    let absent = repo
        .cli()
        .env("HACHI_LOCAL_PATH", repo.0.join("absent-stack"))
        .arg("boundaries")
        .output()
        .unwrap();
    assert!(
        !absent.status.success() && absent.stdout.is_empty(),
        "{absent:?}"
    );
    assert!(
        String::from_utf8_lossy(&absent.stderr).contains("absent-stack"),
        "{absent:?}"
    );
}

#[test]
fn cargo_path_climbs_out_of_a_single_segment() {
    // Original case 71 resolves workspace/backend/../../sdk beneath the
    // repository root. Observe its normalized owner through the real reader.
    let findings = reader()(
        &[(
            "backend/Cargo.toml".into(),
            "[dependencies]\nclient={path='/repo/workspace/backend/../../sdk'}\n".into(),
        )]
        .into(),
    );
    assert!(
        findings
            .iter()
            .any(|m| m.contains("rust-backend -> rust-sdk")),
        "{findings:?}"
    );
}

#[cfg(unix)]
#[test]
fn newline_in_an_indexed_name_cannot_hide_a_violation() {
    // The legacy line-based reader refused this path entirely. The native
    // index is NUL-delimited. Preserve the name and escape the report line.
    let repo = project();
    let name = "web/apps/portal/src/a\nb.ts";
    repo.write(name, "export const x=1;\n");
    repo.git(&["add", "web"]);
    let run = || repo.cli().arg("boundaries").output().unwrap();
    let ok = run();
    assert!(ok.status.success(), "{ok:?}");
    repo.write(name, "import { Secret } from '../../../../backend/src';\n");
    let out = run();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout)
            .contains(r"web/apps/portal/src/a\nb.ts:1: import specifier"),
        "{out:?}"
    );
}

#[test]
fn module_diagnostics_and_summary_keep_separate_streams() {
    let repo = project();
    repo.write("sdk/src/mod.rs", "pub fn wrong() {}\n");
    let out = repo.cli().arg("module-files").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(out.stdout, b"sdk/src/mod.rs:1: pub fn wrong() {}\n");
    assert_eq!(
        out.stderr,
        b"check_module_files: 1 violation(s); a module file only names its children (L-148)\n"
    );
}

#[test]
fn cancelled_inspections_never_publish_a_success() {
    // The process supervisor tests exercise actual signal delivery. Exercise
    // all three native readers using the same request-local cancellation path.
    let repo = project();
    let scope = CancelScope::enter(Arc::new(AtomicBool::new(true)));
    assert!(matches!(
        boundaries_infrastructure::repository::run(&repo.0, stack()),
        Err(HachiError::Cancelled)
    ));
    assert!(matches!(
        module_files_infrastructure::repository::run(&repo.0),
        Err(HachiError::Cancelled)
    ));
    assert!(matches!(
        rename_infrastructure::run(&repo.0, stack(), true, false),
        Err(HachiError::Cancelled)
    ));
    drop(scope);
    assert!(
        module_files_infrastructure::repository::run(&repo.0)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn bare_rename_reports_the_plan_and_preserves_the_tree() {
    let repo = project();
    let source = "Tin Boat release\n";
    repo.write("notes.md", source);
    repo.git(&["add", "notes.md"]);
    let check = repo.cli().args(["rename", "--check"]).output().unwrap();
    assert_eq!(check.status.code(), Some(1), "{check:?}");
    assert!(
        String::from_utf8_lossy(&check.stdout).contains("notes.md:1:Tin Boat release"),
        "{check:?}"
    );
    let out = repo.cli().arg("rename").output().unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stdout).ends_with("No files were changed.\n"),
        "{out:?}"
    );
    assert_eq!(fs::read_to_string(repo.0.join("notes.md")).unwrap(), source);
}
