//! Production dependencies belong to a first-party layer, a shared adapter
//! or an explicitly named site. Workspace pins describe versions and paths.
//! Ownership is checked at the consuming manifest, using the resolved package.
use super::{Edge, Kind, Sanctions, Unit, normalized, role};
use shared_architecture_domain::paths::SDK_HOST;
use std::collections::BTreeMap;

fn workspace(dir: &str) -> Option<&str> {
    let root = dir.split('/').next()?;
    matches!(
        root,
        "backend" | "sdk" | "runtime" | "wasm" | "graphics" | "contracts" | "desktop"
    )
    .then_some(root)
}

/// Only registered workspace roots own a crates/ directory. Keep this
/// separate from fixed owner checks, reported once at the declaring package.
fn member(dir: &str) -> Option<&str> {
    let (base, name) = dir.split_once("/crates/")?;
    (base == SDK_HOST || workspace(base) == Some(base)).then_some(name)
}

/// Recognize production Rust sources even in a partial repository snapshot.
pub fn source_package(path: &str) -> Option<&str> {
    if !path.ends_with(".rs") {
        return None;
    }
    let root = workspace(path)?;
    // A module or capability may itself be named "src".
    path.match_indices("/src/")
        .map(|(i, _)| &path[..i])
        .chain(path.strip_suffix("/build.rs"))
        .find(|&dir| {
            dir == root
                || dir == SDK_HOST
                || role(dir).is_some()
                || member(dir).is_some() && Unit::path(dir).is_some()
        })
}

/// A Cargo target compiles the file as part of its own package. Permission to
/// depend on another crate never grants permission to adopt its source root.
pub fn target_source_problem(dir: &str, raw: &str, resolved: Option<&str>) -> Option<String> {
    let root = workspace(dir)?;
    let Some(dest) = resolved else {
        return Some(format!(
            "'{raw}' resolves outside the repo or through an invalid link"
        ));
    };
    let Some(rest) = dest.strip_prefix(dir).and_then(|p| p.strip_prefix('/')) else {
        return Some(format!(
            "'{raw}' resolves to '{dest}' outside its package '{dir}'"
        ));
    };
    // A composition package may itself contain workspace members. Recognize
    // their physical slots even when a partial checkout omits their manifests.
    if dir == root || dir == SDK_HOST {
        let (slot, _) = rest.split_once('/')?;
        let child = format!("{dir}/{slot}");
        if slot == "crates"
            || role(&child).is_some()
            || matches!(child.as_str(), "desktop/tests" | SDK_HOST | "sdk/fuzz")
        {
            return Some(format!(
                "'{raw}' resolves to '{dest}' in a different Cargo package"
            ));
        }
    }
    None
}

/// Called after enclosure has established a valid crate layer. Partial source
/// snapshots and Cargo manifests must resolve the same fixed workspace owner.
fn fixed_owner(root: &str, owner: &str) -> Option<String> {
    use shared_architecture_domain::layers::GRAPHICS_OWNERS;
    let (name, layer) = owner.rsplit_once('/')?;
    let allowed = match root {
        "graphics" => match name {
            "shared/math" => matches!(layer, "domain" | "infrastructure"),
            "shared/testing" => layer == "infrastructure",
            _ => GRAPHICS_OWNERS
                .iter()
                .any(|(n, layers)| *n == name && layers.contains(&layer)),
        },
        "desktop" => match name {
            "shell" => true,
            "shared/tauri" | "shared/json" => matches!(layer, "presentation" | "infrastructure"),
            "shared/platform" => matches!(layer, "domain" | "infrastructure"),
            "shared/logging" => matches!(layer, "domain" | "application" | "infrastructure"),
            _ => false,
        },
        _ => true,
    };
    (!allowed).then(|| format!("unregistered {root} crate owner {owner}"))
}

pub fn workspace_placement(dir: &str) -> Option<String> {
    let root = workspace(dir)?;
    if let Some(owner) = member(dir) {
        return fixed_owner(root, owner);
    }
    if dir == root || role(dir).is_some() || matches!(dir, "desktop/tests" | SDK_HOST) {
        return None;
    }
    Some(format!(
        "Cargo manifest outside {root}/crates/ and registered composition or tooling roots (S-65)"
    ))
}

#[derive(Default)]
pub struct Ownership {
    owners: BTreeMap<(String, String), String>,
}

impl Ownership {
    pub fn check(&mut self, edge: &Edge<'_>, sanctioned: &Sanctions) -> Option<String> {
        let dir = edge.directory;
        let root = workspace(dir)?;
        let dep = edge.declaration;
        let kind = dep.kind;
        let name = normalized(&edge.effective.name);
        if !matches!(kind, Kind::Normal | Kind::Build) {
            return None;
        }
        // Contract identities are fixed by the stack even in a partial
        // inventory that lacks the consumer's workspace root.
        let contract = matches!(
            name.as_str(),
            "shared-kernel-domain"
                | "shared-api-domain"
                | "shared-api-application"
                | "shared-api-infrastructure"
                | "shared-api-presentation"
                | "shared-serialization-infrastructure"
                | "shared-serialization-presentation"
        );
        if dep.inherit && std::ptr::eq(dep, edge.effective) && !contract {
            return Some(format!("unresolved workspace dependency '{}'", dep.key));
        }
        if root == "graphics"
            && let Some(dst) = edge.destination.and_then(|p| p.strip_prefix("graphics/"))
            && !graphics_root_allows(dir, dst)
        {
            return Some(format!(
                "forbidden graphics crate edge {dir} -> graphics/{dst} (S-65)"
            ));
        }
        if let Some(dst) = edge.effective.destination.as_deref() {
            if Unit::path(dst).is_some() && member(dst).is_some()
                || role(dst).is_some()
                || dst == "desktop/tests"
            {
                return None;
            }
            return Some(format!(
                "dependency '{}' has no Cargo layer owner at '{dst}'",
                dep.key
            ));
        }
        // A local crate, a versioned contract or an explicitly sanctioned
        // application is first-party. A layer-like suffix alone is insufficient.
        if edge
            .destination
            .and_then(Unit::path)
            .is_some_and(|owner| owner.id() == name)
            || contract
            || Unit::path(dir).is_some_and(|src| sanctioned.contains(&(src.id(), name.clone())))
        {
            return None;
        }
        let cli = dep.cli || edge.effective.cli;
        let allowed = match grant(root, dir, &name, kind, cli) {
            Some(granted) => granted,
            None if member(dir).is_some_and(|owner| owner.starts_with("shared/"))
                && dir.ends_with("/infrastructure") =>
            {
                let first = self
                    .owners
                    .entry((root.into(), name.clone()))
                    .or_insert_with(|| dir.into());
                if dir != first {
                    return Some(format!(
                        "external crate '{name}' already owned by {first} in {root}/ (S-65)"
                    ));
                }
                true
            }
            None => false,
        };
        (!allowed).then(|| format!("external crate '{name}' (via '{}') is not owned by {dir} in this dependency table (S-65)", dep.key))
    }
}

// Some(true/false) fixes a named grant or exclusion. None delegates to the
// one-owner rule for product-specific driven libraries.
fn grant(root: &str, dir: &str, name: &str, kind: Kind, cli: bool) -> Option<bool> {
    let normal = kind == Kind::Normal;
    let serialization = matches!(
        dir,
        "contracts/crates/shared/serialization/presentation"
            | "contracts/crates/shared/serialization/infrastructure"
    );
    Some(match name {
        "cc" => dir == "sdk/crates/shared/native/infrastructure" && kind == Kind::Build,
        "cbindgen" => dir == "sdk/xtask" && normal,
        "uniffi" => {
            normal
                && if cli {
                    dir == "sdk/xtask"
                } else {
                    matches!(dir, "sdk" | "sdk/crates/shared/common/presentation")
                        || dir
                            .strip_prefix("sdk/crates/")
                            .and_then(|p| p.split_once('/'))
                            .is_some_and(|(owner, layer)| {
                                owner != "shared" && layer == "presentation"
                            })
                }
        }
        _ if dir.ends_with("/xtask") => root != "contracts",
        "thiserror" => {
            !serialization
                && !matches!(
                    dir,
                    "desktop/crates/shared/logging/domain"
                        | "desktop/crates/shared/logging/application"
                )
        }
        "serde" | "serde-json" => {
            normal
                && (serialization
                    || matches!(
                        dir,
                        "desktop/crates/shared/json/presentation"
                            | "desktop/crates/shared/json/infrastructure"
                    ))
        }
        "ts-rs" => normal && dir == "contracts/crates/shared/serialization/presentation",
        "wasm-bindgen" => {
            normal
                && matches!(
                    dir,
                    "sdk/crates/shared/wasm/presentation"
                        | "wasm/crates/shared/wasm/presentation"
                        | "wasm/cdylib"
                        | "graphics/crates/webgpu/presentation"
                        | "graphics/webgpu-cdylib"
                )
        }
        "tauri-build" => kind == Kind::Build && dir == "desktop/src-tauri",
        "tauri" => {
            normal
                && matches!(
                    dir,
                    "desktop/src-tauri" | "desktop/crates/shared/tauri/presentation"
                )
        }
        "axum" | "tower" | "tower-http" => {
            normal && dir == "backend/crates/shared/web/presentation"
        }
        _ if root == "contracts" => false,
        _ if root == "graphics" => normal && graphics(dir, name),
        "webpki-roots" if root == "sdk" => {
            normal
                && matches!(
                    dir,
                    "sdk/crates/shared/http/infrastructure"
                        | "sdk/crates/shared/websocket/infrastructure"
                )
        }
        _ => {
            let capability = match (root, name) {
                ("desktop", "tokio") => "tauri",
                ("desktop", "windows" | "zbus" | "keyring" | "zeroize" | "getrandom") => "platform",
                ("desktop", "tracing" | "tracing-subscriber" | "tracing-appender") => "logging",
                ("backend" | "sdk", "tokio" | "tokio-util") => "async",
                ("backend" | "sdk", "uuid") => "id",
                ("backend" | "sdk", "reqwest") => "http",
                ("backend" | "sdk", "tracing" | "tracing-subscriber") => "observability",
                ("backend", "sqlx") => "persistence",
                ("sdk", "rusqlite") => "sqlite",
                ("sdk", "tokio-tungstenite" | "futures-util") => "websocket",
                ("sdk", "image") => "image",
                ("sdk", "audiopus" | "ogg") => "codec",
                ("sdk", "blake3") => "hash",
                ("sdk", "zeroize") => "secrets",
                ("sdk", "ed25519-dalek") => "signature",
                _ => return None,
            };
            dir == format!("{root}/crates/shared/{capability}/infrastructure")
        }
    })
}

// These three packages live outside crates/ and have no Unit layer.
// Resolve inherited aliases before checking the physical renderer and host.
fn graphics_root_allows(dir: &str, dst: &str) -> bool {
    match dir {
        "graphics/android-cdylib" => matches!(
            dst,
            "crates/android/presentation"
                | "crates/vulkan/infrastructure"
                | "crates/graphics/application"
        ),
        "graphics/webgpu-cdylib" => matches!(
            dst,
            "crates/webgpu/presentation"
                | "crates/webgpu/infrastructure"
                | "crates/graphics/application"
        ),
        "graphics/xtask" => matches!(
            dst,
            "crates/graphics/domain" | "crates/graphics/application"
        ),
        _ => true,
    }
}

fn graphics(dir: &str, name: &str) -> bool {
    match dir {
        "graphics/crates/shared/math/infrastructure" => matches!(name, "glam" | "bytemuck"),
        "graphics/crates/vulkan/infrastructure" => matches!(name, "ash" | "log"),
        "graphics/crates/android/presentation" => {
            matches!(name, "jni" | "ndk" | "android-logger" | "log")
        }
        "graphics/crates/metal/infrastructure" => name == "objc2-metal",
        "graphics/crates/webgpu/infrastructure" => {
            matches!(name, "web-sys" | "js-sys" | "wasm-bindgen-futures")
        }
        "graphics/crates/webgpu/presentation" => name == "wasm-bindgen-futures",
        "graphics/crates/shared/testing/infrastructure" => name == "png",
        _ => false,
    }
}
