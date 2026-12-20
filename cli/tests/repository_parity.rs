//! Native replay of 2b7cbd2e's repository checks. Each `.cases` line is one
//! JSON fixture. IDs preserve the source run's ordering. Success requires no
//! violations. Rejected inputs retain a diagnostic or an exact finding list.
//!
//! The original 3,457 self-tests comprised 745 repository fixtures here,
//! 2,706 shared lexer cases, a path normalization check and five shell harness
//! controls. We test scope, cancellation and setup failures on the native API.
//! The 2,703 Python lexer checks reused 2,681 of those inputs. Their stronger
//! count assertions stay with the shared cases, leaving 22 additional inputs.
//! The Python repository suite adds 88 fixtures and 12 layer directions.
#[path = "repository_parity/controls.rs"]
mod controls;
#[path = "repository_parity/fixture.rs"]
mod fixture;
#[path = "repository_parity/matrix.rs"]
mod matrix;

use boundaries_infrastructure::{
    inspect::{self, Snapshot},
    registry, repository,
};
use fixture::{Case, Files, Repo, read, stack};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

fn reader() -> impl Fn(&Files) -> Vec<String> {
    policy_reader(true)
}

fn policy_reader(current: bool) -> impl Fn(&Files) -> Vec<String> {
    let source = |path| fs::read_to_string(stack().join(path)).unwrap();
    let mut layout = source(registry::LAYOUT);
    if !current {
        let marker = r#"module_policy = "ddd-v1""#;
        assert_eq!(layout.matches(marker).count(), 1);
        layout = layout.replace(marker, "");
    }
    let rules = registry::parse(&source(registry::REPO), &layout).unwrap();
    move |files| {
        let paths = files.keys().cloned().collect::<BTreeSet<_>>();
        let reserved = rules
            .reserved
            .iter()
            .filter(|p| paths.iter().any(|f| f.starts_with(p.as_str())))
            .cloned()
            .collect();
        inspect::check(
            &Snapshot {
                root: "/repo",
                paths: &paths,
                missing: &BTreeSet::new(),
                reserved: &reserved,
                sources: files,
                links: &BTreeMap::new(),
            },
            &rules,
        )
        .violations
    }
}

fn boundaries(cases: Vec<Case>) {
    let check = reader();
    for case in cases {
        if !case.supported() {
            continue;
        }
        let label = format!("boundary {} {}", case.id, case.test);
        let mut findings = if case.needs_git() {
            let repo = Repo::new(&case);
            let absent = repo.0.join("absent-stack");
            let actual =
                repository::run(&repo.0, if case.absent_stack { &absent } else { stack() });
            if let Some(expected) = &case.error {
                let err = actual.unwrap_err().to_string();
                assert!(err.contains(expected), "{label}: {err}");
                continue;
            }
            actual.unwrap().violations
        } else {
            assert!(case.error.is_none());
            check(&case.files)
        };
        if let Some(expected) = &case.contains {
            assert!(
                !expected.is_empty() && findings.iter().any(|s| s.contains(expected)),
                "{label}: expected {expected:?}, got {findings:?}"
            );
            if let Some(n) = case.count {
                assert_eq!(findings.len(), n, "{label}: {findings:?}")
            }
        } else {
            findings.sort();
            assert_eq!(findings, case.findings, "{label}");
        }
    }
}

const SELF_TESTS: &str = include_str!("repository_parity/boundaries.cases");
const REPOSITORIES: &str = include_str!("repository_parity/repositories.cases");

#[test]
fn historical_pin_replays_the_original_owners_and_test_exceptions() {
    let check = policy_reader(false);
    matrix::layers(&check, false);
    for (cases, ids) in [
        (read(SELF_TESTS, 745), &[98, 169, 176, 177, 239][..]),
        (read(REPOSITORIES, 88), &[22, 38, 39][..]),
    ] {
        for id in ids {
            let case = cases.iter().find(|case| case.id == *id).unwrap();
            let mut findings = check(&case.files);
            findings.sort();
            assert_eq!(findings, case.findings, "historical case {id}");
        }
    }
}

// These successful parser fixtures exercise runtime exports through a
// direct app dependency. Keep the original export check on the older pin.
// The current app must select the runtime even when the type is public.
fn app_reexport_cases(cases: &mut [Case], ids: &[usize], expected: usize) {
    const APP: &str = "android/app/build.gradle.kts";
    let legacy = policy_reader(false);
    let current = reader();
    let mut edges = 0;
    for id in ids {
        let case = cases.iter_mut().find(|c| c.id == *id).unwrap();
        assert!(case.findings.is_empty() && case.contains.is_none());
        let mut legal = case.files.clone();
        if case.needs_git() {
            // The original settings fixture includes non-UTF-8 bytes. The
            // full current replay below also checks the raw Git input.
            let repo = Repo::new(case);
            let settings = "android/settings.gradle.kts";
            let raw = fs::read(repo.0.join(settings)).unwrap();
            legal.insert(settings.into(), String::from_utf8_lossy(&raw).into_owned());
        }
        assert!(legacy(&legal).is_empty(), "historical case {id}");
        for (i, line) in case.files[APP].lines().enumerate() {
            let Some(dep) = line
                .split('"')
                .find(|s| *s == ":sdk:kernel" || s.ends_with(":api"))
            else {
                continue;
            };
            case.findings.push(format!(
                "{APP}:{}: :app may declare only :sdk:runtime directly, not {dep}",
                i + 1
            ));
            legal.insert(APP.into(), legal[APP].replace(dep, ":sdk:runtime"));
            edges += 1;
        }
        assert!(!case.findings.is_empty(), "missing direct edge in {id}");
        assert!(current(&legal).is_empty(), "runtime case {id}");
    }
    assert_eq!(edges, expected);
}

// The parser corpus used direct SDK fakes in successful client tests. Replay
// each original on the legacy pin and its syntax on today's Wear shell, then
// require an owner error at every original project reference on the new pin.
fn client_fake_cases(cases: &mut [Case], expected: usize) {
    let legacy = policy_reader(false);
    let current = reader();
    let mut checked = 0;
    for case in cases {
        if case.contains.is_some() || !case.findings.is_empty() {
            continue;
        }
        let Some((path, script)) = case.files.iter().find(|(path, script)| {
            path.starts_with("android/")
                && !path.starts_with("android/sdk/")
                && script.contains("testImplementation")
                && script.contains(":sdk:testing-android")
        }) else {
            continue;
        };
        let (dir, file) = path.rsplit_once('/').unwrap();
        let shell = Files::from([(
            format!("android/wear/app/{file}"),
            script.replace(":core:testing", ":wear:core:testing"),
        )]);
        let ok = Vec::<String>::new();
        assert_eq!(legacy(&case.files), ok, "legacy {}", case.id);
        assert_eq!(current(&shell), ok, "Wear shell {}", case.id);

        let owner = dir.strip_prefix("android").unwrap().replace('/', ":");
        for (i, line) in script
            .lines()
            .enumerate()
            .filter(|(_, l)| l.contains(":sdk:testing-android"))
        {
            let cfg = if line.contains("androidTestImplementation") {
                "androidTestImplementation"
            } else {
                "testImplementation"
            };
            let reason = if owner.starts_with(":wear") {
                format!(
                    "is outside the Wear app and feature test configurations: {owner} via {cfg}"
                )
            } else {
                format!("may only be declared by :core:testing via api, not {owner} via {cfg}")
            };
            case.findings
                .push(format!("{path}:{}: :sdk:testing-android {reason}", i + 1));
        }
        case.findings.sort();
        checked += 1;
    }
    assert_eq!(checked, expected);
}

#[test]
fn self_test_repositories() {
    let mut cases = read(SELF_TESTS, 745);
    app_reexport_cases(
        &mut cases,
        &[
            104, 118, 123, 129, 130, 132, 134, 139, 140, 141, 144, 146, 148, 150, 151, 154, 155,
            167,
        ],
        23,
    );
    client_fake_cases(&mut cases, 31);
    for (id, finding) in [
        (
            98,
            "android/core/common/build.gradle.kts:2: JVM project :core:common may not depend on Android library :core:testing",
        ),
        (
            169,
            "android/baselineprofile/build.gradle.kts:2: :baselineprofile may not depend on project :sdk:shared:ffi:infrastructure",
        ),
        (
            176,
            "android/baselineprofile/build.gradle.kts:2: :baselineprofile may not depend on project :core:testing",
        ),
        (
            177,
            "android/baselineprofile/build.gradle.kts:2: :baselineprofile may not depend on project :sdk:testing",
        ),
        (
            239,
            "android/wear/core/testing/build.gradle.kts:2: :sdk:testing-android is a test-only sdk project declared outside a test configuration",
        ),
    ] {
        cases
            .iter_mut()
            .find(|case| case.id == id)
            .unwrap()
            .findings
            .push(finding.into());
    }
    // A direct test dependency and a production one on the same line.
    cases.iter_mut().find(|c| c.id == 302).unwrap().count = Some(2);
    boundaries(cases);
}

#[test]
fn shared_lexer_and_additional_expressions() {
    matrix::lexer(reader());
    let mut cases = read(include_str!("repository_parity/lexer.cases"), 22);
    client_fake_cases(&mut cases, 3);
    boundaries(cases);
}

#[test]
fn repository_boundaries() {
    matrix::layers(reader(), true);
    let mut cases = read(REPOSITORIES, 88);
    app_reexport_cases(&mut cases, &[17], 1);
    // The first three dependencies are still private. The fourth is
    // re-exported, but only the runtime may declare it for the phone app.
    cases.iter_mut().find(|c| c.id == 22).unwrap().findings.push(
        "android/app/build.gradle.kts:4: :app may declare only :sdk:runtime directly, not :sdk:device:api".into(),
    );
    // These fixtures place a generic shared clock in every workspace. The two
    // fixed-owner workspaces reject it independently of the deep-shared checks.
    for id in [38, 39] {
        let case = cases.iter_mut().find(|case| case.id == id).unwrap();
        for root in ["desktop", "graphics"] {
            case.findings.push(format!("{root}/crates/shared/clock/domain/Cargo.toml: unregistered {root} crate owner shared/clock/domain"));
        }
        case.findings.sort();
    }
    boundaries(cases);
}

#[test]
fn module_declarations() {
    for case in read(include_str!("repository_parity/module.cases"), 62) {
        if !case.supported() {
            continue;
        }
        let actual = if case.needs_git() {
            let repo = Repo::new(&case);
            module_files_infrastructure::repository::run(&repo.0)
        } else {
            Ok(module_files_infrastructure::check(
                case.files.iter().map(|(p, s)| (p.as_str(), s.as_str())),
            ))
        };
        if let Some(expected) = case.error {
            let err = actual.unwrap_err().to_string();
            assert!(err.contains(&expected), "module {}: {err}", case.id);
        } else {
            assert_eq!(
                actual.unwrap(),
                case.findings,
                "module {} {}",
                case.id,
                case.test
            );
        }
    }
}

#[test]
fn identity_scan() {
    for case in read(include_str!("repository_parity/rename.cases"), 92) {
        if !case.supported() {
            continue;
        }
        let repo = Repo::new(&case);
        let result = rename_infrastructure::run(&repo.0, stack(), true, false).unwrap();
        let label = format!("rename {} {}", case.id, case.test);
        if let Some(expected) = case.error {
            assert_eq!(result.code, 2, "{label}");
            assert!(
                result.stdout.is_empty() && result.stderr.contains(&expected),
                "{label}: {}",
                result.stderr
            );
        } else {
            assert_eq!(result.code, i32::from(case.stdout.is_some()), "{label}");
            assert_eq!(
                result.stdout,
                case.stdout.as_deref().unwrap_or("rename-check: OK\n"),
                "{label}"
            );
            assert_eq!(result.stderr, case.stderr, "{label}");
        }
    }
}
