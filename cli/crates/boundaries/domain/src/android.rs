//! Dependency rules for normalized Gradle projects, independent of the build DSL.
pub mod config;
pub mod libraries;
mod sdk;

use crate::{
    mobile::{android_host_sdk, android_violation},
    registry::ModulePolicy,
};
use std::collections::BTreeSet;

pub fn target(project: &str) -> Option<&'static str> {
    Some(match project {
        p if p.starts_with(":sdk:") => "kotlin-sdk",
        ":app" | ":baselineprofile" => "kotlin-app",
        p if [":app:", ":feature:", ":core:"]
            .iter()
            .any(|s| p.starts_with(s)) =>
        {
            "kotlin-app"
        }
        p if p == ":wear" || p.starts_with(":wear:") => "wear-app",
        ":graphics" => "graphics",
        _ => return None,
    })
}

pub fn default_edge(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        ("kotlin-app" | "wear-app", "kotlin-sdk") | ("kotlin-app", "graphics")
    )
}

pub fn project_problem(project: &str) -> Option<String> {
    (project.starts_with(":sdk:") && !sdk::valid(project))
        .then(|| format!(":sdk:* project {project} lacks a valid DDD layer suffix (S-68)"))
}

/// A feature's API needs a real settings declaration and an actual runtime re-export.
pub fn exported(dependency: &str, cfg: &str, includes: &BTreeSet<String>) -> bool {
    config::api(cfg)
        && !config::test(cfg)
        && sdk::public(dependency)
        && (!sdk::feature_api(dependency) || includes.contains(dependency))
}

fn testing(from: &str, to: &str, cfg: &str, test: bool, policy: ModulePolicy) -> Option<String> {
    let is_sdk = from.starts_with(":sdk:");
    let error = if from == ":baselineprofile" {
        return None;
    } else if from == ":sdk:testing-android" {
        format!(
            "{from} may depend only on :sdk:kernel, :sdk:shared:common:api and :sdk:{{module}}:api, not {to}"
        )
    } else if from == ":sdk:testing" {
        format!("{from} may not depend on {to}")
    } else if is_sdk && to == ":sdk:testing" && from.ends_with(":api") {
        format!("{from} may not depend on :sdk:testing even in tests")
    } else if is_sdk && test && config::api(cfg) {
        format!("{from} may not export SDK test fakes {to} via {cfg}")
    } else if is_sdk && to == ":sdk:testing-android" && test && sdk::jvm(from) {
        format!("JVM SDK project {from} may not depend on {to}")
    } else if to == ":sdk:testing" && matches!(target(from), Some("kotlin-app" | "wear-app")) {
        let reason = match (policy, from) {
            (ModulePolicy::DddV1, ":core:common" | ":wear:core:common") => {
                "JVM hosts cannot use :sdk:testing-android either"
            }
            (ModulePolicy::DddV1, _) if target(from) == Some("kotlin-app") => {
                "phone tests use :sdk:testing-android through :core:testing"
            }
            (ModulePolicy::DddV1, _) if !crate::mobile::wear_surface_fakes(from, cfg) => {
                "only Wear app and feature tests use :sdk:testing-android"
            }
            _ => &format!("use :sdk:testing-android in {from} tests"),
        };
        format!("{to} is a test-only sdk project reserved for SDK tests, {reason}")
    } else if test && (cfg.starts_with("test") || cfg.starts_with("androidTest"))
        || cfg == "screenshotTestImplementation"
            && (from == ":wear:app" || from.starts_with(":wear:feature:"))
        || cfg == "api"
            && to == ":sdk:testing-android"
            && (from == ":core:testing"
                || policy == ModulePolicy::Legacy && from == ":wear:core:testing")
    {
        return None;
    } else {
        format!("{to} is a test-only sdk project declared outside a test configuration")
    };
    Some(error)
}

/// Compatibility entry point for callers without a versioned stack.
pub fn violations(
    from: &str,
    to: &str,
    cfg: &str,
    public: &BTreeSet<String>,
    edge_allowed: &impl Fn(&str, &str) -> bool,
) -> Vec<String> {
    violations_with_policy(from, to, cfg, public, edge_allowed, ModulePolicy::Legacy)
}

pub fn violations_with_policy(
    from: &str,
    to: &str,
    cfg: &str,
    public: &BTreeSet<String>,
    edge_allowed: &impl Fn(&str, &str) -> bool,
    policy: ModulePolicy,
) -> Vec<String> {
    let Some(source) = target(from) else {
        return vec![];
    };
    if source == "kotlin-sdk" && from == to {
        return vec![format!("SDK self-dependency {to} (S-68)")];
    }
    let mut errors = Vec::new();
    if let Some(dest) = target(to)
        && source != dest
        && !edge_allowed(source, dest)
    {
        errors.push(format!(
            "Gradle edge {source} -> {dest} ({to}) is not in [dependency_flow.edges]"
        ));
    }
    let test = config::test(cfg);
    let current = policy == ModulePolicy::DddV1;
    let extra = match to {
        ":graphics" if from != ":app" && !from.starts_with(":feature:") => Some(format!(
            "{from} -> :graphics is forbidden (only :app and :feature:* may wire it)"
        )),
        _ if current && matches!(from, ":baselineprofile" | ":wear:lint") => {
            Some(format!("{from} may not depend on project {to}"))
        }
        ":baselineprofile" if current && (from != ":app" || !config::baseline_profile(cfg)) => {
            Some(format!(
                "{to} is reserved for :app via baselineProfile, not {from} via {cfg}"
            ))
        }
        ":wear:lint"
            if current && (cfg != "lintChecks" || !crate::mobile::wear_lint_consumer(from)) =>
        {
            Some(format!(
                "{to} is reserved for Wear Android modules via lintChecks, not {from} via {cfg}"
            ))
        }
        ":core:testing" if current && test && from == ":core:common" => Some(format!(
            "JVM project {from} may not depend on Android library {to}"
        )),
        // Phone tests reach the SDK fakes through :core:testing's main api
        // edge. Wear declares them directly in the app and the feature plugin.
        ":sdk:testing-android" if current && test && source == "kotlin-app" => Some(format!(
            "{to} may only be declared by :core:testing via api, not {from} via {cfg}"
        )),
        ":sdk:testing-android" if current && test && source == "wear-app" => {
            (!crate::mobile::wear_surface_fakes(from, cfg)).then(|| {
                format!(
                    "{to} is outside the Wear app and feature test configurations: {from} via {cfg}"
                )
            })
        }
        ":sdk:testing" | ":sdk:testing-android" => testing(from, to, cfg, test, policy),
        ":core:testing" if source == "kotlin-app" && from != ":baselineprofile" && !test => {
            Some(format!("{to} is declared by a non-test configuration"))
        }
        ":wear:core:testing" if source == "wear-app" && !test => {
            Some(format!("{to} is declared by a non-test configuration"))
        }
        _ if to.starts_with(":sdk:") && source == "kotlin-sdk" => {
            sdk::validate(from, to, cfg, &mut errors);
            None
        }
        _ if to.starts_with(":sdk:")
            && source == "wear-app"
            && !matches!(to, ":sdk:runtime" | ":sdk:kernel") =>
        {
            Some(format!(
                "wear may use only :sdk:runtime and :sdk:kernel, not {to}"
            ))
        }
        _ if to.starts_with(":sdk:")
            && source == "kotlin-app"
            && from != ":baselineprofile"
            && !public.contains(to) =>
        {
            Some(format!("{to} is not a public sdk project"))
        }
        _ if current && to.starts_with(":sdk:") && matches!(source, "kotlin-app" | "wear-app") => {
            match android_host_sdk(from) {
                Some(owner) if owner == to => None,
                Some(owner) => Some(format!(
                    "{from} may declare only {owner} directly, not {to}"
                )),
                None => Some(format!("{from} may not declare SDK project {to}")),
            }
        }
        _ => android_violation(from, to, test).map(|msg| format!("{from} -> {to}: {msg}")),
    };
    errors.extend(extra);
    errors
}

/// Only Android production modules own Kotlin sources here. Build logic and
/// separate test source sets have different dependency contracts.
pub fn source_project(path: &str) -> Option<String> {
    let path = path.strip_prefix("android/")?.strip_suffix(".kt")?;
    // Kotlin also compiles .kt files in Android's Java source roots.
    let (dir, _) = path
        .split_once("/src/main/kotlin/")
        .or_else(|| path.split_once("/src/main/java/"))
        .or_else(|| path.split_once("/src/release/kotlin/"))
        .or_else(|| path.split_once("/src/release/java/"))?;
    let project = format!(":{}", dir.replace('/', ":"));
    target(&project).map(|_| project)
}

/// A Kotlin package prefix is evidence of a project only if it agrees with the
/// source's physical Gradle project. Unrelated vendor namespaces stay opaque.
pub fn source_problem(
    project: &str,
    package: &str,
    import: &str,
    allowed: &impl Fn(&str, &str) -> bool,
) -> Option<String> {
    if let Some(problem) = libraries::import_problem(project, import) {
        return Some(format!("{project}: {problem}"));
    }
    let local = match project {
        // The composition root and generated bindings omit the project suffix.
        ":sdk:runtime" => ".sdk".into(),
        ":sdk:shared:ffi:infrastructure" => ".sdk.shared.ffi".into(),
        ":sdk:testing-android" => ".sdk.testing.surfaces".into(),
        _ => project.replace(':', "."),
    };
    let (base, rest) = package.rsplit_once(&local)?;
    if !rest.is_empty() && !rest.starts_with('.') {
        return None;
    }
    if project == ":sdk:runtime"
        && !matches!(
            rest.split('.').nth(1),
            None | Some("bootstrap" | "wiring" | "runtime")
        )
    {
        return None;
    }
    let path = import.strip_prefix(base)?.strip_prefix('.')?;
    let parts = path.split('.').collect::<Vec<_>>();
    let to = match parts.as_slice() {
        ["sdk", "shared", "ffi", ..] => ":sdk:shared:ffi:infrastructure".to_owned(),
        ["sdk", "testing", "surfaces", ..] => ":sdk:testing-android".to_owned(),
        ["sdk"] | ["sdk", "NotificationExtras", ..] | ["sdk", "bootstrap" | "wiring"] => {
            ":sdk:runtime".to_owned()
        }
        ["sdk", "bootstrap" | "wiring", name, ..] if name.starts_with(char::is_uppercase) => {
            ":sdk:runtime".to_owned()
        }
        ["sdk", name, ..] if name.ends_with("Sdk") && name.starts_with(char::is_uppercase) => {
            ":sdk:runtime".to_owned()
        }
        ["sdk", "shared", _, _, ..] => format!(":{}", parts[..4].join(":")),
        ["sdk", "kernel" | "runtime" | "testing" | "fixture", ..] => format!(":sdk:{}", parts[1]),
        ["sdk", _, _, ..] | ["wear", "feature" | "core", _, ..] => {
            format!(":{}", parts[..3].join(":"))
        }
        ["wear", _, ..] | ["feature" | "core", _, ..] => format!(":{}", parts[..2].join(":")),
        ["app" | "graphics" | "baselineprofile", ..] => format!(":{}", parts[0]),
        _ => return None,
    };
    if project == to || to.starts_with(":sdk:") && !sdk::valid(&to) {
        return None;
    }
    // Importing a re-exported public type does not imply a direct project
    // dependency. Kernel-only roles still resolve kernel imports directly.
    let dep = if !project.starts_with(":sdk:")
        && (sdk::feature_api(&to)
            || to == ":sdk:shared:common:api"
            || to == ":sdk:kernel" && android_host_sdk(project) == Some(":sdk:runtime"))
    {
        ":sdk:runtime"
    } else {
        &to
    };
    let config = if project == ":core:testing" && dep == ":sdk:testing-android" {
        "api"
    } else {
        "implementation"
    };
    static PUBLIC: std::sync::LazyLock<BTreeSet<String>> =
        std::sync::LazyLock::new(|| BTreeSet::from([":sdk:runtime".into(), ":sdk:kernel".into()]));
    violations_with_policy(project, dep, config, &PUBLIC, allowed, ModulePolicy::DddV1)
        .into_iter()
        .next()
}
