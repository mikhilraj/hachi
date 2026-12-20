//! Track the directories as well as the files. A rename, deletion, new
//! subdirectory or previously absent product file must invalidate the index.
use super::*;
use shared_platform_infrastructure::dir::EntryIdentity;
use shared_platform_infrastructure::watch::ChangeWatch;

#[derive(Debug)]
pub(super) struct Watch {
    stack: EntryIdentity,
    app: Option<EntryIdentity>,
    directories: BTreeSet<PathBuf>,
    changes: ChangeWatch,
    has_neutral_lock: bool,
}

impl Watch {
    fn neutral_lock(resolved: &ResolvedStack) -> Result<bool> {
        Dir::open(&resolved.repo_root)?.require_file_if_present(CONTRACTS_LOCK)
    }

    pub(super) fn new(resolved: &ResolvedStack) -> Result<Self> {
        let mut watch = Self {
            stack: resolved.stack_dir().identity()?,
            app: resolved.app_dir().map(|d| d.identity()).transpose()?,
            directories: BTreeSet::new(),
            changes: ChangeWatch::default(),
            has_neutral_lock: Self::neutral_lock(resolved)?,
        };
        watch.track_dir(resolved.stack_dir())?;
        if let Some(app) = resolved.app_dir() {
            app.require_file_if_present(CONTRACTS_PIN)?;
            watch.track_dir(app)?;
        }
        Ok(watch)
    }

    pub(super) fn current(&self, resolved: &ResolvedStack) -> Result<bool> {
        if self.stack != resolved.stack_dir().identity()?
            || self.app != resolved.app_dir().map(|d| d.identity()).transpose()?
        {
            return Ok(false);
        }
        if self.has_neutral_lock != Self::neutral_lock(resolved)? {
            return Ok(false);
        }
        self.changes.current()
    }

    pub(super) fn track_dir(&mut self, dir: &Dir) -> Result<()> {
        if !self.directories.insert(dir.path().into()) {
            return Ok(());
        }
        self.changes.track_dir(dir)
    }

    pub(super) fn tracked_directory(&self, root: &QueryRoot, path: &str) -> bool {
        self.directories.contains(&root.path().join(path))
    }

    pub(super) fn directory(&mut self, root: &QueryRoot, path: &str) -> Result<Option<Dir>> {
        let mut dir = root.dir.try_clone()?;
        for part in path_components(path) {
            let Some(child) = dir.open_dir(part)? else {
                return Ok(None);
            };
            self.track_dir(&child)?;
            dir = child;
        }
        Ok(Some(dir))
    }

    // Watching the parent catches creation and removal without reading the file.
    pub(super) fn is_file(&mut self, root: &QueryRoot, path: &str) -> Result<bool> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let Some(dir) = self.directory(root, folder)? else {
            return Ok(false);
        };
        Ok(!name.is_empty() && dir.is_file(name)?)
    }

    pub(super) fn read(&mut self, root: &QueryRoot, path: &str) -> Result<Option<String>> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let Some(dir) = self.directory(root, folder)? else {
            return Ok(None);
        };
        let shown = dir.path().join(name);
        let Some((file, len)) = dir.open_file(name).inspect_err(|_| {
            // An unreadable override can be skipped by the graph. A later
            // permission change need not modify its containing directory.
            let _ = self.changes.track_path(&shown);
        })?
        else {
            return Ok(None);
        };
        self.changes.track_file(&shown, &file)?;
        let text = read_text_capped(file, len, &shown, MAX_QUERY_FILE_BYTES)?;
        Ok(Some(text))
    }
}
