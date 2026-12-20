//! Validate the production layer slot before language-specific imports.
//! Deeper directories can legitimately share names with other layers.
use crate::native::native_target;
use shared_architecture_domain::layers::profile;

pub fn placement(target: &str, path: &str) -> Option<String> {
    let (_, relative) = path.split_once('/')?;
    let ext = path.rsplit_once('.')?.1;
    let scripts = matches!(
        ext,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts"
    );
    let surface = profile(target)?.surface()?;
    let layers = match target {
        "typescript-sdk" if scripts => {
            let src = relative.strip_prefix("src/")?;
            let (root, owner) = src.split_once('/')?;
            if !matches!(root, "modules" | "shared") {
                return None;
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
