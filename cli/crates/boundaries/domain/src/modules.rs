//! Validate the production layer slot before language-specific imports.
//! Deeper directories can legitimately share names with other layers.
use crate::native::native_target;
use shared_architecture_domain::layers::profile;
use shared_architecture_domain::paths::SDK_HOST;

pub fn placement(target: &str, path: &str) -> Option<String> {
    let (_, relative) = path.split_once('/')?;
    let ext = path.rsplit_once('.')?.1;
    let scripts = matches!(
        ext,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts"
    );
    if ext == "rs" {
        return cargo_slot(path);
    }
    match (target, ext) {
        ("kotlin-sdk" | "kotlin-app" | "wear-app", "kt") => {
            let project = crate::android::source_project(path)?;
            return crate::android::project_problem(&project).or_else(|| {
                let local = project.strip_prefix(":wear").unwrap_or(&project);
                local
                    .strip_prefix(":feature:")?
                    .contains(':')
                    .then(|| format!("presentation features own one project, not {project}"))
            });
        }
        ("python-worker", "py") => {
            let source = crate::worker::Source::locate(path)?.ok()?;
            if matches!(source.file, "__init__.py" | "main.py")
                || matches!(
                    source.file.split_once('/'),
                    Some((
                        "api" | "application" | "infrastructure" | "constants" | "observability",
                        _
                    ))
                )
            {
                return None;
            }
            return Some(
                "worker source outside its package layers or main.py composition root".into(),
            );
        }
        ("swift-sdk", "swift") => {
            let (name, _) = path
                .strip_prefix("ios/swift-sdk/Sources/")?
                .split_once('/')?;
            return crate::apple::flat_shared(name).then(|| {
                format!("flat shared Swift SDK target '{name}' is missing a layer suffix (S-68)")
            });
        }
        ("c-lib", "c") if path.starts_with("c/src/common/") => {
            return Some("c/src/common/ is a header-only native kernel".into());
        }
        ("react-web" | "browser-extension", _) if scripts => return script_slot(target, path),
        _ => {}
    }
    let surface = profile(target)?.surface()?;
    let layers = match target {
        "typescript-sdk" if scripts => {
            let src = relative.strip_prefix("src/")?;
            let (root, owner) = src.split_once('/')?;
            if matches!(root, "kernel" | "composition") {
                return None;
            }
            if !matches!(root, "modules" | "shared") {
                return Some(format!("unknown TypeScript SDK production folder {root}"));
            }
            owner.split_once('/').map(|(_, tail)| tail)
        }
        "wasm-runtime" if scripts => {
            let src = relative.strip_prefix("worker/src/")?;
            if src.starts_with("composition/") || src.rsplit_once('.')?.0 == "index" {
                return None;
            }
            Some(src)
        }
        _ => {
            let native = native_target(target)
                && matches!(ext, "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx");
            let goose = target.starts_with("goose-")
                && matches!(ext, "goose" | "build")
                && !path.contains("/build/")
                && !path.contains("/out/");
            if !native && !goose {
                return None;
            }
            let modules = relative.strip_prefix("modules/")?;
            let owner = modules.strip_prefix("shared/").unwrap_or(modules);
            owner.split_once('/').map(|(_, tail)| tail)
        }
    };
    let layer = layers
        .and_then(|s| s.split_once('/'))
        .map(|(layer, _)| layer);
    (!matches!(layer, Some("domain" | "application" | "infrastructure"))
        && layer != Some(surface))
        .then(|| format!("invalid {target} module layer (expected domain, application, infrastructure or {surface})"))
}

/// Verify the owning crate from the source path even in an incomplete checkout.
/// Prefer a recognized package before falling back to an invalid slot for
/// diagnostics. A feature called src can precede the source directory.
fn cargo_slot(path: &str) -> Option<String> {
    use crate::cargo;
    if path.starts_with("contracts/src/") {
        return Some("contracts/ is a virtual workspace without a root package (S-65)".into());
    }
    let (root, rest) = path.split_once("/crates/")?;
    if !matches!(
        root,
        "contracts" | "backend" | "sdk" | SDK_HOST | "runtime" | "desktop" | "graphics" | "wasm"
    ) {
        return None;
    }
    // The existing Cargo inventory reports reserved kernel paths for every file type.
    if matches!(root, "sdk" | SDK_HOST | "backend") && rest.starts_with("shared/kernel/") {
        return None;
    }
    let crate_path = cargo::source_package(path)
        .or_else(|| path.split_once("/src/").map(|(parent, _)| parent))?;
    cargo::enclosure(crate_path, &cargo::Manifest::default())
        .or_else(|| cargo::workspace_placement(crate_path))
}

fn script_slot(target: &str, path: &str) -> Option<String> {
    let package = crate::web::Package::parse(path)?;
    let source = package.rest.strip_prefix("src/")?;
    let (slot, _) = source.split_once('/')?;
    let allowed = match (target, package.category) {
        ("react-web", "apps") => {
            matches!(
                slot,
                "app" | "routes" | "features" | "entities" | "shared" | "transport"
            ) || slot == "ipc" && package.name == "desktop"
        }
        ("browser-extension", "extensions") => matches!(
            slot,
            "popup"
                | "options"
                | "content"
                | "injected"
                | "offscreen"
                | "background"
                | "shared"
                | "messages"
        ),
        _ => true,
    };
    (!allowed).then(|| format!("unknown {target} production folder {slot}"))
}
