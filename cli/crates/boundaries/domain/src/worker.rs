//! The worker is a single package. Only its factory can see every adapter.
//! External names are module names, independent of their spelling in a lockfile.
use std::collections::BTreeSet;

/// A production module below workers/{package}/src/{package}/.
pub struct Source<'a> {
    pub package: &'a str,
    pub file: &'a str,
}

impl<'a> Source<'a> {
    pub fn locate(path: &'a str) -> Option<Result<Self, String>> {
        let (owner, path) = path.strip_prefix("workers/")?.split_once('/')?;
        let (package, file) = path.strip_prefix("src/")?.split_once('/')?;
        if !file.ends_with(".py") {
            return None;
        }
        Some(if owner == package {
            Ok(Self { package, file })
        } else {
            Err(format!(
                "Python worker package '{package}' must match worker directory '{owner}'"
            ))
        })
    }

    pub fn violation(&self, name: &str, workers: &BTreeSet<&str>, current: bool) -> Option<String> {
        let (root, tail) = name.split_once('.').unwrap_or((name, ""));
        if root != self.package {
            if workers.contains(root) {
                return Some(format!(
                    "forbidden Python worker package edge {} -> {root}",
                    self.package
                ));
            }
            let owners = external_owners(root)?;
            if owners.iter().any(|owner| {
                if owner.ends_with('/') {
                    self.file.starts_with(owner)
                } else {
                    self.file == *owner
                }
            }) {
                return None;
            }
            let allowed = if owners.is_empty() {
                "no production owner".to_string()
            } else {
                owners.join(", ")
            };
            return Some(format!("forbidden Python worker import {root} ({allowed})"));
        }
        let layer = self.file.split('/').next()?;
        let target = tail.split('.').next()?;
        if self.file == "main.py" || layer == target || target.is_empty() {
            return None;
        }
        let denied = match (layer, target) {
            (_, "main") => true,
            ("api", "infrastructure") | ("infrastructure", "api") => true,
            ("application" | "constants" | "observability", "api" | "infrastructure") => true,
            // The logger uses its own constants and the application's
            // error definitions. A reverse import creates a cycle at startup.
            ("observability", "constants") => current,
            ("application", "observability") if self.file == "application/errors.py" => current,
            ("observability", "application") => {
                tail != "application.errors" && !tail.starts_with("application.errors.")
            }
            ("constants", "application") => true,
            _ => false,
        };
        denied.then(|| format!("forbidden Python worker layer edge {layer} -> {target}"))
    }
}

// python-worker/design-rules/_cross_cutting/dependencies/external-dependencies.toml
fn external_owners(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "httpx" | "anyio" => &["infrastructure/http/http_client.py"],
        "idna" => &["infrastructure/browser/playwright_renderer.py"],
        "fastapi" => &["main.py", "api/routes/", "api/dependencies.py"],
        "starlette" => &["api/dependencies.py"],
        "pydantic" => &["api/schemas/", "infrastructure/config/settings.py"],
        "pydantic_settings" => &["infrastructure/config/settings.py"],
        "uvicorn" | "httpcore" | "requests" => &[],
        _ => return None,
    })
}
