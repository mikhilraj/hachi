//! Cargo ownership follows physical paths. Names provide an additional check
//! for version-only contracts and cannot override the physical destination.
mod layout;
mod owners;
pub mod sdk;
mod wire;

use crate::registry::{ModulePolicy, Registry};
pub use layout::{Unit, enclosure, role};
pub use owners::{Ownership, source_package, target_source_problem, workspace_placement};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Normal,
    Build,
    Dev,
    Workspace,
    Patch,
    Replace,
}

#[derive(Debug)]
pub struct Dependency {
    pub line: usize,
    pub key: String,
    pub name: String,
    pub kind: Kind,
    pub inherit: bool,
    pub cabi: bool,
    pub cli: bool,
    /// Path as declared and its normalized, repository-relative destination.
    /// A missing destination with a declared path means outside the repository.
    pub path: Option<String>,
    pub destination: Option<String>,
}

#[derive(Debug, Default)]
pub struct Manifest {
    pub package: Option<String>,
    pub lib: Option<String>,
    pub is_workspace: bool,
    pub native_cli: bool,
    pub workspace: Option<String>,
    pub dependencies: Vec<Dependency>,
}

pub type Sanctions = BTreeSet<(String, String)>;

pub const SHELL: &str = "desktop/crates/shell/infrastructure";
const SDK_CABI: &str = "sdk/crates/shared/cabi/presentation";
const SDK_WASM: &str = "sdk/crates/shared/wasm/presentation";

pub fn normalized(name: &str) -> String {
    name.replace('_', "-")
}

pub fn contract(path: &str) -> bool {
    matches!(
        path,
        "contracts/crates/shared/kernel/domain"
            | "contracts/crates/shared/serialization/presentation"
            | "contracts/crates/shared/serialization/infrastructure"
            | "contracts/crates/shared/api/domain"
            | "contracts/crates/shared/api/application"
            | "contracts/crates/shared/api/infrastructure"
            | "contracts/crates/shared/api/presentation"
    )
}

fn inside(path: &str, root: &str) -> bool {
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|tail| tail.starts_with('/'))
}

/// A path is checked where it was declared, including workspace definitions,
/// test dependencies, patch/replace entries and conditional dependencies.
pub fn path_findings(dir: &str, dep: &Dependency, rules: &Registry, artifact: bool) -> Vec<String> {
    let mut results = Vec::new();
    let Some(raw) = dep.path.as_deref() else {
        return results;
    };
    let Some(dst) = dep.destination.as_deref() else {
        return vec![format!("path dependency '{raw}' resolves outside the repo")];
    };
    let src = rules.owner(dir).unwrap_or("");
    let dest = rules.owner(dst).unwrap_or("");
    if src == dest && !src.is_empty() {
        return results;
    }
    let root = dep.kind == Kind::Workspace;
    if artifact && inside(dst, "contracts") {
        results.push(format!("sibling contracts path '{raw}' is forbidden in mode = \"artifact\" (S-69; consume versioned contract artifacts)"));
    } else if inside(dst, "contracts/crates/shared") {
        match Unit::path(dst) {
            Some(_) if !contract(dst)=>results.push(format!("unregistered contract crate {dst} (S-65)")),
            None=>results.push(format!("cross-workspace contracts path '{raw}' is not strictly enclosed in <capability>/{{domain, application, infrastructure, presentation}} (S-65)")),
            _=>(),
        }
        if !(root && matches!(dir, "backend" | "sdk" | "runtime" | "wasm")) {
            results.push(format!("cross-workspace contracts path '{raw}' is allowed only in {{backend,sdk,runtime,wasm}}/Cargo.toml [workspace.dependencies] ([forbidden_edges] cross_workspace_path)"));
        }
    } else if dir == "wasm"
        && root
        && dst.starts_with("runtime/crates/")
        && Unit::path(dst).is_some_and(|u| matches!(u.layer, "domain" | "application"))
    {
        if artifact {
            results.push(format!("sibling runtime path '{raw}' is forbidden in mode = \"artifact\" (S-69/S-72; consume versioned upstream artifacts)"));
        }
    } else if !(dst == "sdk" && (dir == SHELL || dir == "desktop" && root)) {
        results.push(if dir=="desktop" && dst=="sdk" {
            format!("cross-workspace path '{raw}' in desktop/Cargo.toml is allowed only in [workspace.dependencies] ([forbidden_edges] cross_workspace_path)")
        } else {
            format!("cross-workspace path '{raw}' is not under contracts/crates/shared/ ([forbidden_edges] cross_workspace_path)")
        });
    }
    if dest.is_empty() {
        results.push(format!(
            "path dependency '{raw}' resolves under no registry root"
        ));
    } else if !rules.allows(src, dest) {
        results.push(format!(
            "edge {src} -> {dest} is not in [dependency_flow.edges]"
        ));
    }
    results
}

pub struct Edge<'a> {
    pub directory: &'a str,
    pub declaration: &'a Dependency,
    pub effective: &'a Dependency,
    pub destination: Option<&'a str>,
    pub desktop_sdk: bool,
}

impl Edge<'_> {
    /// The standalone SDK redactor fronts just one application service (S1).
    /// The feature must be a physical workspace dependency. The shared API
    /// can also come from a versioned contract in an artifact consumer.
    fn redactor_dependency(&self, name: &str) -> bool {
        if self.declaration.kind != Kind::Normal {
            return false;
        }
        match self.effective.destination.as_deref() {
            Some("sdk/crates/rules/application") => name == "rules-application",
            Some("contracts/crates/shared/api/application") => name == "shared-api-application",
            None if self.effective.path.is_none() && !self.effective.inherit => {
                matches!(
                    name,
                    "shared-api-application" | "thiserror" | "wasm-bindgen"
                )
            }
            _ => false,
        }
    }

    pub fn findings(&self, sanctioned: &Sanctions, policy: ModulePolicy) -> Vec<String> {
        let Self {
            directory: dir,
            declaration: dep,
            effective,
            destination,
            desktop_sdk,
        } = *self;
        let mut results = Vec::new();
        let name = normalized(&effective.name);
        let workspace = dir.split('/').next().unwrap_or_default();
        let dst = destination.unwrap_or_default();
        if policy == ModulePolicy::DddV1
            && dir == "sdk"
            && matches!(dep.kind, Kind::Normal | Kind::Build)
            && (dst == SDK_WASM || name == "shared-wasm-presentation")
        {
            results.push("the SDK root cannot depend on the standalone WASM redactor (S1)".into());
        }
        if dir == SHELL && dst == "sdk" && !(dep.cabi || effective.cabi) {
            results.push("desktop SDK dependency must enable the cabi feature".into());
        }
        if workspace == "desktop" && matches!(dep.kind, Kind::Normal | Kind::Build) {
            if dst == "desktop/tests"
                || name == "desktop-test-support"
                || name.ends_with("-desktop-tests")
            {
                results.push("desktop-test-support is a development dependency only (S-66)".into());
            }
            if dir == "desktop/tests"
                && let Some(unit) = Unit::path(dst).or_else(|| Unit::name(&name))
                && !unit.desktop_test_port()
            {
                results.push(format!("desktop-test-support may only depend on shell, platform and logging domain ports (via '{}'; S-66)",dep.key));
            }
        }
        if workspace == "desktop"
            && !matches!(dir, "desktop" | SHELL)
            && dep.kind != Kind::Workspace
            && (desktop_sdk || inside(dst, "sdk"))
            && dep.path.is_none()
        {
            results.push(format!("desktop crate other than shell-infrastructure references sdk crate '{}' (cross-workspace path S-18/S-66; [forbidden_edges] cross_workspace_path)",effective.name));
        }
        if matches!(dep.kind, Kind::Normal | Kind::Build)
            && let Some(src) = Unit::path(dir)
        {
            if let Some(role) = role(dst)
                && !(dir == SHELL && dst == "sdk")
            {
                results.push(format!(
                    "crate under crates/ cannot depend on workspace {role} '{}' (S-65/S-66)",
                    effective.name
                ));
            }
            let path_owner = Unit::path(dst);
            let by_name = Unit::name(&name);
            if layout::contract_leaf(dir)
                && (dst.starts_with("contracts/crates/") || by_name.is_some_and(|u| u.contract()))
            {
                results.push(format!("contract kernel and serialization crates cannot depend on another contract crate (via '{}'; S-65)",dep.key));
            } else if policy == ModulePolicy::DddV1 && dir == SDK_WASM {
                if !self.redactor_dependency(&name) {
                    results.push(format!(
                        "forbidden SDK WASM redactor edge to '{}' via '{}' (S1)",
                        effective.name, dep.key
                    ));
                }
            } else {
                if let Some(owner) = path_owner.or(by_name)
                    && let Some(reason) =
                        src.violation(dir, owner, &effective.name, sanctioned, policy)
                {
                    results.push(reason);
                }
                // Checking both forms prevents an innocuous path from
                // masking the actual layer carried in a package name.
                if let (Some(physical), Some(named)) = (path_owner, by_name)
                    && named.layer != physical.layer
                    && let Some(reason) = src.layer_problem(named.layer, &effective.name)
                {
                    results.push(reason);
                }
            }
        }
        if let Some(message) = wire::violation(dir, workspace, dep, &name, dst) {
            results.push(message);
        }
        results
    }
}
