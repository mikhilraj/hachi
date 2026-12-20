//! Read only held directory entries. Never follow a filesystem link while
//! walking the tree. Contained app aliases resolve against this snapshot.
use super::source::{Documents, Source};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::{Dir, EntryKind};
use shared_platform_infrastructure::proc::check_cancelled;
use shared_repository_infrastructure::tracked::read_bytes;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path, PathBuf};

#[derive(Default)]
pub(super) struct Layer {
    pub root: PathBuf,
    pub files: BTreeMap<String, Source>,
    pub dirs: BTreeSet<String>,
    pub links: BTreeMap<String, PathBuf>,
    pub escaping: BTreeSet<String>,
    pub errors: BTreeMap<String, String>,
    pub other: BTreeSet<String>,
}

pub(super) fn app_file(path: &str) -> bool {
    matches!(path.split('/').next(), Some("config" | "product"))
}

pub(super) fn example_file(path: &str) -> Option<(&str, &str)> {
    path.strip_prefix("examples/")?.split_once('/')
}

fn owner(path: &str, app: bool) -> Option<&str> {
    if app && app_file(path) {
        return Some("");
    }
    let (name, relative) = example_file(path)?;
    app_file(relative).then(|| &path[.."examples/".len() + name.len()])
}

pub(super) fn ignored(name: &str) -> bool {
    matches!(name, ".git" | "__pycache__" | ".trakr")
}

impl Layer {
    /// Binding queries read only the registry, scope tables and coverage rules.
    pub fn cross_target(stack: &Path) -> Result<Self> {
        let dir = Dir::open(stack)?;
        let mut layer = Self {
            root: dir.path().to_owned(),
            ..Self::default()
        };
        let name = configuration_domain::targets::ARBITER;
        if let Some(child) = dir.open_dir(name)? {
            let mut remaining = super::MAX_INPUT_BYTES;
            layer.walk(
                &child,
                name,
                false,
                None,
                &mut remaining,
                &mut Documents::new(),
            )?;
        }
        Ok(layer)
    }

    pub fn collect(
        root: &Path,
        app: bool,
        excluded: Option<&Path>,
        remaining: &mut u64,
    ) -> Result<Self> {
        let root = Dir::open(root)?;
        if app {
            root.require_file_if_present(shared_architecture_domain::paths::CONTRACTS_PIN)?;
        }
        let mut layer = Self {
            root: root.path().to_owned(),
            ..Self::default()
        };
        let mut docs = Documents::new();
        layer.walk(&root, "", app, excluded, remaining, &mut docs)?;
        layer.check_links(app, &mut docs);
        Ok(layer)
    }
    fn walk(
        &mut self,
        dir: &Dir,
        base: &str,
        app: bool,
        excluded: Option<&Path>,
        remaining: &mut u64,
        docs: &mut Documents,
    ) -> Result<()> {
        check_cancelled()?;
        if base.matches('/').count() >= 128 {
            return Err(HachiError::GateScope(format!(
                "configuration nesting exceeds 128 directories: {base}"
            )));
        }
        let mut names = dir.entry_names()?;
        names.sort();
        for raw in names {
            let name = raw.to_str().ok_or_else(|| {
                HachiError::GateScope(format!("non-UTF-8 name under {}", dir.path().display()))
            })?;
            let path = if base.is_empty() {
                name.to_owned()
            } else {
                format!("{base}/{name}")
            };
            let owned = owner(&path, app).is_some();
            if app && path == "stack"
                || path == "cli/target"
                || path == "stack/cli/target"
                || (excluded.is_some_and(|p| dir.path().join(name) == p))
            {
                continue;
            }
            let kind = dir.kind(name)?;
            match kind {
                Some(EntryKind::Dir) if ignored(name) && !owned => continue,
                Some(EntryKind::Dir) => {
                    let scan = dir.open_dir(name).and_then(|child| {
                        let child = child.ok_or_else(|| HachiError::NotFound(path.clone()))?;
                        self.dirs.insert(path.clone());
                        self.walk(&child, &path, app, excluded, remaining, docs)
                    });
                    if let Err(e) = scan {
                        if owned && matches!(e, HachiError::Io { .. }) {
                            self.errors
                                .insert(path, format!("cannot scan directory: {e}"));
                        } else {
                            return Err(e);
                        }
                    }
                }
                Some(EntryKind::Symlink) => {
                    self.links.insert(path, PathBuf::from(dir.read_link(name)?));
                }
                Some(EntryKind::File) => {
                    let (file, len) = dir
                        .open_file(name)?
                        .ok_or_else(|| HachiError::NotFound(path.clone()))?;
                    if len > *remaining {
                        return Err(too_large());
                    }
                    let bytes = read_bytes(file, &path)?;
                    *remaining = remaining
                        .checked_sub(bytes.len() as u64)
                        .ok_or_else(too_large)?;
                    self.files
                        .insert(path.clone(), Source::new(&path, bytes, docs));
                }
                Some(EntryKind::Other) => {
                    if owned {
                        self.errors.insert(
                            path.clone(),
                            "check 17 cannot scan a non-regular file".into(),
                        );
                    }
                    self.other.insert(path);
                }
                None => {
                    return Err(HachiError::GateScope(format!(
                        "file changed during inspection: {path}"
                    )));
                }
            }
        }
        Ok(())
    }
    fn check_links(&mut self, app: bool, docs: &mut Documents) {
        for path in self.links.keys() {
            let app_prefix = owner(path, app);
            let root = app_prefix.unwrap_or("");
            let Some(target) = self.resolve(path, root) else {
                self.escaping.insert(path.clone());
                if app_prefix.is_some() {
                    self.errors.insert(
                        path.clone(),
                        "its real path leaves the app root, so check 17 never reads it".into(),
                    );
                }
                continue;
            };
            if app_prefix.is_some() {
                match self.files.get_mut(&target) {
                    Some(src) if path.ends_with(".toml") => src.require_toml(docs),
                    Some(_) => {}
                    None => {
                        self.errors.insert(
                            path.clone(),
                            "check 17 cannot scan a non-regular file".into(),
                        );
                    }
                }
            }
        }
    }

    /// Resolve the stored link text one component at a time, including a
    /// parent after another link. No lookup occurs outside the held root.
    pub fn resolve(&self, path: &str, root: &str) -> Option<String> {
        let mut pending = VecDeque::from([PathBuf::from(path)]);
        let mut parts = PathBuf::new();
        let mut hops = 0;
        while let Some(segment) = pending.pop_front() {
            let mut components = segment.components();
            while let Some(part) = components.next() {
                match part {
                    Component::Normal(name) => parts.push(name),
                    Component::ParentDir => {
                        if parts == Path::new(root) || !parts.pop() {
                            return None;
                        }
                        continue;
                    }
                    Component::CurDir => continue,
                    _ => return None,
                }
                let relative = parts.to_str()?.replace(std::path::MAIN_SEPARATOR, "/");
                if let Some(dest) = self.links.get(&relative) {
                    hops += 1;
                    if hops > 40 {
                        return None;
                    }
                    pending.push_front(components.as_path().to_owned());
                    parts.pop();
                    if dest.is_absolute() {
                        let relative = dest.strip_prefix(&self.root).ok()?;
                        if !relative.starts_with(root) {
                            return None;
                        }
                        parts.clear();
                        pending.push_front(relative.to_owned());
                    } else {
                        pending.push_front(dest.clone())
                    }
                    break;
                }
            }
        }
        if !parts.starts_with(root) {
            return None;
        }
        Some(parts.to_str()?.replace(std::path::MAIN_SEPARATOR, "/"))
    }
}
fn too_large() -> HachiError {
    HachiError::GateScope("configuration input exceeds 1 GiB".into())
}
