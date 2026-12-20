use boundaries_domain::native::{self, Unit};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn normalize(base: &str, value: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in base.split('/').chain(value.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn repo_include(path: &str, target: Option<&str>) -> bool {
    if path.starts_with("web/") {
        return matches!(
            path.split('/').nth(1),
            Some("apps" | "extensions" | "packages")
        );
    }
    target.is_some() || path.starts_with(".hachi/") || path.starts_with(".code-generation-config/")
}

pub(super) struct Headers<'a> {
    tracked: &'a BTreeSet<String>,
    suffix: BTreeMap<&'a str, Vec<&'a str>>,
}

impl<'a> Headers<'a> {
    pub fn index<'r>(
        tracked: &'a BTreeSet<String>,
        target_for_path: impl Fn(&str) -> Option<&'r str>,
    ) -> Self {
        let mut suffix = BTreeMap::<&str, Vec<&str>>::new();
        for path in tracked {
            if target_for_path(path).is_some() {
                for (i, _) in path.match_indices('/') {
                    suffix.entry(&path[i + 1..]).or_default().push(path);
                }
            }
        }
        Self { tracked, suffix }
    }
    pub fn resolve<'r>(
        &self,
        path: &str,
        src: &str,
        header: &str,
        quoted: bool,
        root: &str,
        target_for_path: impl Fn(&str) -> Option<&'r str>,
    ) -> Option<String> {
        if header.starts_with('/') {
            let abs = normalize("", header)?;
            let relative = abs
                .strip_prefix(root.trim_matches('/'))?
                .strip_prefix('/')?;
            return Some(relative.to_owned());
        }
        let dir = path.rsplit_once('/').map_or("", |p| p.0);
        let local = normalize(dir, header);
        if header == ".."
            || header.starts_with("../")
            || quoted
                && local
                    .as_ref()
                    .is_some_and(|name| self.tracked.contains(name))
        {
            return local;
        }
        let Some(rel) = normalize("", header) else {
            return local;
        };
        let dst = target_for_path(&rel);
        if (dst.is_some() || self.tracked.contains(&rel) || repo_include(&rel, dst))
            && !src.is_empty()
            && dst != Some(src)
            && self
                .suffix
                .get(rel.as_str())
                .is_some_and(|list| list.iter().any(|p| target_for_path(p) == Some(src)))
        {
            // A tracked -I header shadows an otherwise plausible workspace prefix.
            return None;
        }
        if self.tracked.contains(&rel) || repo_include(&rel, dst) {
            return Some(rel);
        }
        if src == "c-lib" {
            for base in ["c/src", "c/include", "c/tests/support", "c/fuzz/support"] {
                let candidate = format!("{base}/{rel}");
                if self.tracked.contains(&candidate) {
                    return Some(candidate);
                }
            }
            if header.ends_with("_core.h") {
                return Some(format!("c/include/{header}"));
            }
            if header.contains("_native_") && header.contains('/') {
                return Some(format!("c/src/{rel}"));
            }
        }
        quoted.then_some(local).flatten()
    }

    fn installed(&self, target: &str, header: &str) -> Option<&str> {
        if target.ends_with("-sdk") || header.matches('/').count() < 2 {
            return None;
        }
        self.suffix.get(header)?.iter().copied().find(|path| {
            let Some((owner, installed)) = path.split_once("/include/") else {
                return false;
            };
            if !owner.starts_with(&format!("{target}/modules/")) {
                return false;
            }
            let unit = Unit::from_path(path);
            let Some((_, qualified)) = installed.split_once('/') else {
                return false;
            };
            let short = qualified.strip_prefix("shared/").unwrap_or(qualified);
            qualified.starts_with(&format!("{}/{}/", unit.module, unit.layer))
                && [installed, qualified, short].contains(&header)
        })
    }

    fn local(&self, target: &str, header: &str, resolved: Option<&str>) -> Option<String> {
        if let Some(rel) =
            resolved.filter(|p| p.starts_with(&format!("{target}/")) && self.tracked.contains(*p))
        {
            return Some(rel.to_owned());
        }
        for base in ["modules", "modules/shared", "include"] {
            let candidate = format!("{target}/{base}/{header}");
            if self.tracked.contains(&candidate) {
                return Some(candidate);
            }
        }
        self.installed(target, header).map(str::to_owned)
    }

    // A build may put either the project or its src/ on the include path.
    // Only infer a wiring header when it is tracked and no local header won.
    fn wiring_header(&self, target: &str, header: &str) -> Option<&str> {
        let relative = header.strip_prefix("src/").unwrap_or(header);
        if !matches!(
            relative.split_once('/')?.0,
            "bootstrap" | "composition" | "wiring"
        ) {
            return None;
        }
        self.tracked
            .get(&format!("{target}/src/{relative}"))
            .map(String::as_str)
    }

    pub fn problem(
        &self,
        path: &str,
        target: &str,
        header: &str,
        resolved: Option<&str>,
        current: bool,
    ) -> Option<String> {
        let source = Unit::from_path(path);
        if let Some(contract) =
            resolved.filter(|r| r.starts_with("contracts/crates/shared/api/presentation/"))
        {
            return native::owner_problem(target, source, contract);
        }
        let local = self.local(target, header, resolved);
        if current
            && let Some(dest) = local
                .as_deref()
                .or_else(|| self.wiring_header(target, header))
                .or(resolved)
            && let Some(reason) = native::composition_problem(target, source, dest)
        {
            return Some(reason);
        }
        let module = source.module;
        let fallback;
        let dest = if let Some(physical) = local.as_deref() {
            Unit::from_path(physical)
        } else if let Some(rel) = header
            .strip_prefix(&format!("{target}/modules/"))
            .or_else(|| header.strip_prefix("modules/"))
        {
            Unit::from_modules(rel)
        } else if header.starts_with("shared/") || header.starts_with(&format!("{module}/")) {
            Unit::from_modules(header)
        } else if module
            .strip_prefix("shared/")
            .is_some_and(|name| header.starts_with(&format!("{name}/")))
        {
            fallback = format!("shared/{header}");
            Unit::from_modules(&fallback)
        } else if let Some((layer, _)) = header.split_once('/').filter(|(s, _)| native::is_layer(s))
        {
            Unit { module, layer }
        } else if let Some((_, qualified)) = header
            .split_once('/')
            .filter(|(_, s)| s.starts_with(&format!("{module}/")))
        {
            Unit::from_modules(qualified)
        } else if let Some(rel) = resolved.filter(|s| s.starts_with(&format!("{target}/modules/")))
        {
            Unit::from_path(rel)
        } else {
            Unit::default()
        };
        if !dest.layer.is_empty() || !dest.module.is_empty() {
            return native::module_problem(target, source, dest, header);
        }
        if local.is_some() {
            return None;
        }
        native::header_problem(target, source, header)
    }
}
