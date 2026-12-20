use super::{Manifest, ModulePolicy, SDK_CABI, Sanctions, normalized};
use shared_architecture_domain::layers::Layer;

pub fn role(dir: &str) -> Option<&'static str> {
    match dir {
        "backend"
        | "sdk"
        | "runtime"
        | "desktop/src-tauri"
        | "graphics/android-cdylib"
        | "graphics/webgpu-cdylib"
        | "wasm/cdylib" => Some("composition root"),
        _ if dir.split_once('/').is_some_and(|(_, rest)| rest == "xtask") => Some("xtask"),
        _ => None,
    }
}

pub(super) fn contract_leaf(dir: &str) -> bool {
    matches!(
        dir,
        "contracts/crates/shared/kernel/domain"
            | "contracts/crates/shared/serialization/infrastructure"
            | "contracts/crates/shared/serialization/presentation"
    )
}

fn layer(name: &str) -> bool {
    name != "api" && Layer::parse(name).is_some()
}

fn snake(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.split('_').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

pub fn enclosure(dir: &str, manifest: &Manifest) -> Option<String> {
    if dir.starts_with("contracts/crates/") && !super::contract(dir) {
        return Some(format!("unregistered contract crate {dir} (S-65)"));
    }
    let (workspace, parts) = dir.split_once("/crates")?;
    if !matches!(
        workspace.split('/').next()?,
        "contracts" | "backend" | "sdk" | "runtime" | "wasm" | "desktop" | "graphics"
    ) {
        return None;
    }
    if parts.is_empty() {
        return Some("crate directly under crates/ is not strictly enclosed in <module>/{domain, application, infrastructure, presentation} (S-65)".into());
    }
    let parts = parts.strip_prefix('/')?.split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        [name] if layer(name) => Some("crate under crates/ has no module segment before layer (not strictly enclosed in <module>/{domain, application, infrastructure, presentation}; S-65)".into()),
        ["shared",last] if layer(last)=> Some("crate under crates/shared/ has no <capability> segment before layer (must be crates/shared/<capability>/{domain, application, infrastructure, presentation}; S-65)".into()),
        [owner,last] if *owner!="shared" && layer(last) => None,
        ["shared",_,last] if layer(last) => None,
        ["shared",cap,sub,last] if layer(last) && (workspace=="backend" || workspace=="sdk" && *sub=="macros")=>{
            let lib = format!("shared_{cap}_{sub}_{last}");
            let expected = normalized(&lib);
            if !snake(sub) || layer(sub) {
                Some("shared submodule must be snake_case and cannot be a layer name (S-65)".into())
            } else if manifest.package.as_ref().is_some_and(|p| p!=&expected) {
                Some(format!("expected shared package name {expected} (S-65)"))
            } else if manifest.lib.as_ref().is_some_and(|p| p!=&lib) {
                Some(format!("expected shared library name {lib} (S-65)"))
            } else { None }
        }
        _=>Some("crate is not strictly enclosed in crates/<module>/<layer> or crates/shared/<capability>/<layer> (S-65)".into()),
    }
}

#[derive(Copy, Clone, Debug)]
pub struct Unit<'a> {
    owner: &'a str,
    pub layer: &'a str,
    shared: bool,
}

impl<'a> Unit<'a> {
    pub fn path(path: &'a str) -> Option<Self> {
        let (_, path) = path.split_once("/crates/")?;
        let (owner, slot) = path.rsplit_once('/')?;
        layer(slot).then_some(Self {
            owner,
            layer: slot,
            shared: owner.starts_with("shared/"),
        })
    }
    pub fn name(name: &'a str) -> Option<Self> {
        let (owner, slot) = name.rsplit_once('-')?;
        layer(slot).then_some(Self {
            owner,
            layer: slot,
            shared: owner.starts_with("shared-"),
        })
    }
    pub(super) fn contract(self) -> bool {
        matches!(
            self.owner,
            "shared-api" | "shared-kernel" | "shared-serialization"
        )
    }
    pub(super) fn desktop_test_port(self) -> bool {
        matches!(
            self.id().as_str(),
            "shell-domain" | "shared-platform-domain" | "shared-logging-domain"
        )
    }
    pub(super) fn id(self) -> String {
        format!(
            "{}-{}",
            normalized(self.owner).replace('/', "-"),
            self.layer
        )
    }
    pub(super) fn layer_problem(self, dst: &str, label: &str) -> Option<String> {
        let from = Layer::parse(self.layer)?;
        let to = Layer::parse(dst)?;
        (from != to && !from.allows(to)).then(|| {
            format!(
                "forbidden S-65/S-66 layer edge ({} -> {dst} via '{label}')",
                self.layer
            )
        })
    }
    pub(super) fn violation(
        self,
        dir: &str,
        dst: Unit<'_>,
        label: &str,
        sanctioned: &Sanctions,
        policy: ModulePolicy,
    ) -> Option<String> {
        if let Some(problem) = self.layer_problem(dst.layer, label) {
            return Some(problem);
        }
        let from = self.id();
        let to = dst.id();
        let workspace = dir.split('/').next().unwrap_or_default();
        if workspace == "graphics" {
            return (!graphics(&from, &to))
                .then(|| format!("forbidden graphics crate edge {from} -> {to} (S-65)"));
        }
        if workspace == "desktop" && self.owner == "shell" {
            return (!shell(self.layer, &to))
                .then(|| format!("forbidden desktop shell edge {from} -> {to} (S-66)"));
        }
        if workspace == "contracts" && !contracts(&from, &to) {
            return Some(format!(
                "forbidden contract crate edge {from} -> {to} (S-65)"
            ));
        }
        // Only one physical crate fronts the whole SDK. An alias or a
        // host-only package can have the same normalized Cargo name.
        let cabi = match policy {
            ModulePolicy::DddV1 => dir == SDK_CABI,
            ModulePolicy::Legacy => workspace == "sdk" && from == "shared-cabi-presentation",
        };
        if dst.shared
            || normalized(self.owner) == normalized(dst.owner)
            || cabi && dst.layer == "application"
        {
            return None;
        }
        if workspace == "backend"
            && !self.shared
            && self.layer == "application"
            && dst.layer == "application"
            && sanctioned.contains(&(from.clone(), to.clone()))
        {
            return None;
        }
        Some(format!(
            "forbidden cross-module crate edge {from} -> {to} (S-65)"
        ))
    }
}

// Fixed workspaces have tighter owners than ordinary product features.
// Shell adapters implement domain ports. The one SDK dependency belongs
// to shell-infrastructure and is checked at the workspace boundary.
fn shell(layer: &str, to: &str) -> bool {
    match layer {
        "domain" => matches!(to, "shared-platform-domain" | "shared-logging-domain"),
        "application" => matches!(
            to,
            "shell-domain"
                | "shared-platform-domain"
                | "shared-logging-domain"
                | "shared-logging-application"
        ),
        "infrastructure" => matches!(
            to,
            "shell-domain"
                | "shared-json-infrastructure"
                | "shared-tauri-infrastructure"
                | "shared-platform-domain"
                | "shared-platform-infrastructure"
                | "shared-logging-domain"
                | "shared-logging-infrastructure"
        ),
        "presentation" => matches!(
            to,
            "shell-application"
                | "shared-tauri-presentation"
                | "shared-json-presentation"
                | "shared-logging-application"
        ),
        _ => false,
    }
}

fn contracts(from: &str, to: &str) -> bool {
    match from {
        "shared-api-domain" => to == "shared-kernel-domain",
        "shared-api-application" => matches!(to, "shared-kernel-domain" | "shared-api-domain"),
        "shared-api-infrastructure" => matches!(
            to,
            "shared-kernel-domain"
                | "shared-api-domain"
                | "shared-api-application"
                | "shared-serialization-infrastructure"
        ),
        "shared-api-presentation" => matches!(
            to,
            "shared-api-application" | "shared-serialization-presentation"
        ),
        _ => false,
    }
}

fn graphics(from: &str, to: &str) -> bool {
    match from {
        "graphics-domain" | "shared-math-infrastructure" => to == "shared-math-domain",
        "graphics-application" => matches!(to, "graphics-domain" | "shared-math-domain"),
        "android-presentation" | "webgpu-presentation" => to == "graphics-application",
        "vulkan-infrastructure"
        | "webgpu-infrastructure"
        | "metal-infrastructure"
        | "shared-testing-infrastructure" => matches!(
            to,
            "graphics-domain"
                | "graphics-application"
                | "shared-math-domain"
                | "shared-math-infrastructure"
        ),
        _ => false,
    }
}
