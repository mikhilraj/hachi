//! Dependency rules for normalized Gradle projects, independent of the build DSL.
pub mod config;
mod sdk;

use crate::mobile::android_violation;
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

fn testing(from: &str, to: &str, cfg: &str, test: bool) -> Option<String> {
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
    } else if is_sdk
        && to == ":sdk:testing-android"
        && test
        && (matches!(
            from,
            ":sdk:kernel"
                | ":sdk:shared:common:infrastructure"
                | ":sdk:shared:observability:infrastructure"
        ) || from.ends_with(":domain")
            || from.ends_with(":application"))
    {
        format!("JVM SDK project {from} may not depend on {to}")
    } else if to == ":sdk:testing" && matches!(target(from), Some("kotlin-app" | "wear-app")) {
        format!(
            "{to} is a test-only sdk project reserved for SDK tests, use :sdk:testing-android in {from} tests"
        )
    } else if test && (cfg.starts_with("test") || cfg.starts_with("androidTest"))
        || cfg == "screenshotTestImplementation"
            && (from == ":wear:app" || from.starts_with(":wear:feature:"))
        || cfg == "api"
            && to == ":sdk:testing-android"
            && matches!(from, ":core:testing" | ":wear:core:testing")
    {
        return None;
    } else {
        format!("{to} is a test-only sdk project declared outside a test configuration")
    };
    Some(error)
}

pub fn violations(
    from: &str,
    to: &str,
    cfg: &str,
    public: &BTreeSet<String>,
    edge_allowed: &impl Fn(&str, &str) -> bool,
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
    let extra = match to {
        ":sdk:testing" | ":sdk:testing-android" => testing(from, to, cfg, test),
        ":core:testing" if source == "kotlin-app" && from != ":baselineprofile" && !test => {
            Some(format!("{to} is declared by a non-test configuration"))
        }
        ":wear:core:testing" if source == "wear-app" && !test => {
            Some(format!("{to} is declared by a non-test configuration"))
        }
        ":graphics" if from != ":app" && !from.starts_with(":feature:") => Some(format!(
            "{from} -> :graphics is forbidden (only :app and :feature:* may wire it)"
        )),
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
        _ => android_violation(from, to, test).map(|msg| format!("{from} -> {to}: {msg}")),
    };
    errors.extend(extra);
    errors
}
