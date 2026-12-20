//! Assemble a boundary snapshot from the selected stack and one work tree.
use crate::{
    inspect::{self, CONTRACTS, LEGACY, Snapshot},
    paths::Links,
    registry,
};
use boundaries_application::audit::Report;
use boundaries_domain::registry::{ModulePolicy, is_configuration};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::{Dir, EntryKind};
use shared_repository_infrastructure::tracked::{Index, Worktree, read_bytes};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::Path,
};

struct LocalLinks<'a> {
    root: &'a Dir,
    seen: RefCell<BTreeMap<String, Option<String>>>,
}

impl LocalLinks<'_> {
    fn read(&self, path: &str) -> Result<Option<String>> {
        let mut parts = path.split('/').collect::<Vec<_>>();
        let Some(name) = parts.pop() else {
            return Ok(None);
        };
        let Some(dir) = self.root.walk(&parts)? else {
            return Ok(None);
        };
        if dir.kind(name)? != Some(EntryKind::Symlink) {
            return Ok(None);
        }
        let destination = dir.read_link(name)?;
        let target = Path::new(&destination);
        let mut value = if target.is_absolute() {
            let Ok(relative) = target.strip_prefix(self.root.path()) else {
                return Ok(Some(String::new()));
            };
            format!(
                "{}{}",
                "../".repeat(parts.len()),
                relative.to_string_lossy()
            )
        } else {
            destination.into_string().unwrap_or_default()
        };
        if cfg!(windows) {
            value = value.replace('\\', "/");
        }
        Ok(Some(value))
    }
}

impl Links for LocalLinks<'_> {
    fn destination(&self, path: &str) -> Option<String> {
        if let Some(cached) = self.seen.borrow().get(path) {
            return cached.clone();
        }
        // An unreadable link is an unresolved dependency, never evidence
        // that the declared spelling is the path on disk.
        let value = self.read(path).unwrap_or_else(|_| Some(String::new()));
        self.seen.borrow_mut().insert(path.into(), value.clone());
        value
    }
}

fn source(file: File, path: &str) -> Result<String> {
    let bytes = read_bytes(file, path)?;
    match String::from_utf8(bytes) {
        Ok(text) => Ok(text),
        Err(e)
            if crate::native::is_input(path)
                || crate::gradle::is_input(path)
                || path.ends_with(".swift") =>
        {
            Ok(String::from_utf8_lossy(e.as_bytes()).into_owned())
        }
        Err(_) => Err(HachiError::GateScope(format!(
            "source is not UTF-8: {path}"
        ))),
    }
}

fn required(dir: &Dir, path: &str) -> Result<String> {
    let (_, file) = dir.tracked_file(path, true)?;
    source(
        file.ok_or_else(|| HachiError::NotFound(dir.path().join(path).display().to_string()))?,
        path,
    )
}

pub fn run(root: &Path, stack: &Path) -> Result<Report> {
    run_with_index(root, stack, false, Index::Git)
}

/// Native descriptors must opt into the current module policy. A missing
/// field is only legitimate for the script-era entry point.
pub fn run_current(root: &Path, stack: &Path) -> Result<Report> {
    run_with_index(root, stack, true, Index::Git)
}

pub fn run_with_index(
    root: &Path,
    stack: &Path,
    require_current: bool,
    index: Index,
) -> Result<Report> {
    let stack = Dir::open(stack)?;
    let rules = registry::parse(
        &required(&stack, registry::REPO)?,
        &required(&stack, registry::LAYOUT)?,
    )
    .map_err(HachiError::InvalidManifest)?;
    if require_current && rules.module_policy != ModulePolicy::DddV1 {
        return Err(HachiError::InvalidManifest(format!(
            "{}: native descriptors require dependency_flow.module_policy = \"ddd-v1\"",
            registry::LAYOUT
        )));
    }
    let worktree = Worktree::open(root, index)?;
    let dir = Dir::open(root)?;
    let mut reserved = BTreeSet::new();
    for path in &rules.reserved {
        if worktree.present(path)? {
            reserved.insert(path.clone());
        }
    }
    let mut paths = worktree.paths().clone();
    let mut sources = BTreeMap::new();
    let mut missing = BTreeSet::new();
    let config = shared_stack_infrastructure::pin::open_config_dir(&dir)?;
    let (cfg, descriptor) = match config {
        Some((".code-generation-config", _)) => (".code-generation-config/", LEGACY),
        _ => (".hachi/", CONTRACTS),
    };
    let selected = |path: &str| {
        (!is_configuration(path) || path.starts_with(cfg))
            && inspect::selected(path, rules.module_policy == ModulePolicy::DddV1)
    };
    worktree.visit(selected, |path, kind, file| {
        if let Some(f) = file {
            let text = source(f, path)?;
            // Keep every tracked path. Only the ABI and Rust ownership
            // readers need the contents of Rust source files.
            if !path.ends_with(".rs")
                || crate::abi::is_input(path)
                || shared_syntax_infrastructure::rust::may_reference_source(&text)
            {
                sources.insert(path.to_owned(), text);
            }
        } else if kind != Some(EntryKind::File) {
            if selected(path) && kind.is_some() {
                return Err(HachiError::GateScope(format!(
                    "not a regular source file: {path}"
                )));
            }
            missing.insert(path.to_owned());
        }
        Ok(())
    })?;
    // Mode selectors on disk apply even before their first git add. Other
    // untracked files cannot grant a sanctioned edge or satisfy an import.
    if !sources.contains_key(descriptor) {
        let (kind, file) = dir.tracked_file(descriptor, true)?;
        if let Some(file) = file {
            sources.insert(descriptor.to_owned(), source(file, descriptor)?);
        } else if kind.is_some() {
            return Err(HachiError::InvalidManifest(format!(
                "not a file: {descriptor}"
            )));
        }
    }
    use shared_architecture_domain::paths::CONTRACTS_LOCK as LOCK;
    if dir.require_file_if_present(LOCK)? {
        paths.insert(LOCK.to_owned());
    }
    let links = LocalLinks {
        root: &dir,
        seen: RefCell::default(),
    };
    let physical = root.to_string_lossy();
    let root = if cfg!(windows) {
        physical.replace('\\', "/")
    } else {
        physical.into_owned()
    };
    Ok(inspect::check(
        &Snapshot {
            root: &root,
            paths: &paths,
            missing: &missing,
            reserved: &reserved,
            sources: &sources,
            links: &links,
        },
        &rules,
    ))
}
