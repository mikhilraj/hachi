//! Track changes through opened handles, falling back to metadata snapshots.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use shared_kernel_domain::error::{HachiError, Result};

use crate::dir::Dir;
use crate::proc::check_cancelled;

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

/// A set of directory and file subscriptions used to validate a single snapshot.
#[derive(Debug, Default)]
pub struct ChangeWatch {
    stats: Vec<(PathBuf, Stamp)>,
    #[cfg(target_os = "macos")]
    events: darwin::Events,
}

impl ChangeWatch {
    /// Subscribe to directory entries as well as attributes.
    pub fn track_dir(&mut self, dir: &Dir) -> Result<()> {
        #[cfg(target_os = "macos")]
        if self.events.add(dir.as_fd()) {
            return Ok(());
        }
        self.track_path(dir.path())
    }

    /// Keep a subscription to the opened file if possible.
    pub fn track_file(&mut self, path: &Path, file: &File) -> Result<()> {
        #[cfg(target_os = "macos")]
        if self.events.add(std::os::fd::AsFd::as_fd(file)) {
            return Ok(());
        }
        #[cfg(not(target_os = "macos"))]
        let _ = file;
        self.track_path(path)
    }

    /// Metadata can remain readable when opening the file is denied.
    pub fn track_path(&mut self, path: &Path) -> Result<()> {
        self.stats.push((path.to_owned(), stamp(path)?));
        Ok(())
    }

    pub fn current(&self) -> Result<bool> {
        #[cfg(target_os = "macos")]
        if self.events.changed() {
            // A directory event may represent a new file absent from the last snapshot.
            return Ok(false);
        }
        for (path, old) in &self.stats {
            check_cancelled()?;
            if stamp(path).as_ref().ok() != Some(old) {
                return Ok(false);
            }
        }
        Ok(true)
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
    impl Default for Events {
        fn default() -> Self {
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
    }

    impl Events {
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
            // Other graphs in this process share RLIMIT_NOFILE. Duplicates use
            // the lowest free descriptor. Leave room for ordinary traversal even
            // when two graphs are loading concurrently.
            if handle.as_raw_fd() as usize >= self.limit {
                return false;
            }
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::proc::CancelScope;
    use crate::publication::temp_name;

    use super::*;

    #[test]
    fn a_replacement_invalidates_the_watched_file() {
        let root = std::env::temp_dir().join(temp_name("watch"));
        fs::create_dir(&root).expect("mkdir");
        let path = root.join("file");
        fs::write(&path, "first").expect("create");
        let mut changes = ChangeWatch::default();
        let file = File::open(&path).expect("open");
        changes.track_file(&path, &file).expect("watch");
        drop(file);
        assert!(changes.current().expect("initial snapshot"));
        fs::rename(&path, root.join("previous")).expect("rename");
        fs::write(&path, "replacement").expect("replace");
        assert!(!changes.current().expect("check replacement"));
        fs::remove_dir_all(root).expect("cleanup");
    }

    #[test]
    fn metadata_fallback_honors_cancellation() {
        let mut changes = ChangeWatch::default();
        let path = std::env::temp_dir().canonicalize().expect("temp dir");
        changes.track_path(&path).expect("watch metadata");
        let _scope = CancelScope::enter(Arc::new(AtomicBool::new(true)));
        assert!(matches!(changes.current(), Err(HachiError::Cancelled)));
    }
}
