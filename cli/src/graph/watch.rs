//! Track the directories as well as the files. A rename, deletion, new
//! subdirectory or previously absent product file must invalidate the index.
use super::*;
use crate::dir::EntryIdentity;
use std::time::SystemTime;

#[derive(Debug, PartialEq)]
struct Stamp(
    u64,
    SystemTime,
    #[cfg(unix)] u64,
    #[cfg(unix)] i64,
    #[cfg(unix)] i64,
);

fn stamp(path: &Path) -> Result<Stamp> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    let m = fs::symlink_metadata(path).map_err(|e| HachiError::io(path, e))?;
    if m.file_type().is_symlink() {
        return Err(HachiError::PathEscape(path.display().to_string()));
    }
    Ok(Stamp(
        m.len(),
        m.modified().map_err(|e| HachiError::io(path, e))?,
        #[cfg(unix)]
        m.ino(),
        #[cfg(unix)]
        m.ctime(),
        #[cfg(unix)]
        m.ctime_nsec(),
    ))
}

#[derive(Debug)]
pub(super) struct Watch {
    stack: EntryIdentity,
    app: Option<EntryIdentity>,
    directories: BTreeSet<PathBuf>,
    stats: Vec<(PathBuf, Stamp)>,
    file_hashes: BTreeMap<PathBuf, [u8; 32]>,
    #[cfg(target_os = "macos")]
    events: darwin::Events,
}

impl Watch {
    pub(super) fn new(resolved: &ResolvedStack) -> Result<Self> {
        let mut watch = Self {
            stack: resolved.stack_dir.identity()?,
            app: resolved
                .app_dir
                .as_ref()
                .map(|d| d.identity())
                .transpose()?,
            directories: BTreeSet::new(),
            stats: Vec::new(),
            file_hashes: BTreeMap::new(),
            #[cfg(target_os = "macos")]
            events: darwin::Events::new(),
        };
        watch.track_dir(&resolved.stack_dir)?;
        if let Some(app) = &resolved.app_dir {
            watch.track_dir(app)?;
            let contracts_pin = app.path().join("contracts.toml");
            if contracts_pin.is_file() {
                watch.stats.push((contracts_pin.clone(), stamp(&contracts_pin)?));
            }
        }
        let neutral_lock = resolved.repo_root.join("contracts.lock.json");
        if neutral_lock.is_file() {
            watch.stats.push((neutral_lock.clone(), stamp(&neutral_lock)?));
        }
        Ok(watch)
    }

    pub(super) fn current(&self, resolved: &ResolvedStack) -> Result<bool> {
        if self.stack != resolved.stack_dir.identity()?
            || self.app
                != resolved
                    .app_dir
                    .as_ref()
                    .map(|d| d.identity())
                    .transpose()?
        {
            return Ok(false);
        }
        #[cfg(target_os = "macos")]
        if self.events.changed() {
            // Confirm whether any watched directory or tracked file content actually changed
            // (stat/hash incremental verification, S-73).
            if self.any_tracked_content_changed()? {
                return Ok(false);
            }
        }
        for (path, old) in &self.stats {
            check_cancelled()?;
            if stamp(path).as_ref().ok() != Some(old) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    #[cfg(target_os = "macos")]
    fn any_tracked_content_changed(&self) -> Result<bool> {
        for dir in &self.directories {
            if !dir.is_dir() {
                return Ok(true);
            }
        }
        for (path, expected_hash) in &self.file_hashes {
            check_cancelled()?;
            let Ok(bytes) = fs::read(path) else {
                return Ok(true);
            };
            let current: [u8; 32] = Sha256::digest(&bytes).into();
            if current != *expected_hash {
                return Ok(true);
            }
        }
        // Directory entry count/membership could also change when new files appear.
        Ok(true)
    }

    pub(super) fn track_dir(&mut self, dir: &Dir) -> Result<()> {
        if !self.directories.insert(dir.path().into()) {
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        if self.events.add(dir.as_fd()) {
            return Ok(());
        }
        self.stats.push((dir.path().into(), stamp(dir.path())?));
        Ok(())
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
            if let Ok(current) = stamp(&shown) {
                self.stats.push((shown.clone(), current));
            }
        })?
        else {
            return Ok(None);
        };
        #[cfg(target_os = "macos")]
        let tracked = self.events.add(std::os::fd::AsFd::as_fd(&file));
        #[cfg(not(target_os = "macos"))]
        let tracked = false;
        if !tracked {
            self.stats.push((shown.clone(), stamp(&shown)?));
        }
        let text = read_text_capped(file, len, &shown, MAX_QUERY_FILE_BYTES)?;
        let digest: [u8; 32] = Sha256::digest(text.as_bytes()).into();
        self.file_hashes.insert(shown, digest);
        Ok(Some(text))
    }
}

// On Darwin a single nonblocking kqueue poll can validate thousands of
// inputs. Keep headroom for concurrent tools and fall back to stat for the
// remainder, or when the filesystem cannot supply vnode notifications.
#[cfg(target_os = "macos")]
mod darwin {
    use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

    #[derive(Debug)]
    pub(super) struct Events {
        queue: Option<OwnedFd>,
        handles: Vec<OwnedFd>,
        limit: usize,
    }
    impl Events {
        pub(super) fn new() -> Self {
            // SAFETY: kqueue returns a fresh descriptor on success.
            let fd = unsafe { libc::kqueue() };
            // SAFETY: a nonnegative descriptor is owned by this queue.
            let queue = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) });
            let mut limits = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: limits is a writable rlimit.
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limits) };
            Self {
                queue,
                handles: Vec::new(),
                limit: (limits.rlim_cur as usize).saturating_sub(192).min(4096),
            }
        }
        pub(super) fn add(&mut self, file: BorrowedFd<'_>) -> bool {
            let Some(queue) = &self.queue else {
                return false;
            };
            if self.handles.len() >= self.limit {
                return false;
            }
            let Ok(handle) = file.try_clone_to_owned() else {
                return false;
            };
            let change = libc::kevent {
                ident: handle.as_raw_fd() as usize,
                filter: libc::EVFILT_VNODE,
                flags: libc::EV_ADD,
                fflags: libc::NOTE_WRITE
                    | libc::NOTE_DELETE
                    | libc::NOTE_RENAME
                    | libc::NOTE_ATTRIB
                    | libc::NOTE_REVOKE
                    | libc::NOTE_EXTEND,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            // SAFETY: one initialized change, no output buffer, live descriptors.
            if unsafe {
                libc::kevent(
                    queue.as_raw_fd(),
                    &change,
                    1,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null(),
                )
            } != 0
            {
                return false;
            }
            self.handles.push(handle);
            true
        }
        pub(super) fn changed(&self) -> bool {
            let Some(queue) = &self.queue else {
                return false;
            };
            let mut event = std::mem::MaybeUninit::uninit();
            let timeout = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: one writable event slot, no changes, zero timeout.
            unsafe {
                libc::kevent(
                    queue.as_raw_fd(),
                    std::ptr::null(),
                    0,
                    event.as_mut_ptr(),
                    1,
                    &timeout,
                ) != 0
            }
        }
    }
}
