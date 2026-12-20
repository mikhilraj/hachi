//! Static web, TypeScript SDK and Wasm worker checks over the caller's snapshot.
//! No project code, package manager or compiler is invoked.
mod config;
mod graph;
mod lexer;
mod paths;
mod vite;

use boundaries_domain::{
    Finding,
    web::{self, Package},
};
use config::{Config, Dependency, package_name};
use paths::{parent, relative, resolve};
use std::collections::{BTreeMap, BTreeSet};

fn is_vite(name: &str) -> bool {
    name.rsplit_once("vite.config.")
        .is_some_and(|(_, ext)| !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphabetic()))
}
fn script(name: &str) -> bool {
    matches!(
        name.rsplit('.').next(),
        Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts")
    )
}
fn tsconfig(name: &str) -> bool {
    name.contains("tsconfig") && name.ends_with(".json")
}

pub fn is_input(path: &str) -> bool {
    let Some((_, name)) = path.rsplit_once('/') else {
        return false;
    };
    if path.starts_with("web/") {
        name == "package.json"
            || tsconfig(name)
            || is_vite(name)
            || script(name)
            || name.ends_with(".vue")
            || name.ends_with(".svelte")
    } else if let Some(rest) = path
        .strip_prefix("ts-sdk/")
        .or_else(|| path.strip_prefix("wasm/worker/"))
    {
        name == "package.json" || tsconfig(name) || rest.starts_with("src/") && script(name)
    } else {
        false
    }
}

pub fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<(&'a str, Finding)> {
    check_with_edges(files, web::default_edge)
}

pub fn check_with_edges<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    edge_allowed: impl Fn(&str, &str) -> bool,
) -> Vec<(&'a str, Finding)> {
    check_with_links(files, edge_allowed, &BTreeMap::new())
}

/// Links are keyed by repository-relative path with the raw link destination.
/// The caller may supply untracked links in local package paths.
pub fn check_with_links<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    edge_allowed: impl Fn(&str, &str) -> bool,
    links: &dyn crate::paths::Links,
) -> Vec<(&'a str, Finding)> {
    check_policy(files, edge_allowed, links, false)
}

pub(crate) fn check_policy<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
    edge_allowed: impl Fn(&str, &str) -> bool,
    links: &dyn crate::paths::Links,
    current: bool,
) -> Vec<(&'a str, Finding)> {
    let files: BTreeMap<_, _> = files
        .into_iter()
        .filter(|(path, _)| is_input(path))
        .collect();
    let mut scan = Scan::new(links, &edge_allowed, current);
    let mut configs = BTreeMap::new();
    for (&path, &source) in &files {
        let name = path.rsplit('/').next().unwrap();
        let dir = parent(path);
        if path.starts_with("ts-sdk/src/") {
            let mut ancestor = dir;
            while !ancestor.is_empty() && scan.dirs.insert(ancestor) {
                ancestor = parent(ancestor);
            }
        }
        if name != "package.json" && !tsconfig(name) {
            continue;
        }
        let cfg = config::parse(source, path.starts_with("web/"));
        if name == "package.json" {
            if let Some(line) = cfg.duplicate {
                scan.report(path, line, "duplicate top-level name property".into());
            } else if let Some(pkg) = cfg.name.as_deref().filter(|name| !name.is_empty()) {
                if path.starts_with("web/") {
                    if scan.packages.insert(pkg.into(), dir).is_some() {
                        scan.report(path,1,format!("duplicate web package name '{pkg}' ([forbidden_edges] web_source_edges)"));
                    }
                } else if path.starts_with("ts-sdk/") {
                    scan.sdk.insert(pkg.into());
                }
            }
        }
        configs.insert(path, cfg);
    }
    for (&path, cfg) in &mut configs {
        if path.ends_with("/package.json") {
            if current {
                let mut scope = PackageScope {
                    imports: std::mem::take(&mut cfg.imports),
                    runtime: BTreeMap::new(),
                };
                if path.starts_with("ts-sdk/") {
                    scope.runtime = scan.sdk_manifest(path, cfg);
                }
                scan.scopes.insert(parent(path), scope);
            }
            for dep in &cfg.deps {
                if path.starts_with("web/") {
                    scan.web_dependency(path, dep);
                } else {
                    scan.sdk_dependency(path, dep);
                }
            }
        } else {
            scan.options(path, cfg);
        }
    }
    // Read Vite aliases before ordinary source files regardless of path order.
    for (&path, &source) in &files {
        if is_vite(path) {
            scan.source(path, source);
        }
    }
    for (path, source) in files {
        if !configs.contains_key(path) && !is_vite(path) {
            scan.source(path, source);
        }
    }
    scan.graph.cycles(&mut scan.findings);
    scan.findings.sort_by_key(|(path, f)| (*path, f.line));
    scan.findings
}

struct PackageScope {
    imports: config::PackageImports,
    runtime: BTreeMap<String, String>,
}

struct Scan<'a, 'b> {
    current: bool,
    links: &'b dyn crate::paths::Links,
    edge_allowed: &'b dyn Fn(&str, &str) -> bool,
    packages: BTreeMap<String, &'a str>,
    sdk: BTreeSet<String>,
    scopes: BTreeMap<&'a str, PackageScope>,
    owners: web::SdkOwners,
    dirs: BTreeSet<&'a str>,
    aliases: BTreeMap<&'a str, Vec<(String, String)>>,
    graph: graph::Graph<'a>,
    findings: Vec<(&'a str, Finding)>,
}
impl<'a, 'b> Scan<'a, 'b> {
    fn new(
        links: &'b dyn crate::paths::Links,
        edge_allowed: &'b dyn Fn(&str, &str) -> bool,
        current: bool,
    ) -> Self {
        Self {
            current,
            links,
            edge_allowed,
            packages: BTreeMap::new(),
            sdk: BTreeSet::new(),
            scopes: BTreeMap::new(),
            owners: web::SdkOwners::default(),
            dirs: BTreeSet::new(),
            aliases: BTreeMap::new(),
            graph: graph::Graph::default(),
            findings: Vec::new(),
        }
    }
    fn report(&mut self, path: &'a str, line: usize, message: String) {
        self.findings.push((path, Finding { line, message }));
    }
    fn sdk_reference(&self, spec: &str) -> bool {
        let pkg = package_name(spec);
        self.sdk.contains(pkg)
            || matches!(
                pkg.rsplit('/').next(),
                Some("sdk" | "ts-sdk" | "typescript-sdk")
            )
    }
    fn sdk_manifest(&mut self, path: &'a str, cfg: &Config) -> BTreeMap<String, String> {
        let mut packages = BTreeMap::new();
        for dep in &cfg.deps {
            let spec = dep.spec.trim();
            if relative(spec)
                || spec.starts_with("~/")
                || matches!(
                    spec.split_once(':').map(|p| p.0),
                    Some("file" | "link" | "workspace")
                )
            {
                continue;
            }
            let package = spec
                .strip_prefix("npm:")
                .map_or(dep.name.as_str(), package_name);
            if web::sdk_banned_package(package) {
                self.report(
                    path,
                    dep.line,
                    format!("banned TypeScript SDK npm package '{package}' (S-71)"),
                );
            } else if dep.section != "devDependencies" && cfg.name.as_ref() != Some(&dep.name) {
                packages.insert(dep.name.clone(), package.to_owned());
            }
        }
        packages
    }
    // Even a package without its own imports or dependencies ends the search.
    fn package_scope(&self, mut dir: &str) -> Option<(&'a str, &PackageScope)> {
        while !dir.is_empty() {
            if let Some((&base, scope)) = self.scopes.get_key_value(dir) {
                return Some((base, scope));
            }
            dir = parent(dir);
        }
        None
    }
    fn sdk_dependency(&mut self, path: &'a str, dep: &Dependency) {
        let Dependency {
            name, line, spec, ..
        } = dep;
        let local = spec
            .strip_prefix("file:")
            .or_else(|| spec.strip_prefix("link:"))
            .or_else(|| spec.strip_prefix("workspace:").filter(|p| relative(p)))
            .or_else(|| (relative(spec) || spec.starts_with("~/")).then_some(spec));
        let mut target = String::new();
        if let Some(value) = local {
            let Some(resolved) = resolve(parent(path), value, self.links) else {
                self.report(path,*line,format!("manifest dependency '{name}' resolves outside the repo or through an invalid link (S-71/S-72)"));
                return;
            };
            target = resolved;
        }
        if path.starts_with("wasm/worker/")
            && (self.sdk_reference(name)
                || spec
                    .strip_prefix("npm:")
                    .or_else(|| spec.strip_prefix("workspace:"))
                    .is_some_and(|s| self.sdk_reference(s))
                || target == "ts-sdk"
                || target.starts_with("ts-sdk/"))
        {
            self.report(path,*line,format!("wasm-runtime cannot depend on typescript-sdk (manifest dependency '{name}', acyclic S-72)"));
        } else if local.is_some()
            && !target.starts_with(if path.starts_with("ts-sdk/") {
                "ts-sdk/"
            } else {
                "wasm/worker/"
            })
        {
            self.report(
                path,
                *line,
                format!("manifest dependency '{name}' escapes its workspace (S-71/S-72)"),
            );
        }
    }
    fn web_dependency(&mut self, path: &'a str, dep: &Dependency) {
        let Dependency {
            name,
            line,
            spec,
            section,
        } = dep;
        if let Some(ws) = spec.strip_prefix("workspace:") {
            if ws != "*" {
                self.report(
                    path,
                    *line,
                    format!("manifest dependency '{name}' must use workspace:*"),
                );
            }
            let alias = package_name(ws);
            let name = if ws[alias.len()..].starts_with('@') {
                alias
            } else {
                name
            };
            let dir = if relative(ws) {
                resolve(parent(path), ws, self.links)
                    .filter(|s| self.packages.values().any(|&d| d == s))
            } else {
                self.packages.get(name).map(|s| s.to_string())
            };
            if let Some(dir) = dir {
                self.web_edge(
                    path,
                    *line,
                    &dir,
                    "manifest dependency",
                    section == "devDependencies",
                );
            } else {
                self.report(path,*line,format!("workspace dependency '{name}' is not a package of the web workspace ([forbidden_edges] web_source_edges)"));
            }
        } else if let Some(local) = spec
            .strip_prefix("file:")
            .or_else(|| spec.strip_prefix("link:"))
        {
            self.report(path,*line,format!("manifest dependency '{name}' uses '{spec}'; file:/link: dependencies are forbidden in web/ (use workspace:*) ([forbidden_edges] web_source_edges)"));
            self.path(path, *line, local, parent(path), "manifest dependency");
        } else if self.packages.contains_key(name) {
            self.report(
                path,
                *line,
                format!("manifest dependency '{name}' must use workspace:*"),
            );
        } else if !config::exact_version(spec) {
            self.report(
                path,
                *line,
                format!("manifest dependency '{name}' needs an exact version pin, found '{spec}'"),
            );
        }
    }
    fn options(&mut self, path: &'a str, cfg: &Config) {
        if path == "wasm/worker/tsconfig.worker.json"
            && let Some(line) = cfg.dom
        {
            self.report(
                path,
                line,
                "\"DOM\" lib is forbidden in Worker tsconfig (S-72 worker-isolation)".into(),
            );
        }
        let dir = parent(path);
        let mut base = Some(dir.to_owned());
        for (line, value) in &cfg.bases {
            base = self.path(path, *line, value, dir, "tsconfig baseUrl");
        }
        if let Some(base) = base {
            for (line, key, value) in &cfg.paths {
                if let Some(target) = self.path(path, *line, value, &base, "tsconfig path") {
                    self.aliases
                        .entry(dir)
                        .or_default()
                        .push((key.clone(), target));
                }
            }
        }
    }
    fn source(&mut self, path: &'a str, source: &str) {
        let tokens = lexer::lex(source);
        let worker = path.starts_with("wasm/worker/");
        if worker {
            for line in lexer::dom_globals(&tokens) {
                self.report(
                    path,
                    line,
                    "DOM global forbidden in wasm/worker/src (S-72 worker-isolation)".into(),
                );
            }
        }
        let dir = parent(path);
        if is_vite(path) {
            let ts = matches!(path.rsplit('.').next(), Some("ts" | "tsx" | "mts" | "cts"));
            for (key, t) in vite::aliases(&tokens, ts) {
                if relative(&t.value)
                    && let Some(target) = self.path(path, t.line, &t.value, dir, "Vite alias")
                    && let Some(name) = key.filter(|name| !name.is_empty() && !name.contains('*'))
                {
                    let aliases = self.aliases.entry(dir).or_default();
                    aliases.push((format!("{name}/*"), format!("{target}/*")));
                    aliases.push((name.to_owned(), target));
                }
            }
        }
        let sdk_runtime = self.current
            && path.starts_with("ts-sdk/src/")
            && ![".d.ts", ".d.cts", ".d.mts"]
                .iter()
                .any(|suffix| path.ends_with(suffix));
        for (i, t) in lexer::imports(&tokens) {
            // A leading '#' belongs to a package-import alias, not its fragment.
            let start = usize::from(self.current && t.value.starts_with('#'));
            let spec = match t.value[start..].find(['?', '#']) {
                Some(end) => &t.value[..start + end],
                None => &t.value,
            };
            if relative(spec) {
                self.path(path, t.line, spec, dir, "import specifier");
            } else if worker && self.sdk_reference(spec) {
                self.report(
                    path,
                    t.line,
                    format!(
                        "wasm-runtime cannot depend on typescript-sdk ('{spec}', acyclic S-72)"
                    ),
                );
            } else if let Some(target) = self.alias(dir, spec) {
                self.path(path, t.line, &target, "", "import specifier");
            } else if self.current && spec.starts_with('#') {
                if let Some((base, scope)) = self.package_scope(dir)
                    && let Some(target) = scope.imports.local(&t.value)
                {
                    self.path(path, t.line, &target, base, "import specifier");
                }
            } else if sdk_runtime
                && let Some((_, scope)) = self.package_scope(dir)
                && let Some(package) = scope.runtime.get(package_name(spec)).cloned()
                && lexer::runtime_import(&tokens, i)
                && let Some(reason) = self.owners.problem(path, &package)
            {
                self.report(path, t.line, reason);
            } else if path.starts_with("web/") {
                let pkg = package_name(spec);
                if let Some(target) = self.packages.get(pkg) {
                    self.path(
                        path,
                        t.line,
                        &format!("{target}{}", &spec[pkg.len()..]),
                        "",
                        "import specifier",
                    );
                }
            }
        }
    }
    fn alias(&self, mut dir: &str, spec: &str) -> Option<String> {
        while !dir.is_empty() {
            if let Some(entries) = self.aliases.get(dir)
                && let Some(target) = entries
                    .iter()
                    .find_map(|(key, dest)| paths::substitute(key, dest, spec))
            {
                return Some(target);
            }
            dir = parent(dir);
        }
        None
    }
    fn path(
        &mut self,
        path: &'a str,
        line: usize,
        spec: &str,
        base: &str,
        what: &str,
    ) -> Option<String> {
        let spec = spec.split(['?', '#']).next()?;
        let result = resolve(base, spec, self.links);
        let target = result.as_deref().unwrap_or("");
        if path.starts_with("web/") {
            if target != "web" && !target.starts_with("web/") {
                self.report(
                    path,
                    line,
                    format!(
                        "{what} '{spec}' resolves outside web/ ([forbidden_edges] web_source_edges)"
                    ),
                );
                return None;
            }
            if let Some(root) = target
                .split('/')
                .nth(1)
                .filter(|root| web::forbidden_root(root))
            {
                self.report(path,line,format!("{what} '{spec}' resolves to the repo-root folder '{root}', which no web source may reach ([forbidden_edges] web_source_edges)"));
                return None;
            }
            self.web_edge(path, line, target, what, false);
        } else {
            let worker = path.starts_with("wasm/worker/");
            let (scope, rule) = if worker {
                ("wasm/worker", "S-72")
            } else {
                ("ts-sdk", "S-71")
            };
            if worker && (target == "ts-sdk" || target.starts_with("ts-sdk/")) {
                self.report(
                    path,
                    line,
                    format!(
                        "wasm-runtime cannot depend on typescript-sdk ('{spec}', acyclic S-72)"
                    ),
                );
            } else if target != scope
                && !target
                    .strip_prefix(scope)
                    .is_some_and(|s| s.starts_with('/'))
            {
                self.report(path,line,format!("{scope} import '{spec}' escapes {scope}/ or uses an unresolved symbolic link ({rule})"));
            } else if self.current
                && let Some(reason) = web::sdk_root_problem(path, target, spec)
            {
                self.report(path, line, reason);
            } else if let Some(reason) =
                web::sdk_problem(path, target, spec, self.dirs.contains(target))
            {
                self.report(path, line, reason);
            }
        }
        result
    }
    fn web_edge(&mut self, path: &'a str, line: usize, target: &str, what: &str, dev: bool) {
        let Some(dest) = Package::parse(target) else {
            return;
        };
        let source = Package::parse(path);
        if let Some(src) = source {
            self.graph.insert(src.id(), dest.id(), path, line);
            if src.target() != dest.target() && !(self.edge_allowed)(src.target(), dest.target()) {
                self.report(
                    path,
                    line,
                    format!(
                        "forbidden dependency_flow.edges edge {} -> {}",
                        src.target(),
                        dest.target()
                    ),
                );
            }
        }
        let (source, dest) = if self.current {
            (
                source.map(Package::with_entry_owner),
                dest.with_entry_owner(),
            )
        } else {
            (source, dest)
        };
        for reason in web::package_violations(source, dest, what, dev, self.current) {
            self.report(path, line, reason);
        }
    }
}

#[cfg(test)]
mod tests;
