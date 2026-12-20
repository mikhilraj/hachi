//! Module and owner policies shared by native includes, literal CMake links
//! and Goose imports. Classification uses the declared layer slot only.
mod c_lib;
mod owners;

pub use c_lib::c_lib_problem;
pub use owners::{header_problem, owner_problem};

pub fn native_target(target: &str) -> bool {
    matches!(
        target,
        "c-backend" | "c-sdk" | "c-runtime" | "cpp-backend" | "cpp-sdk" | "cpp-runtime"
    )
}

pub fn is_layer(name: &str) -> bool {
    matches!(
        name,
        "domain" | "application" | "infrastructure" | "api" | "presentation"
    )
}

#[derive(Default, Debug, Clone, Copy)]
pub struct Unit<'a> {
    pub module: &'a str,
    pub layer: &'a str,
}

impl<'a> Unit<'a> {
    pub fn from_modules(path: &'a str) -> Self {
        let mut parts = path.split('/');
        let mut module = parts.next().unwrap_or("");
        if module == "shared"
            && let Some(cap) = parts.next()
        {
            module = &path[.."shared/".len() + cap.len()];
        }
        let layer = parts.next().filter(|s| is_layer(s)).unwrap_or("");
        Self { module, layer }
    }
    pub fn from_path(path: &'a str) -> Self {
        let Some((target, rest)) = path.split_once('/') else {
            return Self::default();
        };
        if let Some(module) = rest.strip_prefix("modules/") {
            return Self::from_modules(module);
        }
        if target.ends_with("-sdk") && rest.starts_with("kernel/") {
            return Self {
                module: "",
                layer: "kernel",
            };
        }
        if target == "goose-sdk" && rest.starts_with("api/") {
            return Self {
                module: "",
                layer: "api",
            };
        }
        if let Some(installed) = rest.strip_prefix("include/") {
            let unit = Self::from_modules(installed);
            if !unit.layer.is_empty() {
                return unit;
            }
            if let Some((_, entry)) = installed.split_once('/') {
                if target.ends_with("-sdk") {
                    return Self {
                        module: "",
                        layer: if entry.starts_with("kernel/") {
                            "kernel"
                        } else {
                            "api"
                        },
                    };
                }
                if target.ends_with("-runtime") && matches!(entry, "runtime.h" | "runtime.hpp") {
                    return Self {
                        module: "",
                        layer: "presentation",
                    };
                }
            }
        }
        Self::default()
    }
}

/// Workspace src/ wires the modules together. SDK generated projections are
/// separate from wiring, and module-local src/ directories stay in their layer.
pub fn composition_problem(target: &str, source: Unit<'_>, dest: &str) -> Option<String> {
    let rest = dest.strip_prefix(target)?.strip_prefix("/src/")?;
    if source.layer.is_empty() || target.ends_with("-sdk") && rest.starts_with("generated/") {
        return None;
    }
    Some(format!(
        "forbidden {target} layer edge {} -> composition root via '{dest}'",
        source.layer
    ))
}

pub fn module_problem(
    target: &str,
    source: Unit<'_>,
    dest: Unit<'_>,
    spelling: &str,
) -> Option<String> {
    let Unit {
        module: from,
        layer: src,
    } = source;
    let Unit {
        module: to,
        layer: dst,
    } = dest;
    let goose = target.starts_with("goose-");
    if src.is_empty() || dst == "kernel" {
        return None;
    }
    if src == "kernel" && !to.is_empty() {
        return Some(if goose {
            format!("goose-sdk/kernel must not import module {spelling}")
        } else {
            format!("SDK kernel must not depend on module '{spelling}'")
        });
    }
    if matches!(
        (src, dst),
        (
            "domain",
            "application" | "infrastructure" | "presentation" | "api"
        ) | ("application", "infrastructure" | "presentation" | "api")
            | ("infrastructure", "presentation" | "api")
            | ("api" | "presentation", "domain" | "infrastructure")
    ) {
        let family = if goose {
            "S-81/S-82/S-83 Goose"
        } else if target.starts_with("cpp-") {
            "S-75/S-76/S-77 C++"
        } else {
            "S-78/S-79/S-80 C"
        };
        let detail = if goose {
            spelling.to_owned()
        } else {
            format!("'{spelling}'")
        };
        return Some(format!(
            "forbidden {family} layer edge {src} -> {dst} via {detail}"
        ));
    }
    if from.is_empty() || to.is_empty() || from == to {
        return None;
    }
    // A shared capability may not reach into a product module. SDK peers
    // share their surface only via common/api or core/application.
    if !to.starts_with("shared/")
        || (target.ends_with("-sdk")
            && src == dst
            && matches!(src, "application" | "api")
            && !matches!(
                (src, to),
                ("application", "shared/core") | ("api", "shared/common")
            ))
    {
        return Some(if goose {
            format!("forbidden cross-module Goose import {from} -> {to} via {spelling}")
        } else {
            format!("forbidden cross-module dependency {from} -> {to} via '{spelling}'")
        });
    }
    None
}

pub fn include_problem(source: &str, dest: &str, inc: &str, allowed: bool) -> Option<String> {
    if source == dest {
        return None;
    }
    if dest.is_empty() {
        return Some(format!("include '{inc}' resolves under no registry root"));
    }
    if matches!(source, "swift-sdk" | "c-lib") && dest == "rust-sdk" {
        return Some(format!(
            "include '{inc}' reaches a rust-sdk source path (the {source} edge is artefact-only: [dependency_flow.edges])"
        ));
    }
    if matches!(source, "swift-sdk" | "kotlin-sdk") && dest == "_cross_target" {
        return Some(format!(
            "include '{inc}' reaches a _cross_target path (the {source} -> _cross_target edge is artefact-only: [dependency_flow.edges], S-69)"
        ));
    }
    (!allowed).then(|| format!("include edge {source} -> {dest} is not in [dependency_flow.edges]"))
}
