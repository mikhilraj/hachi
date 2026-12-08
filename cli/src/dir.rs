//! Directories that are opened once and then read through their handle.
//!
//! On Unix a [`Dir`] holds a descriptor of its directory. Everything below it is reached one path
//! component at a time from that descriptor (`openat` with `O_NOFOLLOW`, `fstatat` with
//! `AT_SYMLINK_NOFOLLOW`) and listed through it (`fdopendir`), so a directory that is renamed or
//! swapped for a symlink after it was opened can never redirect a read, a listing or a digest.
//!
//! POSIX has no open call that accepts only a regular file. [`Dir::open_file`] therefore looks at
//! an entry before opening it, opens it without blocking and without letting it become the
//! controlling terminal (`O_NONBLOCK | O_NOCTTY`), and checks the type again on the opened
//! descriptor: an entry swapped for a FIFO or device in between can be opened, but it is refused
//! before anything is read from it.
//!
//! Other platforms offer no such calls in the standard library. There the same operations walk
//! path names and check every component with `symlink_metadata` first, so a component swapped
//! between that check and its use is not detected.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};

use crate::error::{HachiError, Result};

/// What a directory entry is, observed without following a symlink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryKind {
    File,
    Dir,
    Symlink,
    /// A FIFO, socket, device or anything else that is neither a regular file nor a directory.
    Other,
}

/// An opened directory.
#[derive(Debug)]
pub(crate) struct Dir {
    /// Where the directory was when it was opened: for diagnostics, and off Unix for access.
    path: PathBuf,
    #[cfg(unix)]
    fd: std::os::fd::OwnedFd,
}

impl Dir {
    /// Open the directory at `path`, refusing a symlink as its last component.
    ///
    /// The parent is resolved by path, so a symlink above the last component (such as macOS's
    /// `/tmp`) is followed; the directory itself is opened without following a symlink.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        imp::open(path)
    }

    /// The path the directory was opened at (for diagnostics).
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Another handle of the same opened directory.
    pub(crate) fn try_clone(&self) -> Result<Self> {
        imp::try_clone(self)
    }

    /// What the entry `name` is, without following a symlink; `Ok(None)` when it does not exist.
    pub(crate) fn kind(&self, name: &str) -> Result<Option<EntryKind>> {
        check_component(name, &self.path)?;
        imp::kind(self, name)
    }

    /// The subdirectory `name`; `Ok(None)` when nothing, or something other than a directory, is
    /// there. A symlink is refused.
    pub(crate) fn open_dir(&self, name: &str) -> Result<Option<Self>> {
        check_component(name, &self.path)?;
        imp::open_dir(self, name)
    }

    /// The regular file `name` with its length; `Ok(None)` when nothing, or something other than
    /// a regular file, is there. A symlink is refused.
    pub(crate) fn open_file(&self, name: &str) -> Result<Option<(File, u64)>> {
        check_component(name, &self.path)?;
        imp::open_file(self, name)
    }

    /// The names of the directory's entries (without `.` and `..`), in no particular order.
    pub(crate) fn entry_names(&self) -> Result<Vec<OsString>> {
        imp::entry_names(self)
    }

    /// The directory reached from this one through `components`, one at a time; `Ok(None)` when
    /// one of them is missing or not a directory. A symlink on the way is refused.
    pub(crate) fn walk(&self, components: &[&str]) -> Result<Option<Self>> {
        let mut current = self.try_clone()?;
        for component in components {
            match current.open_dir(component)? {
                Some(next) => current = next,
                None => return Ok(None),
            }
        }
        Ok(Some(current))
    }
}

/// Refuse anything but one ordinary path component.
fn check_component(name: &str, within: &Path) -> Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\0'])
        || (cfg!(windows) && name.contains('\\'))
    {
        return Err(HachiError::PathEscape(format!(
            "invalid path component '{name}' below '{}'",
            within.display()
        )));
    }
    Ok(())
}

fn symlink_refused(path: &Path) -> HachiError {
    HachiError::PathEscape(format!("symlink refused at '{}'", path.display()))
}

#[cfg(unix)]
mod imp {
    use std::ffi::{CStr, CString, OsString};
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::Path;

    use super::{Dir, EntryKind, symlink_refused};
    use crate::error::{HachiError, Result};

    fn c_string(bytes: &[u8]) -> io::Result<CString> {
        CString::new(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))
    }

    /// `openat(dir, name, flags | O_CLOEXEC)`, retried when interrupted.
    fn open_at(dir: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<OwnedFd> {
        loop {
            // SAFETY: `dir` is an open descriptor or `AT_FDCWD`, and `name` is NUL-terminated.
            let fd = unsafe { libc::openat(dir, name.as_ptr(), flags | libc::O_CLOEXEC) };
            if fd >= 0 {
                // SAFETY: `fd` was just returned by `openat` and has no other owner.
                return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
            }
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
        }
    }

    /// What `name` in `dir` is, without following a symlink; `None` when it does not exist.
    fn kind_at(dir: RawFd, name: &CStr) -> io::Result<Option<EntryKind>> {
        // SAFETY: `stat` is plain data that `fstatat` fills in.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `dir` is an open descriptor or `AT_FDCWD`, `name` is NUL-terminated and `stat`
        // is a valid out-pointer.
        if unsafe { libc::fstatat(dir, name.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) } == 0 {
            return Ok(Some(match stat.st_mode & libc::S_IFMT {
                libc::S_IFREG => EntryKind::File,
                libc::S_IFDIR => EntryKind::Dir,
                libc::S_IFLNK => EntryKind::Symlink,
                _ => EntryKind::Other,
            }));
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::ENOENT | libc::ENOTDIR) => Ok(None),
            _ => Err(err),
        }
    }

    pub(super) fn open(path: &Path) -> Result<Dir> {
        let io_err = |err| HachiError::io(path, err);
        let directory = libc::O_RDONLY | libc::O_DIRECTORY;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            // The file system root, or a path ending in `..`: no last component to check.
            let c_path = c_string(path.as_os_str().as_bytes()).map_err(io_err)?;
            let fd = open_at(libc::AT_FDCWD, &c_path, directory).map_err(io_err)?;
            return Ok(Dir {
                path: path.to_path_buf(),
                fd,
            });
        };
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        let c_parent = c_string(parent.as_os_str().as_bytes()).map_err(io_err)?;
        let parent_fd = open_at(libc::AT_FDCWD, &c_parent, directory).map_err(io_err)?;
        let c_name = c_string(name.as_bytes()).map_err(io_err)?;
        let fd = match open_at(parent_fd.as_raw_fd(), &c_name, directory | libc::O_NOFOLLOW) {
            Ok(fd) => fd,
            Err(err) => {
                let found = kind_at(parent_fd.as_raw_fd(), &c_name).ok().flatten();
                return Err(if found == Some(EntryKind::Symlink) {
                    symlink_refused(path)
                } else {
                    io_err(err)
                });
            }
        };
        // Diagnostics name the directory where its (followed) parent really is.
        let shown = std::fs::canonicalize(parent)
            .map_or_else(|_| path.to_path_buf(), |resolved| resolved.join(name));
        Ok(Dir { path: shown, fd })
    }

    pub(super) fn try_clone(dir: &Dir) -> Result<Dir> {
        Ok(Dir {
            path: dir.path.clone(),
            fd: dir
                .fd
                .try_clone()
                .map_err(|e| HachiError::io(&dir.path, e))?,
        })
    }

    fn c_name(dir: &Dir, name: &str) -> Result<CString> {
        c_string(name.as_bytes()).map_err(|e| HachiError::io(dir.path.join(name), e))
    }

    pub(super) fn kind(dir: &Dir, name: &str) -> Result<Option<EntryKind>> {
        kind_at(dir.fd.as_raw_fd(), &c_name(dir, name)?)
            .map_err(|e| HachiError::io(dir.path.join(name), e))
    }

    /// How often an open is retried when the entry changed between the failed open and the
    /// look that followed it.
    const OPEN_ATTEMPTS: usize = 4;

    /// Whether a failed open met something other than a directory or file that is there now:
    /// nothing (`ENOENT`), a symlink (`ELOOP`, or `EMLINK` on the BSDs) or a non-directory
    /// (`ENOTDIR`), i.e. the entry changed in between.
    fn met_another_entry(err: &io::Error) -> bool {
        matches!(
            err.raw_os_error(),
            Some(libc::ENOENT | libc::ELOOP | libc::EMLINK | libc::ENOTDIR)
        )
    }

    fn kept_changing(path: &Path) -> HachiError {
        HachiError::io(
            path,
            io::Error::other("the entry kept being changed while it was opened"),
        )
    }

    pub(super) fn open_dir(dir: &Dir, name: &str) -> Result<Option<Dir>> {
        let path = dir.path.join(name);
        let c_name = c_name(dir, name)?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        for _ in 0..OPEN_ATTEMPTS {
            match open_at(dir.fd.as_raw_fd(), &c_name, flags) {
                Ok(fd) => return Ok(Some(Dir { path, fd })),
                // What is there now decides: nothing, a symlink, something else, or a directory
                // that either replaced what the open met (try again) or cannot be opened.
                Err(err) => match kind_at(dir.fd.as_raw_fd(), &c_name)
                    .map_err(|e| HachiError::io(&path, e))?
                {
                    None | Some(EntryKind::File | EntryKind::Other) => return Ok(None),
                    Some(EntryKind::Symlink) => return Err(symlink_refused(&path)),
                    Some(EntryKind::Dir) if met_another_entry(&err) => {}
                    Some(EntryKind::Dir) => return Err(HachiError::io(&path, err)),
                },
            }
        }
        Err(kept_changing(&path))
    }

    pub(super) fn open_file(dir: &Dir, name: &str) -> Result<Option<(File, u64)>> {
        let path = dir.path.join(name);
        let c_name = c_name(dir, name)?;
        let look = || kind_at(dir.fd.as_raw_fd(), &c_name).map_err(|e| HachiError::io(&path, e));
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
        for _ in 0..OPEN_ATTEMPTS {
            // Look first, so a FIFO, socket or device is normally never opened at all.
            match look()? {
                None | Some(EntryKind::Dir | EntryKind::Other) => return Ok(None),
                Some(EntryKind::Symlink) => return Err(symlink_refused(&path)),
                Some(EntryKind::File) => {}
            }
            match open_at(dir.fd.as_raw_fd(), &c_name, flags) {
                Ok(fd) => {
                    let file = File::from(fd);
                    let meta = file.metadata().map_err(|e| HachiError::io(&path, e))?;
                    // Swapped for something else after the look: refused before any read.
                    return Ok(meta.is_file().then_some((file, meta.len())));
                }
                Err(err) if met_another_entry(&err) => {}
                Err(err) => {
                    return match look()? {
                        None | Some(EntryKind::Dir | EntryKind::Other) => Ok(None),
                        Some(EntryKind::Symlink) => Err(symlink_refused(&path)),
                        Some(EntryKind::File) => Err(HachiError::io(&path, err)),
                    };
                }
            }
        }
        Err(kept_changing(&path))
    }

    pub(super) fn entry_names(dir: &Dir) -> Result<Vec<OsString>> {
        let io_err = |err| HachiError::io(&dir.path, err);
        // A new descriptor of the same directory, so no two listings share a read position.
        let fresh = open_at(dir.fd.as_raw_fd(), c".", libc::O_RDONLY | libc::O_DIRECTORY)
            .map_err(io_err)?;
        // SAFETY: `fresh` is an open directory descriptor; on success the stream owns it.
        let stream = unsafe { libc::fdopendir(fresh.as_raw_fd()) };
        if stream.is_null() {
            return Err(io_err(io::Error::last_os_error()));
        }
        // The stream now owns the descriptor and closes it.
        let _ = fresh.into_raw_fd();
        let stream = Stream(stream);

        let mut names = Vec::new();
        loop {
            let errno_known = clear_errno();
            // SAFETY: `stream.0` is an open directory stream.
            let entry = unsafe { libc::readdir(stream.0) };
            if entry.is_null() {
                // `NULL` is the end of the directory, or an error when `errno` was set.
                return match io::Error::last_os_error().raw_os_error() {
                    Some(code) if errno_known && code != 0 => {
                        Err(io_err(io::Error::from_raw_os_error(code)))
                    }
                    _ => Ok(names),
                };
            }
            // SAFETY: `entry` points to an entry that stays valid until the next `readdir` call
            // on this stream, and its name is NUL-terminated.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                names.push(OsString::from_vec(name.to_vec()));
            }
        }
    }

    /// An open directory stream, closed (with its descriptor) when dropped.
    struct Stream(*mut libc::DIR);

    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: the stream is open and is closed exactly once, here.
            unsafe { libc::closedir(self.0) };
        }
    }

    /// Reset this thread's `errno`, so that a `NULL` from `readdir` can be told apart from an
    /// error; `false` where the location of `errno` is not known here.
    fn clear_errno() -> bool {
        match errno_location() {
            Some(location) => {
                // SAFETY: `location` is this thread's `errno`, valid for the thread's lifetime.
                unsafe { *location = 0 };
                true
            }
            None => false,
        }
    }

    #[cfg(any(target_vendor = "apple", target_os = "freebsd"))]
    fn errno_location() -> Option<*mut libc::c_int> {
        // SAFETY: `__error` has no preconditions.
        Some(unsafe { libc::__error() })
    }

    #[cfg(any(
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "hurd",
        target_os = "emscripten",
        target_os = "redox"
    ))]
    fn errno_location() -> Option<*mut libc::c_int> {
        // SAFETY: `__errno_location` has no preconditions.
        Some(unsafe { libc::__errno_location() })
    }

    #[cfg(any(target_os = "android", target_os = "netbsd", target_os = "openbsd"))]
    fn errno_location() -> Option<*mut libc::c_int> {
        // SAFETY: `__errno` has no preconditions.
        Some(unsafe { libc::__errno() })
    }

    #[cfg(not(any(
        target_vendor = "apple",
        target_os = "freebsd",
        target_os = "linux",
        target_os = "dragonfly",
        target_os = "hurd",
        target_os = "emscripten",
        target_os = "redox",
        target_os = "android",
        target_os = "netbsd",
        target_os = "openbsd"
    )))]
    fn errno_location() -> Option<*mut libc::c_int> {
        None
    }
}

#[cfg(not(unix))]
mod imp {
    use std::ffi::OsString;
    use std::fs::{self, File};
    use std::io;
    use std::path::Path;

    use super::{Dir, EntryKind, symlink_refused};
    use crate::error::{HachiError, Result};

    fn kind_of_path(path: &Path) -> Result<Option<EntryKind>> {
        match fs::symlink_metadata(path) {
            Ok(meta) => {
                let kind = meta.file_type();
                Ok(Some(if kind.is_symlink() {
                    EntryKind::Symlink
                } else if kind.is_dir() {
                    EntryKind::Dir
                } else if kind.is_file() {
                    EntryKind::File
                } else {
                    EntryKind::Other
                }))
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                Ok(None)
            }
            Err(err) => Err(HachiError::io(path, err)),
        }
    }

    pub(super) fn open(path: &Path) -> Result<Dir> {
        match kind_of_path(path)? {
            Some(EntryKind::Dir) => Ok(Dir {
                path: fs::canonicalize(path).map_err(|e| HachiError::io(path, e))?,
            }),
            Some(EntryKind::Symlink) => Err(symlink_refused(path)),
            _ => Err(HachiError::io(
                path,
                io::Error::new(io::ErrorKind::NotADirectory, "not a directory"),
            )),
        }
    }

    pub(super) fn try_clone(dir: &Dir) -> Result<Dir> {
        Ok(Dir {
            path: dir.path.clone(),
        })
    }

    pub(super) fn kind(dir: &Dir, name: &str) -> Result<Option<EntryKind>> {
        kind_of_path(&dir.path.join(name))
    }

    pub(super) fn open_dir(dir: &Dir, name: &str) -> Result<Option<Dir>> {
        let path = dir.path.join(name);
        match kind_of_path(&path)? {
            Some(EntryKind::Dir) => Ok(Some(Dir { path })),
            Some(EntryKind::Symlink) => Err(symlink_refused(&path)),
            _ => Ok(None),
        }
    }

    pub(super) fn open_file(dir: &Dir, name: &str) -> Result<Option<(File, u64)>> {
        let path = dir.path.join(name);
        match kind_of_path(&path)? {
            Some(EntryKind::File) => crate::pin::open_regular_file(&path).map(Some),
            Some(EntryKind::Symlink) => Err(symlink_refused(&path)),
            _ => Ok(None),
        }
    }

    pub(super) fn entry_names(dir: &Dir) -> Result<Vec<OsString>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&dir.path).map_err(|e| HachiError::io(&dir.path, e))? {
            names.push(entry.map_err(|e| HachiError::io(&dir.path, e))?.file_name());
        }
        Ok(names)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::io::Read;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn scratch(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hachi-dir-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn a_directory_is_listed_and_read_through_its_handle() {
        let base = scratch("handle");
        let root = base.join("root");
        fs::create_dir_all(root.join("sub")).expect("mkdir");
        fs::write(root.join("sub/a.toml"), "inside").expect("write");
        fs::write(root.join("top.md"), "top").expect("write");
        let dir = Dir::open(&root).expect("open");

        // Renaming the directory away and putting another one at its path changes nothing for
        // the handle: it keeps reading the directory it opened.
        fs::rename(&root, base.join("moved")).expect("move away");
        fs::create_dir_all(root.join("sub")).expect("recreate");
        fs::write(root.join("sub/a.toml"), "impostor").expect("write impostor");

        let mut names: Vec<String> = dir
            .entry_names()
            .expect("names")
            .into_iter()
            .map(|n| n.into_string().expect("utf-8"))
            .collect();
        names.sort();
        assert_eq!(names, ["sub", "top.md"]);
        let sub = dir.open_dir("sub").expect("open sub").expect("a directory");
        let (mut file, len) = sub.open_file("a.toml").expect("open").expect("a file");
        let mut text = String::new();
        file.read_to_string(&mut text).expect("read");
        assert_eq!((text.as_str(), len), ("inside", 6));
        assert_eq!(dir.kind("missing").expect("kind"), None);
        assert!(dir.open_file("sub").expect("not a file").is_none());
        assert!(dir.walk(&["sub"]).expect("walk").is_some());
        assert!(dir.walk(&["missing", "x"]).expect("walk").is_none());
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn symlinks_and_odd_components_are_refused() {
        let base = scratch("links");
        let root = base.join("root");
        fs::create_dir_all(&root).expect("mkdir");
        fs::write(base.join("outside.toml"), "outside").expect("write");
        symlink(base.join("outside.toml"), root.join("file-link")).expect("symlink");
        symlink(&base, root.join("dir-link")).expect("symlink");
        let dir = Dir::open(&root).expect("open");
        for name in ["file-link", "dir-link"] {
            assert!(dir.open_file(name).is_err(), "{name}");
            assert!(dir.open_dir(name).is_err(), "{name}");
            assert_eq!(dir.kind(name).expect("kind"), Some(EntryKind::Symlink));
        }
        for bad in ["", ".", "..", "a/b"] {
            assert!(dir.open_file(bad).is_err(), "{bad:?}");
        }
        let err = Dir::open(&root.join("dir-link")).expect_err("symlinked root");
        assert!(err.to_string().contains("symlink"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }
}
