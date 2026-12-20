//! A validation owns one stack, its examples, and optionally one external
//! product. Every view borrows the same source documents and syntax trees.
mod layer;
mod source;
use crate::context::Context;
use configuration_application::targets::count;
use configuration_domain::report::Report;
use layer::{Layer, app_file, example_file, ignored};
use shared_architecture_domain::gates::{self, Operation};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::{Dir, EntryKind};
use shared_repository_infrastructure::tracked::read_bytes;
use source::{Content, Source};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

const EXAMPLES: &str = "examples";
const MAX_INPUT_BYTES: u64 = 1 << 30;

pub struct Inventory {
    stack: Layer,
    app: Option<Layer>,
    selected: Option<String>,
    repo_files: BTreeMap<String, String>,
    repo_links: BTreeSet<String>,
}

impl Inventory {
    /// Check the app marker without probing the destination of an arbitrary
    /// filesystem link. A regular marker keeps --binds on its small read path.
    /// A file alias must resolve inside the app's captured directory tree.
    pub fn has_project(app: &Path) -> Result<bool> {
        let root = Dir::open(app)?;
        let Some(config) = root.open_dir("config")? else {
            return Ok(false);
        };
        match config.kind("project.toml")? {
            Some(EntryKind::File) => Ok(true),
            Some(EntryKind::Symlink) => {
                let mut remaining = MAX_INPUT_BYTES;
                let layer = Layer::collect(app, true, None, &mut remaining)?;
                Ok(layer
                    .resolve("config/project.toml", "")
                    .is_some_and(|target| layer.files.contains_key(&target)))
            }
            _ => Ok(false),
        }
    }

    /// A scope query can skip unrelated products, example code and repository
    /// files. A custom coverage reference may legitimately name a sibling
    /// target. Resolve such a query from one complete snapshot instead.
    pub fn bindings(
        stack: &Path,
        app: &Path,
        target: &str,
    ) -> std::result::Result<configuration_domain::options::Bindings, String> {
        let layer = Layer::cross_target(stack).map_err(|e| e.to_string())?;
        let mut ctx = Context::default();
        layer.attach(&mut ctx, View::Stack { examples: false });
        if crate::options::uses_other_layers(&ctx) {
            let full = Self::open(stack, app).map_err(|e| e.to_string())?;
            crate::options::binds(&full.primary(), target)
        } else {
            crate::options::binds(&ctx, target)
        }
    }

    pub fn open(stack: &Path, app: &Path) -> Result<Self> {
        let selected = app
            .strip_prefix(stack.join(EXAMPLES))
            .ok()
            .and_then(|p| p.to_str())
            .filter(|name| !name.is_empty() && !name.contains(['/', '\\']))
            .map(str::to_owned);
        let mut remaining = MAX_INPUT_BYTES;
        let stack = Layer::collect(
            stack,
            false,
            selected.is_none().then_some(app),
            &mut remaining,
        )?;
        let app = if selected.is_some() {
            None
        } else {
            Some(Layer::collect(
                app,
                true,
                Some(&stack.root),
                &mut remaining,
            )?)
        };
        let mut inventory = Self {
            stack,
            app,
            selected,
            repo_files: BTreeMap::new(),
            repo_links: BTreeSet::new(),
        };
        inventory.read_repo()?;
        Ok(inventory)
    }

    /// Read only the external lock and known copies of shipped scripts.
    fn read_repo(&mut self) -> Result<()> {
        let Some(parent) = self.app.as_ref().and_then(|a| a.root.parent()) else {
            return Ok(());
        };
        let repo = Dir::open(parent)?;
        let scripts = match repo.kind("scripts")? {
            Some(EntryKind::Symlink) => {
                self.repo_links.insert("scripts".to_owned());
                None
            }
            Some(EntryKind::Dir) => repo.open_dir("scripts")?,
            _ => None,
        };
        let mut shipped = self
            .stack
            .files
            .keys()
            .filter_map(|p| p.strip_prefix("repo-scripts/"))
            .filter(|n| !n.contains('/') && *n != gates::FILE)
            .collect::<BTreeSet<_>>();
        if self.stack.files.contains_key(gates::PATH) {
            // A migrated consumer may retain copies of the three old gates.
            // Check for drift, but never dispatch to consumer files.
            shipped.extend(Operation::REPOSITORY.map(Operation::script));
        }
        let names = shipped
            .into_iter()
            .filter_map(|n| Some((scripts.as_ref()?, n, format!("scripts/{n}"))));
        let lock = shared_architecture_domain::paths::CONTRACTS_LOCK;
        for (dir, name, path) in names.chain(std::iter::once((&repo, lock, lock.to_owned()))) {
            match dir.kind(name)? {
                Some(EntryKind::Symlink) if name != lock => {
                    self.repo_links.insert(path);
                }
                Some(EntryKind::File) => {
                    let (file, _) = dir
                        .open_file(name)?
                        .ok_or_else(|| HachiError::NotFound(path.clone()))?;
                    let text = String::from_utf8(read_bytes(file, &path)?)
                        .map_err(|_| HachiError::GateScope(format!("not a UTF-8 file: {path}")))?;
                    self.repo_files.insert(path, text);
                }
                Some(_) => {
                    return Err(HachiError::GateScope(format!("not a regular file: {path}")));
                }
                None => {}
            }
        }
        Ok(())
    }

    pub fn primary(&self) -> Context<'_> {
        self.view(self.selected.as_deref())
    }

    /// Declarations can cite the worked library inventory regardless of the
    /// app being validated. Never let product files shadow a stack rule.
    pub fn declaration_sources(&self) -> Context<'_> {
        let mut ctx = Context::default();
        self.stack.attach(&mut ctx, View::Stack { examples: true });
        ctx.select_targets();
        ctx
    }

    fn view<'a>(&'a self, example: Option<&str>) -> Context<'a> {
        let mut ctx = Context {
            app_is_example: example.is_some(),
            ..Context::default()
        };
        self.stack.attach(
            &mut ctx,
            View::Stack {
                examples: example.is_none(),
            },
        );
        if let Some(name) = example {
            let path = format!("examples/{name}/");
            ctx.app_root = self
                .stack
                .root
                .join(EXAMPLES)
                .join(name)
                .display()
                .to_string();
            self.stack.attach(&mut ctx, View::App(&path));
        } else if let Some(app) = &self.app {
            ctx.app_root = app.root.display().to_string();
            ctx.cached_pin = app.files.contains_key("hachi.toml");
            app.attach(&mut ctx, View::App(""));
            ctx.repo_files = self
                .repo_files
                .iter()
                .map(|(p, v)| (p.as_str(), v.as_str()))
                .collect();
            ctx.repo_links = self.repo_links.iter().map(String::as_str).collect();
        }
        for (file, src) in &self.stack.files {
            if let Some((name, "product/contracts/error-codes.toml")) = example_file(file) {
                ctx.example_codes.insert(name, src.text());
            }
        }
        ctx.select_targets();
        ctx
    }

    pub fn examples(&self, check: impl Fn(&Context<'_>) -> Vec<Report> + Sync) -> Report {
        let mut report = Report::new("examples");
        if !self.stack.dirs.contains(EXAMPLES) {
            report.failures.push(
                "examples/: missing or not a folder; the stack ships at least one checked example"
                    .into(),
            );
            report.summary = "no example folder under examples/".into();
            return report;
        }
        let tree = &self.stack;
        let entries = tree
            .dirs
            .iter()
            .chain(tree.files.keys())
            .chain(tree.links.keys())
            .chain(&tree.other)
            .filter_map(|p| p.strip_prefix("examples/"))
            .filter(|p| !p.contains('/') && !ignored(p))
            .collect::<BTreeSet<_>>();
        let mut folders = Vec::new();
        let mut current = None;
        for name in entries {
            let path = format!("examples/{name}");
            let error = if tree.links.contains_key(&path) {
                "is a symbolic link; an example is a real folder under the config root"
            } else if !tree.dirs.contains(&path) {
                "is not a folder; every entry under examples/ is an example"
            } else if !tree
                .files
                .contains_key(&format!("{path}/config/project.toml"))
            {
                "has no config/project.toml, so it is not an app root"
            } else {
                if Some(name) == self.selected.as_deref() {
                    current = Some(name)
                } else {
                    folders.push(name)
                }
                continue;
            };
            report.failures.push(format!("{path}: {error}"));
        }
        if folders.is_empty() {
            if let Some(name) = current {
                report.summary =
                    "the app root is the only example; it is checked as the app root".into();
                report.notes.push(format!(
                    "{name}: checked by the parent run, not again through check 18"
                ));
            } else {
                report.failures.push(
                    "examples/: no folder is an app root (one with config/project.toml)".into(),
                );
                report.summary = "no example under examples/".into();
            }
            return report;
        }
        let checks = configuration_application::examples::collect(&folders, &mut report, |name| {
            check(&self.view(Some(name)))
        });
        if let Some(name) = current {
            report
                .notes
                .push(format!("{name}: the app root, checked by the parent run"));
        }
        report.summary = if report.passed() {
            format!(
                "{} {} every check ({} run each)",
                count(folders.len(), "example"),
                if folders.len() == 1 { "passes" } else { "pass" },
                count(checks / folders.len(), "check")
            )
        } else {
            format!(
                "{} in {} ({} run)",
                count(report.failures.len(), "example problem"),
                count(folders.len(), "example"),
                count(checks, "check")
            )
        };
        report
    }
}

#[derive(Clone, Copy)]
enum View<'a> {
    Stack { examples: bool },
    App(&'a str),
}
impl View<'_> {
    fn logical(self, path: &str) -> Option<&str> {
        match self {
            View::App(prefix) => path.strip_prefix(prefix),
            View::Stack { examples: false } if path.starts_with("examples/") => None,
            View::Stack { .. } => Some(path),
        }
    }
}

impl Layer {
    fn attach<'a>(&'a self, ctx: &mut Context<'a>, view: View<'_>) {
        let app = matches!(view, View::App(_));
        for dir in self.dirs.iter().filter_map(|d| view.logical(d)) {
            ctx.dirs.insert(dir);
            if !app {
                ctx.stack_dirs.insert(dir);
            }
        }
        for (path, src) in &self.files {
            if let Some(name) = view.logical(path) {
                insert(ctx, name, src, app);
            }
        }
        for path in self.links.keys() {
            let Some(name) = view.logical(path) else {
                continue;
            };
            ctx.links.insert(name);
            if self.escaping.contains(path) {
                ctx.escaping_links.insert(name);
            } else if app
                && app_file(name)
                && let Some(target) = self.resolve(path, "")
                && let Some(source) = self.files.get(&target)
            {
                insert(ctx, name, source, true);
            }
        }
        if app {
            for (path, error) in &self.errors {
                if let Some(name) = view.logical(path) {
                    ctx.app_errors.insert(name, error);
                }
            }
        }
    }
}

fn insert<'a>(ctx: &mut Context<'a>, name: &'a str, src: &'a Source, app: bool) {
    if app && app_file(name) {
        ctx.app_files.insert(name);
    } else if app {
        ctx.extra_app_files.insert(name);
    }
    if src.binary {
        ctx.binary.insert(name);
    }
    if src.lossy {
        ctx.lossy.insert(name);
    }
    if ctx.citation_files.contains_key(name) {
        ctx.app_errors
            .insert(name, "the app file shadows a stack file");
        return;
    }
    ctx.citation_files.insert(name, src.text());
    if matches!(
        name.rsplit('/').next(),
        Some(".gitkeep" | ".DS_Store" | ".meta.json")
    ) {
        return;
    }
    ctx.files.insert(name, src.text());
    if name.ends_with(".toml") {
        match &src.content {
            Content::Toml(document) => {
                ctx.toml.insert(name, document);
            }
            Content::Invalid(_, error) => {
                ctx.toml_errors.insert(name, error);
            }
            Content::Text(_) => {
                ctx.toml_errors
                    .insert(name, "linked file has no TOML document");
            }
        }
    }
}
