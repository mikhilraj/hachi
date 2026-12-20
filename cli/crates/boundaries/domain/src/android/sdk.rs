//! S-68. Match complete project identities before applying the layer matrix.
use super::config;

const KERNEL: &str = ":sdk:kernel";
const RUNTIME: &str = ":sdk:runtime";
const COMMON: &str = ":sdk:shared:common:api";
pub(super) const CORE_INFRA: &str = ":sdk:shared:core:infrastructure";
pub(super) const FFI: &str = ":sdk:shared:ffi:infrastructure";
const KEYSTORE: &str = ":sdk:shared:keystore:infrastructure";

#[derive(Clone, Copy)]
struct Layer<'a> {
    shared: bool,
    owner: &'a str,
    name: &'a str,
}

fn layer(project: &str) -> Option<Layer<'_>> {
    let (module, name) = project.strip_prefix(":sdk:")?.rsplit_once(':')?;
    let shared = module.starts_with("shared:");
    let owner = module.strip_prefix("shared:").unwrap_or(module);
    if owner.contains(':')
        || matches!(
            owner,
            "" | "shared" | "kernel" | "runtime" | "testing" | "testing-android" | "fixture"
        )
        || !matches!(name, "domain" | "application" | "infrastructure" | "api")
    {
        return None;
    }
    Some(Layer {
        shared,
        owner,
        name,
    })
}

pub(super) fn valid(project: &str) -> bool {
    matches!(
        project,
        KERNEL | RUNTIME | ":sdk:testing" | ":sdk:testing-android" | ":sdk:fixture"
    ) || layer(project).is_some()
}

/// JVM-only rows of the SDK layer table. Test libraries do not grant
/// access to Android platform classes in these projects.
pub(super) fn jvm(project: &str) -> bool {
    matches!(
        project,
        KERNEL
            | ":sdk:testing"
            | ":sdk:shared:common:infrastructure"
            | ":sdk:shared:observability:infrastructure"
    ) || project.starts_with(":sdk:")
        && (project.ends_with(":domain") || project.ends_with(":application"))
}

pub(super) fn feature_api(project: &str) -> bool {
    layer(project).is_some_and(|l| !l.shared && l.name == "api")
}

pub(super) fn public(project: &str) -> bool {
    matches!(project, KERNEL | RUNTIME | COMMON) || feature_api(project)
}

fn allowed_shared(source: Layer<'_>, to: &str) -> bool {
    if to == KERNEL {
        return true;
    }
    match (source.owner, source.name) {
        (_, "domain") | ("common", "api") | ("common" | "ffi" | "keystore", "infrastructure") => {
            false
        }
        (_, "application") => {
            layer(to).is_some_and(|l| l.shared && source.owner == l.owner && l.name == "domain")
        }
        ("observability", "infrastructure") => matches!(
            to,
            ":sdk:shared:observability:domain" | ":sdk:shared:observability:application"
        ),
        ("core", "infrastructure") => matches!(
            to,
            ":sdk:shared:core:domain"
                | ":sdk:shared:core:application"
                | ":sdk:shared:gate:domain"
                | ":sdk:shared:observability:domain"
                | ":sdk:shared:observability:application"
                | ":sdk:shared:observability:infrastructure"
                | FFI
        ),
        _ => true,
    }
}

fn allowed_feature(from: Layer<'_>, dep: Layer<'_>) -> bool {
    if !dep.shared {
        return true;
    }
    match from.name {
        "infrastructure" => matches!(
            (dep.owner, dep.name),
            ("core" | "gate", "domain")
                | ("observability", "domain" | "application" | "infrastructure")
        ),
        "application" if dep.name == "application" => matches!(dep.owner, "core" | "observability"),
        "api" if matches!(dep.name, "api" | "application") => matches!(
            (dep.owner, dep.name),
            ("core" | "observability", "application") | ("common", "api")
        ),
        _ => true,
    }
}

pub(super) fn validate(from: &str, to: &str, cfg: &str, out: &mut Vec<String>) {
    if !valid(to) {
        out.push(format!(
            ":sdk:* dependency {to} lacks a valid DDD layer suffix (S-68)"
        ));
    }
    if to == FFI && from != CORE_INFRA {
        out.push(format!(
            "only {CORE_INFRA} may depend on {FFI} ({from}; S-68)"
        ));
    }
    if to == KEYSTORE && from != RUNTIME {
        out.push(format!("only {RUNTIME} may depend on {KEYSTORE} ({from})"));
    }
    let dep = layer(to);
    if to == ":sdk:fixture" {
        out.push(format!("{from} may never depend on :sdk:fixture (S-68)"));
        return;
    }
    match from {
        KERNEL => out.push(format!(
            "{KERNEL} must have zero :sdk:* dependencies ({to}; S-68)"
        )),
        ":sdk:fixture" => {
            if to != RUNTIME {
                out.push(format!("{from} may depend only on {RUNTIME}, not {to}"));
            } else if config::api(cfg) {
                out.push(format!("{from} may not export {RUNTIME} via {cfg}"));
            }
        }
        ":sdk:testing-android" => {
            if !matches!(to, KERNEL | COMMON) && !feature_api(to) {
                out.push(format!(
                    "{from} may depend only on {KERNEL}, {COMMON} and :sdk:{{module}}:api, not {to}"
                ));
            }
        }
        ":sdk:testing" => {
            if !matches!(
                to,
                KERNEL | ":sdk:shared:core:domain" | ":sdk:shared:gate:domain"
            ) && !dep.is_some_and(|l| !l.shared && l.name == "domain")
            {
                out.push(format!("{from} may depend only on {KERNEL}, :sdk:shared:core:domain, :sdk:shared:gate:domain and :sdk:{{module}}:domain, not {to}"));
            }
        }
        RUNTIME => {
            if !config::private(cfg) && !public(to) {
                out.push(format!("{RUNTIME} may not expose internal project {to} via api(...) (or underivable configuration {cfg}) (S-68)"));
            }
        }
        _ => {
            let Some(source) = layer(from) else { return };
            if source.shared && !allowed_shared(source, to) {
                out.push(if source.name == "domain" {
                    format!("{from} may depend only on {KERNEL}, not {to}")
                } else {
                    format!("shared SDK project {from} may not depend on {to}")
                });
                return;
            }
            if !source.shared && dep.is_some_and(|l| !allowed_feature(source, l)) {
                out.push(format!("{from} may not depend on {to}"));
            }
            if !config::private(cfg) {
                if source.name != "api" {
                    out.push(format!("internal SDK layer {from} may not expose {to} via api(...) (or underivable configuration {cfg})"));
                } else if !matches!(to, KERNEL | COMMON) {
                    out.push(format!("{from} may expose only {KERNEL} or {COMMON} via api(...) (or underivable configuration {cfg}), not {to}"));
                }
            }
            if to == RUNTIME {
                out.push(format!("{from} -> {RUNTIME} is forbidden (composition root cannot be imported by layers; S-68)"));
            } else if to == CORE_INFRA {
                out.push(format!(
                    "only {RUNTIME} may depend on {CORE_INFRA} ({from})"
                ));
            } else if to == ":sdk:shared:observability:domain" && source.name == "domain" {
                out.push(format!(
                    "domain layer may not log or depend on {to} ({from})"
                ));
            }
            if let Some(dest) = dep {
                if !dest.shared && source.shared {
                    out.push(format!(
                        "shared SDK project {from} may not depend on feature module {to}"
                    ));
                } else if !dest.shared && source.owner != dest.owner {
                    out.push(format!(
                        "cross-module SDK edge {from} -> {to} is forbidden (S-68)"
                    ));
                }
                if !matches!(
                    (source.name, dest.name),
                    ("domain", "domain")
                        | ("application", "domain" | "application")
                        | (
                            "infrastructure",
                            "domain" | "application" | "infrastructure"
                        )
                        | ("api", "application" | "api")
                ) {
                    out.push(format!(
                        "forbidden SDK DDD layer edge {} -> {} ({from} -> {to}; S-68)",
                        source.name, dest.name
                    ));
                }
            }
        }
    }
}
