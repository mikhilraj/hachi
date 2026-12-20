//! Web package, React slice, extension context and SDK/worker dependency policy.
use shared_architecture_domain::layers::Layer;

/// Default cross-target source dependency. The active registry may tighten it.
pub fn default_edge(source: &str, target: &str) -> bool {
    source == "browser-extension" && target == "react-web"
}

#[derive(Clone, Copy, Debug)]
pub struct Package<'a> {
    pub category: &'a str,
    pub name: &'a str,
    pub rest: &'a str,
}
impl<'a> Package<'a> {
    pub fn parse(path: &'a str) -> Option<Self> {
        let mut parts = path.strip_prefix("web/")?.splitn(3, '/');
        let category = parts.next()?;
        let name = parts.next()?;
        if !matches!(category, "apps" | "packages" | "extensions" | "tooling") || name.is_empty() {
            return None;
        }
        Some(Self {
            category,
            name,
            rest: parts.next().unwrap_or(""),
        })
    }
    pub fn id(&self) -> String {
        format!("{}/{}", self.category, self.name)
    }
    pub fn target(&self) -> &'static str {
        if self.category == "extensions" {
            "browser-extension"
        } else {
            "react-web"
        }
    }
}

pub fn forbidden_root(root: &str) -> bool {
    matches!(
        root,
        "backend"
            | "sdk"
            | "contracts"
            | "android"
            | "c"
            | "workers"
            | "graphics"
            | "desktop"
            | "ios"
            | "macos"
            | "scripts"
            | ".hachi"
            | ".code-generation-config"
            | "ts-sdk"
            | "runtime"
            | "wasm"
    )
}

fn package_allowed(source: Package<'_>, target: Package<'_>, current: bool) -> bool {
    let dest = target.name;
    match (source.category, source.name, dest) {
        ("apps", "staff-console" | "desktop", "charts") | ("apps", "desktop", "wasm-graphics") => {
            false
        }
        (
            "apps",
            _,
            "ui" | "api-client" | "i18n" | "generated-types" | "charts" | "wasm-graphics",
        )
        | ("apps", "web", "audio" | "wasm-redactor")
        | ("packages", "ui", "i18n")
        | ("packages", "api-client" | "i18n" | "audio", "generated-types")
        | ("packages", "charts", "ui") => true,
        ("extensions", _, _) => match context(source.rest).0 {
            // The catalog extractor uses the root barrel. Worker contexts
            // import only the DOM-free entry points.
            "messages" if current => {
                source.rest == "src/messages/uiMessages.ts"
                    && dest == "i18n"
                    && target.rest.is_empty()
            }
            "manifest" if current => {
                dest == "i18n" && matches!(target.rest, "locale" | "extension")
            }
            "background" | "shared" if current && dest == "i18n" => {
                matches!(target.rest, "locale" | "extension" | "errors")
            }
            "popup" | "options" => matches!(dest, "ui" | "i18n" | "generated-types"),
            "injected" => matches!(dest, "ui" | "i18n"),
            "offscreen" => dest == "wasm-redactor",
            "content" | "shared" => matches!(dest, "i18n" | "generated-types"),
            "background" => matches!(
                dest,
                "api-client" | "generated-types" | "i18n" | "wasm-redactor"
            ),
            "manifest" => dest == "i18n",
            _ => matches!(
                dest,
                "ui" | "api-client" | "i18n" | "generated-types" | "wasm-redactor"
            ),
        },
        _ => false,
    }
}

/// Package edges are checked for manifests, path aliases and source imports alike.
pub fn package_violations(
    source: Option<Package<'_>>,
    dest: Package<'_>,
    what: &str,
    dev: bool,
    current: bool,
) -> Vec<String> {
    let mut errors = Vec::new();
    let target = dest.name;
    if dest.category == "tooling" && !dev && source.is_none_or(|s| s.category != "tooling") {
        errors.push(format!(
            "tooling/{target} is a development dependency only ([package_graph])"
        ));
    }
    let Some(source) = source else { return errors };
    let src = source.name;
    if (source.category, src) == (dest.category, target) {
        if what == "manifest dependency" {
            errors.push(format!(
                "forbidden package edge {src} -> {target} (self-dependency)"
            ));
        } else if let Some(reason) = local_problem(source, dest) {
            errors.push(reason);
        }
        return errors;
    }
    if dest.category == "packages" {
        if !package_allowed(source, dest, current) {
            if source.category == "apps"
                && matches!(
                    (src, target),
                    ("staff-console" | "desktop", "charts") | ("desktop", "wasm-graphics")
                )
            {
                errors.push(format!("{src} cannot depend on {target} ([package_graph])"));
            } else {
                errors.push(format!(
                    "forbidden package edge {src} -> {target} ([package_graph])"
                ));
            }
        }
        if dest.rest.split('/').next() == Some("src") {
            errors.push(format!("{what} reaches web/packages/{target}/src/, a package source tree (only the package entry may be imported; [forbidden_edges] web_to_web)"));
        }
    }
    let msg = match (source.category, dest.category) {
        ("apps", "apps") | ("extensions", "extensions") => {
            format!("crosses from web/{} to web/{}", source.id(), dest.id())
        }
        ("packages", "apps" | "extensions") => {
            format!("reaches web/{}/ from a package", dest.category)
        }
        ("extensions", "apps") => "reaches web/apps/ from an extension".into(),
        ("apps", "extensions") => "reaches web/extensions/".into(),
        _ => return errors,
    };
    errors.push(format!("{what} {msg} ([forbidden_edges] web_to_web)"));
    errors
}

fn context(path: &str) -> (&str, &str) {
    let path = path.strip_prefix("src/").unwrap_or("");
    path.split_once('/').unwrap_or((path, ""))
}
fn stem(path: &str) -> &str {
    match path.rsplit_once('.') {
        Some((name, "js" | "ts" | "jsx" | "tsx" | "mjs" | "mts" | "cjs" | "cts")) => name,
        _ => path,
    }
}
fn entry(path: &str) -> bool {
    !path.contains('/')
        || path
            .split_once('/')
            .is_some_and(|(_, file)| stem(file) == "index")
}

fn local_problem(source: Package<'_>, dest: Package<'_>) -> Option<String> {
    let (src, from) = context(source.rest);
    let (dst, to) = context(dest.rest);
    if src.is_empty() || dst.is_empty() {
        return None;
    }
    match source.category {
        "apps" => {
            let known = |layer| {
                matches!(
                    layer,
                    "app" | "routes" | "features" | "entities" | "shared" | "transport" | "ipc"
                )
            };
            if !known(src) || !known(dst) {
                return None;
            }
            let allowed = match (src, dst) {
                ("features" | "entities", _) if src == dst => {
                    from.split('/').next() == to.split('/').next()
                }
                _ if src == dst => true,
                ("routes", "features" | "entities") | ("features", "entities") => entry(to),
                ("routes", "app") => {
                    matches!(stem(from), "_authenticated" | "sign-in" | "auth.callback")
                        && (matches!(stem(to), "session" | "oidc" | "providers/useSession")
                            || to.starts_with("session/")
                            || to.starts_with("oidc/"))
                }
                ("app", "routes") => {
                    matches!(stem(from), "router/routeTree.gen" | "router/router")
                        || matches!(stem(to), "routeTree.gen" | "router")
                }
                ("app", "transport" | "ipc")
                | ("app" | "routes" | "features" | "entities", "shared")
                | ("transport", "ipc") => true,
                _ => false,
            };
            (!allowed)
                .then(|| format!("forbidden react-web layer edge {src} -> {dst} ({from} -> {to})"))
        }
        "extensions" => {
            let known = |c| {
                matches!(
                    c,
                    "popup"
                        | "options"
                        | "background"
                        | "content"
                        | "injected"
                        | "offscreen"
                        | "shared"
                        | "manifest"
                        | "messages"
                )
            };
            if src == dst || !known(src) || !known(dst) {
                return None;
            }
            let allowed = match (src, dst) {
                ("content", "injected") => stem(to) == "root/mountInjectedRoot",
                ("popup" | "options" | "injected", "messages") => stem(to) == "uiMessage",
                ("background", "shared") => true,
                (_, "shared") => match stem(to).split('/').next().unwrap_or("") {
                    "protocol" => matches!(
                        src,
                        "popup" | "options" | "injected" | "content" | "offscreen"
                    ),
                    "constants" => matches!(
                        src,
                        "options" | "injected" | "content" | "offscreen" | "manifest"
                    ),
                    "errors" | "browser" => {
                        matches!(src, "options" | "offscreen")
                            || (src == "messages" && stem(to) == "errors/ExtensionError")
                    }
                    "i18n" => {
                        matches!(src, "content" | "manifest")
                            || (matches!(src, "popup" | "options")
                                && stem(to) == "i18n/compiledCatalogs")
                    }
                    _ => false,
                },
                _ => false,
            };
            (!allowed).then(|| {
                format!("forbidden browser-extension context edge {src} -> {dst} ({from} -> {to})")
            })
        }
        _ => None,
    }
}

fn layer(path: &str) -> Option<(&str, &str)> {
    if let Some(src) = path.strip_prefix("ts-sdk/src/") {
        if matches!(src.split('/').next()?, "modules" | "shared") {
            let mut parts = src.split('/');
            let kind = parts.next()?;
            let name = parts.next()?;
            let category = parts.next()?;
            let module = &src[..kind.len() + 1 + name.len()];
            return matches!(
                category,
                "domain" | "application" | "infrastructure" | "api"
            )
            .then_some((category, module));
        }
        if src == "kernel" || src.starts_with("kernel/") {
            return Some(("kernel", ""));
        }
    } else if let Some(src) = path.strip_prefix("wasm/worker/src/") {
        let category = src.split('/').next()?;
        if matches!(
            category,
            "domain" | "application" | "infrastructure" | "presentation"
        ) {
            return Some((category, ""));
        }
    }
    let src = path.split_once("/src/")?.1;
    (stem(src) == "index" || src == "composition" || src.starts_with("composition/"))
        .then_some(("composition", ""))
}

/// A flat helper next to the SDK barrel has no inward dependency policy.
/// Keep tooling and composition free to use helpers, but prevent layers from
/// importing such a helper as an alternative route to an adapter.
pub fn sdk_root_problem(file: &str, target: &str, spec: &str) -> Option<String> {
    let leaf = target.strip_prefix("ts-sdk/src/")?;
    if leaf.contains('/') || layer(target).is_some() || (leaf.contains('.') && stem(leaf) == leaf) {
        return None;
    }
    let (src, _) = layer(file)?;
    (src != "composition")
        .then(|| format!("forbidden S-71 layer edge {src} -> unowned SDK root file via '{spec}'"))
}

pub fn sdk_problem(file: &str, target: &str, spec: &str, directory: bool) -> Option<String> {
    let (dst, destination) = layer(target)?;
    if dst == "kernel" {
        return None;
    }
    let (src, source) = layer(file).unwrap_or_default();
    if !matches!(src, "" | "composition")
        && src != dst
        && !Layer::parse(src)
            .zip(Layer::parse(dst))
            .is_some_and(|(from, to)| from.allows(to))
    {
        return Some(format!(
            "forbidden S-68/S-71/S-72 layer edge {src} -> {dst} via '{spec}'"
        ));
    }
    if !source.is_empty()
        && source != destination
        && (destination.starts_with("modules/")
            || (src == dst
                && matches!(src, "api" | "application")
                && !matches!(
                    (destination, dst),
                    ("shared/common", "api") | ("shared/core", "application")
                )))
    {
        return Some(format!(
            "forbidden S-71 cross-module layer edge {src} -> {dst} via '{spec}'"
        ));
    }
    let (dir, leaf) = target.rsplit_once('/')?;
    if target.starts_with("ts-sdk/src/")
        && dst != "composition"
        && !directory
        && stem(leaf) != "index"
        && file.rsplit_once('/')?.0 != dir
    {
        return Some(format!(
            "deep internal import '{spec}' bypasses index.ts barrel (S-71)"
        ));
    }
    None
}

/// Root-level React entry files belong to app composition. Extension catalog
/// tooling lives in manifest/ next to src/, outside all six runtime contexts.
impl Package<'_> {
    pub fn with_entry_owner(mut self) -> Self {
        self.rest = match self.category {
            "apps" if matches!(stem(self.rest), "src/main" | "src/App") => "src/app/entry",
            "extensions" if self.rest.starts_with("manifest/") => "src/manifest/entry",
            _ => self.rest,
        };
        self
    }
}

/// Named bans in the TypeScript SDK external-dependencies rule apply even
/// when the dependency is renamed or never imported.
pub fn sdk_banned_package(package: &str) -> bool {
    matches!(package, "axios" | "got" | "react" | "vite")
}

/// Each runtime package has at most one physical shared infrastructure owner.
#[derive(Default)]
pub struct SdkOwners(std::collections::BTreeMap<String, String>);

impl SdkOwners {
    pub fn problem(&mut self, file: &str, package: &str) -> Option<String> {
        let (role, module) = layer(file)?;
        if role != "infrastructure" || !module.starts_with("shared/") {
            return Some(format!(
                "external npm package '{package}' in {role} must be used via a shared infrastructure owner (S-71)"
            ));
        }
        let owner = self
            .0
            .entry(package.into())
            .or_insert_with(|| module.into());
        (owner != module).then(|| format!(
            "external npm package '{package}' in {module} already has infrastructure owner {owner} (S-71)"
        ))
    }
}
