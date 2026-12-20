//! Directories that are opened once and then read and written through their handle.
//!
//! A [`Dir`] holds a native handle of its directory: a descriptor on Unix, a directory handle on
//! Windows. Everything below it is reached one path component at a time relative to that handle
//! (Unix: `openat` with `O_NOFOLLOW` and `fstatat` with `AT_SYMLINK_NOFOLLOW`; Windows:
//! `NtCreateFile` with the held handle as the root directory and `FILE_OPEN_REPARSE_POINT`),
//! listed through it, and created, renamed and removed relative to it. A directory that is renamed
//! or swapped for a symlink or junction after it was opened therefore never redirects a read, a
//! listing, a digest or a write.
//!
//! Every component is first checked to be exactly one ordinary file name (see
//! [`component_problem`]), on every platform alike: in particular no separator (`/` or `\`) and no
//! `:`, which Windows reads as a drive or volume prefix or as an alternate data stream.
//!
//! POSIX has no open call that accepts only a regular file. [`Dir::open_file`] therefore looks at
//! an entry before opening it, opens it without blocking and without letting it become the
//! controlling terminal (`O_NONBLOCK | O_NOCTTY`), and checks the type again on the opened
//! descriptor: an entry swapped for a FIFO or device in between can be opened, but it is refused
//! before anything is read from it. On Windows a reparse point (symlink or junction) is never
//! followed.
//!
//! Platforms other than Unix and Windows offer no such calls in the standard library. There the
//! same operations walk path names and check every component with `symlink_metadata` first, so a
//! component swapped between that check and its use is not detected.

pub use shared_kernel_domain::component::component_problem;
use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};

use shared_kernel_domain::error::{HachiError, Result};
use shared_serialization_infrastructure::serde;

/// What a directory entry is, observed without following a symlink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// A symlink, or on Windows any reparse point (a junction included).
    Symlink,
    /// A FIFO, socket, device or anything else that is neither a regular file nor a directory
    /// (never found in a Windows directory).
    #[cfg_attr(windows, allow(dead_code))]
    Other,
}

/// The identity of one file system entry: on Unix its device and inode, on Windows its volume
/// serial and file index. A platform that cannot report either reports `(0, 0)` for a file and
/// a hash of the canonical path for a directory, matching [`Dir::is_same_dir`]'s fallback there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
#[serde(deny_unknown_fields)]
pub struct EntryIdentity {
    volume: u64,
    index: u64,
}

impl EntryIdentity {
    pub fn new(volume: u64, index: u64) -> Self {
        Self { volume, index }
    }
}

/// The identity of the opened file `file` (see [`EntryIdentity`]).
pub fn file_identity(file: &File) -> std::io::Result<EntryIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata()?;
        Ok(EntryIdentity::new(meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        imp::file_identity(file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(EntryIdentity::new(0, 0))
    }
}

/// An opened directory.
#[derive(Debug)]
pub struct Dir {
    /// Where the directory was when it was opened: for diagnostics (and, off Unix and Windows,
    /// for access).
    path: PathBuf,
    #[cfg(unix)]
    fd: std::os::fd::OwnedFd,
    #[cfg(windows)]
    handle: File,
}

impl Dir {
    /// Open the directory at `path`, refusing a symlink as its last component.
    ///
    /// The parent is resolved by path, so a symlink above the last component (such as macOS's
    /// `/tmp`) is followed; the directory itself is opened without following a symlink.
    pub fn open(path: &Path) -> Result<Self> {
        imp::open(path)
    }

    /// The path the directory was opened at (for diagnostics).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Another handle of the same opened directory.
    pub fn try_clone(&self) -> Result<Self> {
        imp::try_clone(self)
    }

    /// What the entry `name` is, without following a symlink; `Ok(None)` when it does not exist.
    pub fn kind(&self, name: &str) -> Result<Option<EntryKind>> {
        check_component(name, &self.path)?;
        imp::kind(self, name)
    }

    /// Read the target stored in a symlink without resolving it.
    pub fn read_link(&self, name: &str) -> Result<OsString> {
        check_component(name, &self.path)?;
        imp::read_link(self, name)
    }

    /// The subdirectory `name`; `Ok(None)` when nothing, or something other than a directory, is
    /// there. A symlink is refused.
    pub fn open_dir(&self, name: &str) -> Result<Option<Self>> {
        check_component(name, &self.path)?;
        imp::open_dir(self, name)
    }

    /// The regular file `name` with its length; `Ok(None)` when nothing, or something other than
    /// a regular file, is there. A symlink is refused.
    pub fn open_file(&self, name: &str) -> Result<Option<(File, u64)>> {
        check_component(name, &self.path)?;
        imp::open_file(self, name)
    }

    /// Inspect a literal path from a Git index. A tracked Unix filename may
    /// contain ':' and '\\' even though the portable stack format forbids
    /// both. Keep that exception local to read-only worktree inspection.
    /// Never resolve a symlink, including a replacement during the walk.
    pub fn tracked_file(
        &self,
        path: &str,
        open: bool,
    ) -> Result<(Option<EntryKind>, Option<File>)> {
        let mut current = None;
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            let parent = current.as_ref().unwrap_or(self);
            #[cfg(unix)]
            if matches!(name, "" | "." | "..") || name.contains('\0') {
                return Err(HachiError::PathEscape(path.to_string()));
            }
            #[cfg(not(unix))]
            check_component(name, &parent.path)?;
            let kind = imp::kind(parent, name)?;
            if kind == Some(EntryKind::Symlink) {
                return Err(HachiError::GateScope(format!(
                    "refusing symbolic link in {}",
                    path.replace('\n', "\\n")
                )));
            }
            if parts.peek().is_none() {
                if open && kind == Some(EntryKind::File) {
                    let (file, _) = imp::open_file(parent, name)?.ok_or_else(|| {
                        HachiError::GateScope(format!("file changed during inspection: {path}"))
                    })?;
                    return Ok((kind, Some(file)));
                }
                return Ok((kind, None));
            }
            if kind != Some(EntryKind::Dir) {
                return Ok((None, None));
            }
            current = imp::open_dir(parent, name)?;
            if current.is_none() {
                return Ok((None, None));
            }
        }
        Err(HachiError::PathEscape(path.to_string()))
    }

    /// Whether the entry `name` is a regular file, looked at without following a symlink and
    /// without opening it, so whether it may be read does not matter; `Ok(false)` when nothing,
    /// or something other than a regular file, is there. A symlink is refused, as by
    /// [`Dir::open_file`].
    pub fn is_file(&self, name: &str) -> Result<bool> {
        match self.kind(name)? {
            Some(EntryKind::File) => Ok(true),
            Some(EntryKind::Symlink) => Err(symlink_refused(&self.path.join(name))),
            None | Some(EntryKind::Dir | EntryKind::Other) => Ok(false),
        }
    }

    /// For optional metadata where absence selects a default, only a missing
    /// entry may return false. A directory or special file is a configuration error.
    pub fn require_file_if_present(&self, name: &str) -> Result<bool> {
        match self.kind(name)? {
            None => Ok(false),
            Some(EntryKind::File) => Ok(true),
            Some(EntryKind::Symlink) => Err(symlink_refused(&self.path.join(name))),
            Some(EntryKind::Dir | EntryKind::Other) => Err(HachiError::InvalidManifest(format!(
                "not a regular file: {}",
                self.path.join(name).display()
            ))),
        }
    }

    /// Hand the name of every entry (without `.` and `..`) to `visit` as soon as it is read, in no
    /// particular order. An error from `visit` ends the listing at once and is returned, so a
    /// caller that charges every name against a limit never holds more than that limit.
    pub fn for_each_entry(&self, visit: &mut dyn FnMut(OsString) -> Result<()>) -> Result<()> {
        imp::for_each_entry(self, visit)
    }

    /// The names of the directory's entries (without `.` and `..`), in no particular order.
    pub fn entry_names(&self) -> Result<Vec<OsString>> {
        let mut names = Vec::new();
        self.for_each_entry(&mut |name| {
            names.push(name);
            Ok(())
        })?;
        Ok(names)
    }

    /// The directory reached from this one through `components`, one at a time; `Ok(None)` when
    /// one of them is missing or not a directory. A symlink on the way is refused.
    pub fn walk(&self, components: &[&str]) -> Result<Option<Self>> {
        let mut current = self.try_clone()?;
        for component in components {
            match current.open_dir(component)? {
                Some(next) => current = next,
                None => return Ok(None),
            }
        }
        Ok(Some(current))
    }

    /// Whether anyone may write to the directory itself (see [`is_writable`]); on Windows its
    /// DACL counts too, because the read-only attribute of a directory keeps nobody from adding,
    /// replacing or removing its entries.
    pub fn is_writable(&self) -> Result<bool> {
        imp::dir_is_writable(self)
    }

    /// Remove every write permission of the directory itself, and report whether nobody may
    /// write to it now (see [`Dir::is_writable`]): a file system that does not enforce
    /// permissions (FAT, exFAT) accepts the change and leaves the directory writable.
    ///
    /// On Unix its write permission bits are cleared and, on macOS, an ACL that allows a write is
    /// removed. On Windows its read-only attribute is set and its DACL is replaced by a protected
    /// copy whose entries allow nothing but reading and traversing, so each principal keeps the
    /// read access it had.
    pub fn make_read_only(&self) -> Result<bool> {
        imp::make_read_only(self)
    }

    /// [`Dir::make_read_only`] for the regular file `name` of this directory, opened without
    /// following a symlink (a symlink is refused, as is anything else that is no regular file).
    /// On Windows a file gets its read-only attribute, which keeps everyone from writing it.
    ///
    /// On Unix and Windows a file with other names (hard links) is refused too and left
    /// unchanged, whatever its permissions: every name shares them (on Windows the read-only
    /// attribute), so changing them would change files elsewhere, and leaving them would let the
    /// other names write it.
    pub fn make_file_read_only(&self, name: &str) -> Result<bool> {
        check_component(name, &self.path)?;
        imp::make_file_read_only(self, name)
    }

    /// Let the owner add and remove entries of the directory itself again: on Unix the owner's
    /// write and search permission bits are set; on Windows its DACL becomes a protected one that
    /// grants this process's user full access, and its read-only attribute is cleared.
    pub fn make_writable(&self) -> Result<()> {
        imp::make_writable(self)
    }

    /// Clear the read-only attribute of the regular file `name` of this directory, opened without
    /// following a symlink, unless the file has other names (hard links): they would all change
    /// with it. Unix needs no such step, because removing a file depends on its directory alone.
    #[cfg(not(unix))]
    pub fn make_file_writable(&self, name: &str) -> Result<()> {
        check_component(name, &self.path)?;
        imp::make_file_writable(self, name)
    }

    /// Create the subdirectory `name`, which must not exist, and open it.
    ///
    /// A `private` directory is its owner's alone from its creation: mode `0700` on Unix (an ACL
    /// it inherits is the caller's to remove), and on Windows a protected DACL that grants this
    /// process's user, and nobody else, full access, inherited by everything created inside.
    pub fn create_dir(&self, name: &str, private: bool) -> Result<Self> {
        check_component(name, &self.path)?;
        imp::create_dir(self, name, private)
    }

    /// Create the regular file `name`, which must not exist, for reading and writing.
    ///
    /// A `private` file is created owner-only on Unix (mode `0600`) and, on Windows, with the
    /// access needed to give it another file's owner, group and DACL.
    pub fn create_file(&self, name: &str, private: bool) -> Result<File> {
        check_component(name, &self.path)?;
        imp::create_file(self, name, private)
    }

    /// [`Dir::create_file`] with the permission bits `mode` (less the process's umask): for the
    /// cache export, which gives each file the mode its blob was committed with.
    #[cfg(unix)]
    pub fn create_file_with_mode(&self, name: &str, mode: u32) -> Result<File> {
        check_component(name, &self.path)?;
        imp::create_file_with_mode(self, name, mode)
    }

    /// Give a file a second name in this directory without following a symlink
    /// or replacing any existing entry at the new name.
    pub fn hard_link(&self, from: &str, to: &str) -> Result<()> {
        check_component(from, &self.path)?;
        check_component(to, &self.path)?;
        imp::hard_link(self, from, to)
    }

    /// Rename the entry `from` of this directory to `to` in `to_dir`, replacing a file there in
    /// one atomic step.
    pub fn rename(&self, from: &str, to_dir: &Dir, to: &str) -> Result<()> {
        check_component(from, &self.path)?;
        check_component(to, &to_dir.path)?;
        imp::rename(self, from, to_dir, to)
    }

    /// Rename the entry `from` of this directory to `to` in `to_dir` without replacing anything
    /// already there: an existing destination of any kind, a symlink included, yields an error
    /// of kind `AlreadyExists`, and no symlink is ever followed.
    ///
    /// This is one atomic call that refuses an existing destination: `renameatx_np` with
    /// `RENAME_EXCL` on Apple platforms, `renameat2` with `RENAME_NOREPLACE` on Linux and
    /// Android, and on Windows a rename without its replace flag. There is no fallback: a hard
    /// link at `to` followed by the removal of `from` is two steps, and the removal could take
    /// an entry another process put at `from` in between, and a look at `to` followed by a plain
    /// rename could replace an entry created in between. Where the platform or file system has
    /// no atomic no-replace rename (exFAT on macOS, for example), and on platforms other than
    /// Unix and Windows, nothing is renamed and the error is of kind `Unsupported`, so the
    /// caller fails safely without unlinking or replacing anything (see
    /// [`crate::publication::create_new_in`], which then creates the file exclusively in place).
    pub fn rename_new(&self, from: &str, to_dir: &Dir, to: &str) -> Result<()> {
        check_component(from, &self.path)?;
        check_component(to, &to_dir.path)?;
        imp::rename_new(self, from, to_dir, to)
    }

    /// Remove the file (or symlink) `name`.
    pub fn remove_file(&self, name: &str) -> Result<()> {
        check_component(name, &self.path)?;
        imp::remove_file(self, name)
    }

    /// Remove the empty subdirectory `name`.
    pub fn remove_dir(&self, name: &str) -> Result<()> {
        check_component(name, &self.path)?;
        imp::remove_dir(self, name)
    }

    /// Remove the entry `name` and, when it is a directory, everything below it, through this
    /// directory's handle: nothing above this directory is resolved again, so a directory
    /// renamed or swapped for a symlink meanwhile (this one or an ancestor) never redirects the
    /// removal. A symlink is removed itself, never followed, and a missing `name` is not an
    /// error.
    ///
    /// On Unix this is [`remove_tree`] below this directory's descriptor: no file or symlink has
    /// its permissions changed. Elsewhere every directory is made writable for this user before
    /// it is emptied (see [`Dir::make_writable`]) and every file loses its read-only attribute
    /// before it is removed, unless it has other names (see `Dir::make_file_writable`).
    pub fn remove_tree(&self, name: &str) -> Result<()> {
        check_component(name, &self.path)?;
        #[cfg(unix)]
        {
            imp::remove_tree_below(self, name)
        }
        #[cfg(not(unix))]
        {
            remove_tree_below(self, name, Dir::make_file_writable)
        }
    }

    /// Whether `other` names the same directory as this handle: the same entry on the same file
    /// system (device and inode on Unix, volume and file index on Windows), however its path was
    /// renamed or replaced since either handle was opened. A platform that keeps no directory
    /// handle can only compare the canonical paths the two were opened at.
    pub fn is_same_dir(&self, other: &Dir) -> Result<bool> {
        imp::is_same_dir(self, other)
    }

    /// This directory's identity (see [`EntryIdentity`]), read from its held handle where it
    /// has one, so a caller can record it and later check a reopened directory against it
    /// without holding this handle open meanwhile.
    pub fn identity(&self) -> Result<EntryIdentity> {
        imp::identity(self)
    }

    /// The identity of the regular file `name`, looked at without following a symlink and
    /// without opening it for reading, so whether it may be read does not matter; `Ok(None)`
    /// when nothing, or something other than a regular file, is there. A symlink is refused,
    /// as by [`Dir::open_file`].
    pub fn file_identity(&self, name: &str) -> Result<Option<EntryIdentity>> {
        check_component(name, &self.path)?;
        imp::file_identity_at(self, name)
    }

    /// An exclusive advisory lock on the directory itself, held until the returned file is
    /// dropped (or the process ends).
    #[cfg(unix)]
    pub fn lock_exclusive(&self) -> Result<File> {
        let file = imp::lock_handle(self)?;
        file.lock().map_err(|e| HachiError::io(&self.path, e))?;
        Ok(file)
    }

    #[cfg(unix)]
    pub fn lock_exclusive_while(&self, wait: impl Fn() -> Result<()>) -> Result<File> {
        let file = imp::lock_handle(self)?;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::WouldBlock) => wait()?,
                Err(std::fs::TryLockError::Error(e)) => return Err(HachiError::io(&self.path, e)),
            }
        }
    }

    /// The directory's descriptor.
    #[cfg(unix)]
    pub fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        use std::os::fd::AsFd;
        self.fd.as_fd()
    }
}

/// Refuse anything but one ordinary path component (see [`component_problem`]).
pub(crate) fn check_component(name: &str, within: &Path) -> Result<()> {
    match component_problem(name) {
        None => Ok(()),
        Some(problem) => Err(HachiError::PathEscape(format!(
            "invalid path component '{name}' below '{}': it is {problem}",
            within.display()
        ))),
    }
}

fn symlink_refused(path: &Path) -> HachiError {
    HachiError::PathEscape(format!("symlink refused at '{}'", path.display()))
}

/// The error of [`Dir::rename_new`] where the platform or file system cannot rename to `dest`
/// without the risk of replacing an entry created there meanwhile: kind `Unsupported`.
#[cfg(not(windows))]
fn cannot_rename_new(dest: &Path) -> HachiError {
    HachiError::io(
        dest,
        std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this file system cannot rename without replacing",
        ),
    )
}

/// The refusal to make the file at `path` read-only because it has `links` names (see
/// [`Dir::make_file_read_only`]).
#[cfg(any(unix, windows))]
fn other_names_refused(path: &Path, links: u64) -> HachiError {
    HachiError::io(
        path,
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "refusing to make it read-only: it has {links} names (hard links), which all share its permissions"
            ),
        ),
    )
}

/// How many names (hard links) the opened file has; `1` where the platform cannot tell.
pub fn link_count(file: &File) -> std::io::Result<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(file.metadata()?.nlink())
    }
    #[cfg(windows)]
    {
        imp::link_count(file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(1)
    }
}

/// Whether anyone may write to the opened file: on Unix a write permission bit, or on macOS an
/// ACL entry that allows a write (one that grants a write whatever the permission bits say);
/// elsewhere no read-only attribute.
pub fn is_writable(file: &File) -> std::io::Result<bool> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        imp::fd_is_writable(file.as_raw_fd())
    }
    #[cfg(not(unix))]
    {
        Ok(!file.metadata()?.permissions().readonly())
    }
}

/// Remove `path` and, when it is a directory, everything below it.
///
/// The parent of `path` is resolved by path; from there every directory is opened without
/// following a symlink and emptied through its own handle or descriptor. On Unix, entries are
/// removed with `unlinkat`, no file or symlink has its permissions changed, and only directories
/// being emptied get owner write/search bits through `fchmod`. Elsewhere, [`Dir::remove_tree`]
/// empties directories through opened directory handles, on Windows deleting read-only files
/// (including multi-hard-link files) via `FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE` without
/// modifying any other link. A symlink (or Windows junction) at or inside `path` is removed itself
/// without following its target, and a missing `path` or missing parent is not an error.
pub fn remove_tree(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        imp::remove_tree(path)
    }
    #[cfg(not(unix))]
    {
        let (Some(parent), Some(raw_name)) = (path.parent(), path.file_name()) else {
            return Err(HachiError::io(
                path,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "refusing to remove a file system root or a path ending in '..'",
                ),
            ));
        };
        let Some(name) = raw_name.to_str() else {
            return Err(HachiError::io(
                path,
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "cannot remove an entry whose name is not valid Unicode",
                ),
            ));
        };
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        let Some(parent_dir) = imp::open_parent_for_remove(parent)? else {
            return Ok(());
        };
        parent_dir.remove_tree(name)
    }
}

/// [`Dir::remove_tree`] off Unix, built on the other [`Dir`] operations, so it reaches every
/// entry relative to the handle of the directory holding it (on Windows; elsewhere by path, see
/// the module documentation).
#[cfg(any(not(unix), test))]
fn remove_tree_below(
    root: &Dir,
    name: &str,
    prepare_file: impl Fn(&Dir, &str) -> Result<()>,
) -> Result<()> {
    struct Pending {
        dir: Dir,
        name: String,
        children: std::vec::IntoIter<OsString>,
    }

    fn open_for_removal(dir: &Dir, name: &str) -> Result<Option<(Dir, Vec<OsString>)>> {
        let Some(sub) = dir.open_dir(name)? else {
            return Ok(None);
        };
        sub.make_writable()?;
        let children = sub.entry_names()?;
        Ok(Some((sub, children)))
    }

    fn ignore_missing(removed: Result<()>) -> Result<()> {
        match removed {
            // Removed by someone else meanwhile.
            Err(HachiError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
                Ok(())
            }
            removed => removed,
        }
    }

    // Hold ancestors until their last child is gone. Nesting grows this
    // worklist, never the native call stack, even during error unwinding.
    let mut stack = Vec::<Pending>::new();
    let mut name = name.to_owned();
    loop {
        let dir = stack.last().map_or(root, |pending| &pending.dir);
        let removed = match dir.kind(&name)? {
            None => Ok(()),
            Some(EntryKind::Dir) => match open_for_removal(dir, &name) {
                Ok(Some((sub, children))) => {
                    stack.push(Pending {
                        dir: sub,
                        name,
                        children: children.into_iter(),
                    });
                    Ok(())
                }
                // Something other than a directory is left for removal to refuse.
                Ok(None) => dir.remove_dir(&name),
                Err(err) => Err(err),
            },
            Some(EntryKind::File) => prepare_file(dir, &name).and_then(|()| dir.remove_file(&name)),
            // A directory link (on Windows also a junction) is removed as a directory.
            Some(EntryKind::Symlink) => dir
                .remove_file(&name)
                .or_else(|err| dir.remove_dir(&name).map_err(|_| err)),
            Some(EntryKind::Other) => dir.remove_file(&name),
        };
        ignore_missing(removed)?;
        loop {
            let Some(pending) = stack.last_mut() else {
                return Ok(());
            };
            if let Some(raw) = pending.children.next() {
                name = raw.into_string().map_err(|raw| {
                    HachiError::io(
                        pending.dir.path.join(&raw),
                        std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            "cannot remove an entry whose name is not valid Unicode",
                        ),
                    )
                })?;
                break;
            }
            // Close the child handle before attempting deletion on Windows.
            let finished = std::mem::take(&mut pending.name);
            stack.pop();
            let parent = stack.last().map_or(root, |pending| &pending.dir);
            ignore_missing(parent.remove_dir(&finished))?;
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::ffi::{CStr, CString, OsString};
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::Path;

    use super::{Dir, EntryKind, cannot_rename_new, symlink_refused};
    use shared_kernel_domain::error::{HachiError, Result};

    fn c_string(bytes: &[u8]) -> io::Result<CString> {
        CString::new(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))
    }

    /// `openat(dir, name, flags | O_CLOEXEC, mode)`, retried when interrupted; `mode` only
    /// matters with `O_CREAT`.
    fn open_at(
        dir: RawFd,
        name: &CStr,
        flags: libc::c_int,
        mode: libc::c_uint,
    ) -> io::Result<OwnedFd> {
        loop {
            // SAFETY: `dir` is an open descriptor or `AT_FDCWD`, and `name` is NUL-terminated.
            let fd = unsafe { libc::openat(dir, name.as_ptr(), flags | libc::O_CLOEXEC, mode) };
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
            // `st_mode` is wider than `mode_t` on some targets (32-bit Android).
            return Ok(Some(match stat.st_mode as libc::mode_t & libc::S_IFMT {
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

    /// The permission bits of the open descriptor `fd`.
    fn mode_of(fd: RawFd) -> io::Result<libc::mode_t> {
        // SAFETY: `stat` is plain data that `fstat` fills in.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is an open descriptor and `stat` a valid out-pointer.
        if unsafe { libc::fstat(fd, &mut stat) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // `st_mode` is wider than `mode_t` on some targets (32-bit Android).
        Ok(stat.st_mode as libc::mode_t & 0o7777)
    }

    pub(super) fn open(path: &Path) -> Result<Dir> {
        let io_err = |err| HachiError::io(path, err);
        let directory = libc::O_RDONLY | libc::O_DIRECTORY;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            // The file system root, or a path ending in `..`: no last component to check.
            let c_path = c_string(path.as_os_str().as_bytes()).map_err(io_err)?;
            let fd = open_at(libc::AT_FDCWD, &c_path, directory, 0).map_err(io_err)?;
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
        let parent_fd = open_at(libc::AT_FDCWD, &c_parent, directory, 0).map_err(io_err)?;
        let c_name = c_string(name.as_bytes()).map_err(io_err)?;
        let fd = match open_at(
            parent_fd.as_raw_fd(),
            &c_name,
            directory | libc::O_NOFOLLOW,
            0,
        ) {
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

    pub(super) fn read_link(dir: &Dir, name: &str) -> Result<OsString> {
        let link = c_name(dir, name)?;
        let mut bytes = vec![0u8; 256];
        loop {
            // SAFETY: the parent is open, the name is NUL-terminated and the buffer is writable.
            let n = unsafe {
                libc::readlinkat(
                    dir.fd.as_raw_fd(),
                    link.as_ptr(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                )
            };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(HachiError::io(dir.path.join(name), err));
            }
            if (n as usize) < bytes.len() {
                bytes.truncate(n as usize);
                return Ok(OsString::from_vec(bytes));
            }
            // A full buffer may contain only a prefix of the target.
            bytes.resize(bytes.len() * 2, 0);
        }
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
            match open_at(dir.fd.as_raw_fd(), &c_name, flags, 0) {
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
            match open_at(dir.fd.as_raw_fd(), &c_name, flags, 0) {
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

    pub(super) fn for_each_entry(
        dir: &Dir,
        visit: &mut dyn FnMut(OsString) -> Result<()>,
    ) -> Result<()> {
        list(dir.fd.as_raw_fd(), &dir.path, visit)
    }

    /// Hand every entry name of the open directory `fd` (shown as `shown`) to `visit` as it is
    /// read.
    fn list(fd: RawFd, shown: &Path, visit: &mut dyn FnMut(OsString) -> Result<()>) -> Result<()> {
        let io_err = |err| HachiError::io(shown, err);
        // A new descriptor of the same directory, so no two listings share a read position.
        let fresh = open_at(fd, c".", libc::O_RDONLY | libc::O_DIRECTORY, 0).map_err(io_err)?;
        // SAFETY: `fresh` is an open directory descriptor; on success the stream owns it.
        let stream = unsafe { libc::fdopendir(fresh.as_raw_fd()) };
        if stream.is_null() {
            return Err(io_err(io::Error::last_os_error()));
        }
        // The stream now owns the descriptor and closes it.
        let _ = fresh.into_raw_fd();
        let stream = Stream(stream);

        loop {
            clear_errno();
            // SAFETY: `stream.0` is an open directory stream.
            let entry = unsafe { libc::readdir(stream.0) };
            if entry.is_null() {
                // `NULL` is the end of the directory, or an error when `errno` was set.
                let err = io::Error::last_os_error();
                return match err.raw_os_error() {
                    None | Some(0) => Ok(()),
                    Some(_) => Err(io_err(err)),
                };
            }
            // SAFETY: `entry` points to an entry that stays valid until the next `readdir` call
            // on this stream, and its name is NUL-terminated.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
            if name != b"." && name != b".." {
                visit(OsString::from_vec(name.to_vec()))?;
            }
        }
    }

    /// Whether anyone may write to the open file or directory `fd`: a write permission bit, or
    /// an ACL entry that allows a write.
    pub(super) fn fd_is_writable(fd: RawFd) -> io::Result<bool> {
        Ok(mode_of(fd)? & 0o222 != 0 || crate::acl::grants_write(fd)?)
    }

    pub(super) fn dir_is_writable(dir: &Dir) -> Result<bool> {
        fd_is_writable(dir.fd.as_raw_fd()).map_err(|e| HachiError::io(&dir.path, e))
    }

    /// Clear the write permission bits of the open file or directory `fd` (shown as `shown`)
    /// and remove an ACL that allows a write; return whether nobody may write to it now.
    fn make_fd_read_only(fd: RawFd, shown: &Path) -> Result<bool> {
        let io_err = |err| HachiError::io(shown, err);
        let mode = mode_of(fd).map_err(io_err)?;
        // SAFETY: `fd` is an open descriptor, opened without following a symlink.
        if mode & 0o222 != 0 && unsafe { libc::fchmod(fd, mode & !0o222) } != 0 {
            return Err(io_err(io::Error::last_os_error()));
        }
        if crate::acl::grants_write(fd).map_err(io_err)? {
            crate::acl::clear(fd).map_err(io_err)?;
        }
        Ok(!fd_is_writable(fd).map_err(io_err)?)
    }

    pub(super) fn make_read_only(dir: &Dir) -> Result<bool> {
        make_fd_read_only(dir.fd.as_raw_fd(), &dir.path)
    }

    pub(super) fn make_file_read_only(dir: &Dir, name: &str) -> Result<bool> {
        let path = dir.path.join(name);
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY;
        let file = match open_at(dir.fd.as_raw_fd(), &c_name(dir, name)?, flags, 0) {
            Ok(fd) => File::from(fd),
            Err(err) if matches!(err.raw_os_error(), Some(libc::ELOOP | libc::EMLINK)) => {
                return Err(symlink_refused(&path));
            }
            Err(err) => return Err(HachiError::io(&path, err)),
        };
        if !file
            .metadata()
            .map_err(|e| HachiError::io(&path, e))?
            .is_file()
        {
            return Err(HachiError::io(
                &path,
                io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"),
            ));
        }
        let links = super::link_count(&file).map_err(|e| HachiError::io(&path, e))?;
        if links > 1 {
            return Err(super::other_names_refused(&path, links));
        }
        make_fd_read_only(file.as_raw_fd(), &path)
    }

    pub(super) fn make_writable(dir: &Dir) -> Result<()> {
        let fd = dir.fd.as_raw_fd();
        let mode = mode_of(fd).map_err(|e| HachiError::io(&dir.path, e))?;
        // SAFETY: `fd` is a directory descriptor opened without following a symlink.
        if mode & 0o700 != 0o700 && unsafe { libc::fchmod(fd, mode | 0o700) } != 0 {
            return Err(HachiError::io(&dir.path, io::Error::last_os_error()));
        }
        Ok(())
    }

    pub(super) fn create_dir(dir: &Dir, name: &str, private: bool) -> Result<Dir> {
        let path = dir.path.join(name);
        let c_name = c_name(dir, name)?;
        let mode: libc::mode_t = if private { 0o700 } else { 0o777 };
        // SAFETY: `dir.fd` is an open directory descriptor and `c_name` is NUL-terminated.
        if unsafe { libc::mkdirat(dir.fd.as_raw_fd(), c_name.as_ptr(), mode) } != 0 {
            return Err(HachiError::io(&path, io::Error::last_os_error()));
        }
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        match open_at(dir.fd.as_raw_fd(), &c_name, flags, 0) {
            Ok(fd) => Ok(Dir { path, fd }),
            Err(err) => {
                // The directory just made is not left behind (`rmdir` removes nothing but an
                // empty directory), so a caller that cleans up only what it got never misses it.
                let _ = unlink_at(dir.fd.as_raw_fd(), &c_name, libc::AT_REMOVEDIR);
                Err(HachiError::io(&path, err))
            }
        }
    }

    pub(super) fn create_file(dir: &Dir, name: &str, private: bool) -> Result<File> {
        create_file_with_mode(dir, name, if private { 0o600 } else { 0o666 })
    }

    pub(super) fn create_file_with_mode(dir: &Dir, name: &str, mode: u32) -> Result<File> {
        let c_name = c_name(dir, name)?;
        let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_NOCTTY;
        open_at(dir.fd.as_raw_fd(), &c_name, flags, mode)
            .map(File::from)
            .map_err(|e| HachiError::io(dir.path.join(name), e))
    }

    pub(super) fn hard_link(dir: &Dir, from: &str, to: &str) -> Result<()> {
        let (source, link) = (c_name(dir, from)?, c_name(dir, to)?);
        let fd = dir.fd.as_raw_fd();
        // SAFETY: the directory descriptor is open and both names are NUL-terminated.
        if unsafe { libc::linkat(fd, source.as_ptr(), fd, link.as_ptr(), 0) } == 0 {
            Ok(())
        } else {
            Err(HachiError::io(
                dir.path.join(to),
                io::Error::last_os_error(),
            ))
        }
    }

    /// `renameat(from_dir, from, to_dir, to)`, which replaces a file at `to` and never follows a
    /// symlink at either name.
    fn rename_at(from_dir: RawFd, from: &CStr, to_dir: RawFd, to: &CStr) -> io::Result<()> {
        // SAFETY: both descriptors are open directories and both names are NUL-terminated.
        if unsafe { libc::renameat(from_dir, from.as_ptr(), to_dir, to.as_ptr()) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub(super) fn rename(from_dir: &Dir, from: &str, to_dir: &Dir, to: &str) -> Result<()> {
        let (c_from, c_to) = (c_name(from_dir, from)?, c_name(to_dir, to)?);
        rename_at(
            from_dir.fd.as_raw_fd(),
            &c_from,
            to_dir.fd.as_raw_fd(),
            &c_to,
        )
        .map_err(|e| HachiError::io(to_dir.path.join(to), e))
    }

    pub(super) fn rename_new(from_dir: &Dir, from: &str, to_dir: &Dir, to: &str) -> Result<()> {
        let (c_from, c_to) = (c_name(from_dir, from)?, c_name(to_dir, to)?);
        let (from_fd, to_fd) = (from_dir.fd.as_raw_fd(), to_dir.fd.as_raw_fd());
        let dest = to_dir.path.join(to);
        match rename_native(from_fd, &c_from, to_fd, &c_to) {
            Ok(()) => Ok(()),
            // No atomic no-replace rename here. A hard link followed by an unlink, or a look
            // followed by a plain rename, could unlink or replace an entry another process
            // creates in between, so nothing is renamed and the caller fails safely.
            Err(err) if lacks_native_rename(&err) => Err(cannot_rename_new(&dest)),
            Err(err) => Err(HachiError::io(dest, err)),
        }
    }

    /// Whether a native no-replace rename failed because this system or file system lacks it:
    /// no such system call (`ENOSYS`, or `EPERM` from a system call filter that does not know
    /// it), no such flag (`EINVAL`), or a file system without the operation (`ENOTSUP`,
    /// `EOPNOTSUPP`). An existing destination is `EEXIST` instead.
    fn lacks_native_rename(err: &io::Error) -> bool {
        err.raw_os_error().is_some_and(|code| {
            [
                libc::ENOSYS,
                libc::EPERM,
                libc::EINVAL,
                libc::ENOTSUP,
                libc::EOPNOTSUPP,
            ]
            .contains(&code)
        })
    }

    /// Rename `from` of `from_dir` to `to` of `to_dir` in one system call that refuses an
    /// existing `to` (`EEXIST`): `renameatx_np` with `RENAME_EXCL`.
    #[cfg(target_vendor = "apple")]
    fn rename_native(from_dir: RawFd, from: &CStr, to_dir: RawFd, to: &CStr) -> io::Result<()> {
        // SAFETY: both descriptors are open directories and both names are NUL-terminated.
        let renamed = unsafe {
            libc::renameatx_np(
                from_dir,
                from.as_ptr(),
                to_dir,
                to.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        if renamed == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// [`rename_native`] on Linux: the `renameat2` system call with `RENAME_NOREPLACE`, made
    /// directly, so it needs no particular C library version (a kernel older than 3.15 answers
    /// `ENOSYS`).
    #[cfg(all(
        target_os = "linux",
        any(target_env = "gnu", target_env = "musl", target_env = "ohos")
    ))]
    fn rename_native(from_dir: RawFd, from: &CStr, to_dir: RawFd, to: &CStr) -> io::Result<()> {
        // SAFETY: both descriptors are open directories, both names are NUL-terminated, and
        // `renameat2` takes exactly these five arguments.
        let renamed = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                from_dir,
                from.as_ptr(),
                to_dir,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if renamed == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// [`rename_native`] on Android: bionic's `renameat2` with `RENAME_NOREPLACE`, looked up when
    /// first needed. Bionic has it from API level 30 on, and only from then on does every app
    /// sandbox's system call filter allow the call (Android 8.0 ends a process that makes it), so
    /// it is never made as a raw system call: without the function this answers `ENOSYS`.
    #[cfg(target_os = "android")]
    fn rename_native(from_dir: RawFd, from: &CStr, to_dir: RawFd, to: &CStr) -> io::Result<()> {
        type RenameAt2 = unsafe extern "C" fn(
            libc::c_int,
            *const libc::c_char,
            libc::c_int,
            *const libc::c_char,
            libc::c_uint,
        ) -> libc::c_int;
        static RENAMEAT2: std::sync::OnceLock<Option<RenameAt2>> = std::sync::OnceLock::new();
        let renameat2 = RENAMEAT2.get_or_init(|| {
            // SAFETY: looks up a symbol by its NUL-terminated name in the loaded libraries.
            let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"renameat2".as_ptr()) };
            // SAFETY: a non-null `renameat2` from bionic is a function of exactly this type.
            (!symbol.is_null())
                .then(|| unsafe { std::mem::transmute::<*mut libc::c_void, RenameAt2>(symbol) })
        });
        let Some(renameat2) = renameat2 else {
            return Err(io::Error::from_raw_os_error(libc::ENOSYS));
        };
        // SAFETY: both descriptors are open directories and both names are NUL-terminated.
        let renamed = unsafe {
            renameat2(
                from_dir,
                from.as_ptr(),
                to_dir,
                to.as_ptr(),
                libc::RENAME_NOREPLACE as libc::c_uint,
            )
        };
        if renamed == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// [`rename_native`] where no such call is known: always `ENOSYS`.
    #[cfg(not(any(
        target_vendor = "apple",
        all(
            target_os = "linux",
            any(target_env = "gnu", target_env = "musl", target_env = "ohos")
        ),
        target_os = "android"
    )))]
    fn rename_native(_: RawFd, _: &CStr, _: RawFd, _: &CStr) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::ENOSYS))
    }

    /// `unlinkat(dir, name, flags)`.
    fn unlink_at(dir: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<()> {
        // SAFETY: `dir` is an open directory descriptor and `name` is NUL-terminated.
        if unsafe { libc::unlinkat(dir, name.as_ptr(), flags) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub(super) fn remove_file(dir: &Dir, name: &str) -> Result<()> {
        unlink_at(dir.fd.as_raw_fd(), &c_name(dir, name)?, 0)
            .map_err(|e| HachiError::io(dir.path.join(name), e))
    }

    pub(super) fn remove_dir(dir: &Dir, name: &str) -> Result<()> {
        unlink_at(dir.fd.as_raw_fd(), &c_name(dir, name)?, libc::AT_REMOVEDIR)
            .map_err(|e| HachiError::io(dir.path.join(name), e))
    }

    pub(super) fn is_same_dir(first: &Dir, second: &Dir) -> Result<bool> {
        let stat_of = |dir: &Dir| -> Result<libc::stat> {
            // SAFETY: `stat` is plain data that `fstat` fills in; `dir.fd` is open.
            let mut stat: libc::stat = unsafe { std::mem::zeroed() };
            // SAFETY: `dir.fd` is an open directory descriptor and `stat` is a valid out-pointer.
            if unsafe { libc::fstat(dir.fd.as_raw_fd(), &mut stat) } != 0 {
                return Err(HachiError::io(&dir.path, io::Error::last_os_error()));
            }
            Ok(stat)
        };
        let first_stat = stat_of(first)?;
        let second_stat = stat_of(second)?;
        Ok((first_stat.st_dev, first_stat.st_ino) == (second_stat.st_dev, second_stat.st_ino))
    }

    pub(super) fn identity(dir: &Dir) -> Result<super::EntryIdentity> {
        // SAFETY: `stat` is plain data that `fstat` fills in; `dir.fd` is open.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `dir.fd` is an open directory descriptor and `stat` is a valid out-pointer.
        if unsafe { libc::fstat(dir.fd.as_raw_fd(), &mut stat) } != 0 {
            return Err(HachiError::io(&dir.path, io::Error::last_os_error()));
        }
        #[allow(clippy::unnecessary_cast)]
        Ok(super::EntryIdentity::new(
            stat.st_dev as u64,
            stat.st_ino as u64,
        ))
    }

    pub(super) fn file_identity_at(dir: &Dir, name: &str) -> Result<Option<super::EntryIdentity>> {
        let path = dir.path.join(name);
        let c_name = c_name(dir, name)?;
        // SAFETY: `stat` is plain data that `fstatat` fills in.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `dir.fd` is an open directory descriptor, `c_name` is NUL-terminated and
        // `stat` is a valid out-pointer.
        if unsafe {
            libc::fstatat(
                dir.fd.as_raw_fd(),
                c_name.as_ptr(),
                &mut stat,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            let err = io::Error::last_os_error();
            return match err.raw_os_error() {
                Some(libc::ENOENT | libc::ENOTDIR) => Ok(None),
                _ => Err(HachiError::io(&path, err)),
            };
        }
        // `st_mode` is wider than `mode_t` on some targets (32-bit Android).
        match stat.st_mode as libc::mode_t & libc::S_IFMT {
            libc::S_IFREG =>
            {
                #[allow(clippy::unnecessary_cast)]
                Ok(Some(super::EntryIdentity::new(
                    stat.st_dev as u64,
                    stat.st_ino as u64,
                )))
            }
            libc::S_IFLNK => Err(symlink_refused(&path)),
            _ => Ok(None),
        }
    }

    pub(super) fn lock_handle(dir: &Dir) -> Result<File> {
        let io_err = |e| HachiError::io(&dir.path, e);
        // A new open of the directory, so the lock belongs to this file alone.
        let file = open_at(
            dir.fd.as_raw_fd(),
            c".",
            libc::O_RDONLY | libc::O_DIRECTORY,
            0,
        )
        .map(File::from)
        .map_err(io_err)?;
        Ok(file)
    }

    pub(super) fn remove_tree(path: &Path) -> Result<()> {
        let io_err = |err| HachiError::io(path, err);
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io_err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "refusing to remove a file system root or a path ending in '..'",
            )));
        };
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        let c_parent = c_string(parent.as_os_str().as_bytes()).map_err(io_err)?;
        let parent_fd = match open_at(
            libc::AT_FDCWD,
            &c_parent,
            libc::O_RDONLY | libc::O_DIRECTORY,
            0,
        ) {
            Ok(fd) => fd,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(io_err(err)),
        };
        let c_name = c_string(name.as_bytes()).map_err(io_err)?;
        remove_entry(parent_fd.as_raw_fd(), c_name, path)
    }

    /// [`Dir::remove_tree`]: the entry `name` of `dir`, removed relative to `dir`'s own
    /// descriptor, so no path above it is resolved.
    pub(super) fn remove_tree_below(dir: &Dir, name: &str) -> Result<()> {
        remove_entry(dir.fd.as_raw_fd(), c_name(dir, name)?, &dir.path.join(name))
    }

    struct PendingDir {
        fd: OwnedFd,
        children: std::vec::IntoIter<OsString>,
        name: CString,
        attempt: usize,
    }

    /// Empty each directory before unlinking it. Only the active chain holds descriptors.
    /// Exhausting the descriptor limit returns an I/O error, without reopening a renamed path
    /// or consuming one native stack frame per component. The diagnostic path is shared.
    fn remove_entry(root: RawFd, mut name: CString, shown: &Path) -> Result<()> {
        let mut ancestors = Vec::<PendingDir>::new();
        let mut shown = shown.to_owned();
        let mut emptied = None;
        loop {
            let parent = ancestors.last().map_or(root, |dir| dir.fd.as_raw_fd());
            let mut dir = match remove_or_descend(parent, name, &shown, emptied)? {
                Some(dir) => dir,
                None => {
                    let Some(dir) = ancestors.pop() else {
                        return Ok(());
                    };
                    shown.pop();
                    dir
                }
            };
            if let Some(child) = dir.children.next() {
                name = c_string(child.as_bytes()).map_err(|e| HachiError::io(&shown, e))?;
                shown.push(child);
                ancestors.push(dir);
                emptied = None;
            } else {
                name = dir.name;
                emptied = Some((dir.attempt, dir.fd));
            }
        }
    }

    /// Either finish this entry or return a directory to empty. On resumption its unlink
    /// belongs to the same attempt as the open, with the descriptor still held.
    fn remove_or_descend(
        parent: RawFd,
        name: CString,
        shown: &Path,
        mut emptied: Option<(usize, OwnedFd)>,
    ) -> Result<Option<PendingDir>> {
        let io_err = |err| HachiError::io(shown, err);
        let mut last_err = None;
        let first = emptied.as_ref().map_or(0, |(attempt, _)| *attempt);
        for attempt in first..OPEN_ATTEMPTS {
            let removed = if let Some((_, _fd)) = emptied.take() {
                unlink_at(parent, &name, libc::AT_REMOVEDIR)
            } else {
                match kind_at(parent, &name).map_err(io_err)? {
                    None => return Ok(None),
                    Some(EntryKind::Dir) => {
                        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW;
                        match open_at(parent, &name, flags, 0) {
                            Ok(fd) => {
                                let children = removal_entries(&fd, shown)?;
                                return Ok(Some(PendingDir {
                                    fd,
                                    children,
                                    name,
                                    attempt,
                                }));
                            }
                            // No longer a directory: look again.
                            Err(err) if met_another_entry(&err) => Err(err),
                            Err(err) => return Err(io_err(err)),
                        }
                    }
                    // Unlink files, symlinks and special files without changing their permissions.
                    Some(_) => unlink_at(parent, &name, 0),
                }
            };
            match removed {
                Ok(()) => return Ok(None),
                Err(err) if err.raw_os_error() == Some(libc::ENOENT) => return Ok(None),
                // The entry changed meanwhile (a directory where a file was, or entries added to
                // the directory just emptied): look again.
                Err(err)
                    if matches!(
                        err.raw_os_error(),
                        Some(
                            libc::EISDIR
                                | libc::EPERM
                                | libc::ENOTEMPTY
                                | libc::EEXIST
                                | libc::ENOTDIR
                                | libc::ELOOP
                                | libc::EMLINK
                        )
                    ) =>
                {
                    last_err = Some(err);
                }
                Err(err) => return Err(io_err(err)),
            }
        }
        Err(last_err.map_or_else(|| kept_changing(shown), io_err))
    }

    /// List the open directory for removal, first adding owner write/search permission
    /// through the descriptor itself when needed.
    fn removal_entries(dir: &OwnedFd, shown: &Path) -> Result<std::vec::IntoIter<OsString>> {
        let io_err = |err| HachiError::io(shown, err);
        let mode = mode_of(dir.as_raw_fd()).map_err(io_err)?;
        if mode & 0o300 != 0o300 {
            // SAFETY: `dir` is a directory descriptor opened without following a symlink.
            if unsafe { libc::fchmod(dir.as_raw_fd(), mode | 0o300) } != 0 {
                return Err(io_err(io::Error::last_os_error()));
            }
        }
        // Listed in full first: removing entries while reading the stream is unspecified.
        let mut names = Vec::new();
        list(dir.as_raw_fd(), shown, &mut |name| {
            names.push(name);
            Ok(())
        })?;
        Ok(names.into_iter())
    }

    #[test]
    fn removal_retries_keep_their_budget_across_directory_visits() {
        let base = super::tests::scratch("removal-retries");
        let root = Dir::open(&base).expect("open");
        let busy = root.create_dir("busy", false).expect("mkdir");
        let parent = root.fd.as_raw_fd();
        let mut result = remove_or_descend(parent, c"busy".to_owned(), busy.path(), None);
        for attempt in 0..OPEN_ATTEMPTS {
            let visit = result.expect("visit").expect("opened directory");
            assert_eq!(visit.attempt, attempt);
            // A child appears after every listing and before the directory unlink.
            for child in visit.children {
                busy.remove_file(child.to_str().expect("UTF-8"))
                    .expect("remove child");
            }
            busy.create_file("late", false).expect("add child");
            result = remove_or_descend(
                parent,
                visit.name,
                busy.path(),
                Some((visit.attempt, visit.fd)),
            );
        }
        assert!(matches!(result, Err(HachiError::Io { source, .. })
            if matches!(source.raw_os_error(), Some(libc::ENOTEMPTY | libc::EEXIST))));
        drop(busy);
        drop(root);
        remove_tree(&base).expect("cleanup");
    }

    /// An open directory stream, closed (with its descriptor) when dropped.
    struct Stream(*mut libc::DIR);

    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: the stream is open and is closed exactly once, here.
            unsafe { libc::closedir(self.0) };
        }
    }

    // `readdir` returns `NULL` both at the end of a directory and on an error, which only `errno`
    // tells apart: it is cleared before every call. Each supported Unix target names where its C
    // library keeps `errno`; a target without one fails to build instead of reading an error as
    // the end of the directory.

    #[cfg(any(target_vendor = "apple", target_os = "freebsd"))]
    fn clear_errno() {
        // SAFETY: `__error` returns this thread's `errno`, valid for the thread's lifetime.
        unsafe { *libc::__error() = 0 };
    }

    #[cfg(all(
        not(target_env = "newlib"),
        any(
            target_os = "linux",
            target_os = "l4re",
            target_os = "emscripten",
            target_os = "hurd",
            target_os = "redox",
            target_os = "dragonfly",
            target_os = "fuchsia"
        )
    ))]
    fn clear_errno() {
        // SAFETY: `__errno_location` returns this thread's `errno`, valid for its lifetime.
        unsafe { *libc::__errno_location() = 0 };
    }

    #[cfg(any(
        target_env = "newlib",
        target_os = "android",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "cygwin",
        target_os = "nuttx"
    ))]
    fn clear_errno() {
        // SAFETY: `__errno` returns this thread's `errno`, valid for the thread's lifetime.
        unsafe { *libc::__errno() = 0 };
    }

    #[cfg(any(target_os = "solaris", target_os = "illumos"))]
    fn clear_errno() {
        // SAFETY: `___errno` returns this thread's `errno`, valid for the thread's lifetime.
        unsafe { *libc::___errno() = 0 };
    }

    #[cfg(target_os = "haiku")]
    fn clear_errno() {
        // SAFETY: `_errnop` returns this thread's `errno`, valid for the thread's lifetime.
        unsafe { *libc::_errnop() = 0 };
    }

    #[cfg(target_os = "aix")]
    fn clear_errno() {
        // SAFETY: `_Errno` returns this thread's `errno`, valid for the thread's lifetime.
        unsafe { *libc::_Errno() = 0 };
    }

    #[cfg(target_os = "nto")]
    fn clear_errno() {
        // SAFETY: `__get_errno_ptr` returns this thread's `errno`, valid for its lifetime.
        unsafe { *libc::__get_errno_ptr() = 0 };
    }

    #[cfg(target_os = "vxworks")]
    fn clear_errno() {
        // SAFETY: `errnoSet` sets this task's `errno`.
        unsafe { libc::errnoSet(0) };
    }

    #[cfg(not(any(
        target_vendor = "apple",
        target_os = "freebsd",
        all(
            not(target_env = "newlib"),
            any(
                target_os = "linux",
                target_os = "l4re",
                target_os = "emscripten",
                target_os = "hurd",
                target_os = "redox",
                target_os = "dragonfly",
                target_os = "fuchsia"
            )
        ),
        target_env = "newlib",
        target_os = "android",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "cygwin",
        target_os = "nuttx",
        target_os = "solaris",
        target_os = "illumos",
        target_os = "haiku",
        target_os = "aix",
        target_os = "nto",
        target_os = "vxworks"
    )))]
    compile_error!(
        "this Unix target has no known `errno` location, so a failed directory read could not be told from the end of the directory: add its C library's `errno` accessor to `clear_errno` in src/dir.rs"
    );
}

#[cfg(any(windows, test))]
const FILE_ATTRIBUTE_READONLY: u32 = 0x0000_0001;
#[cfg(any(windows, test))]
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

#[cfg(any(windows, test))]
fn next_read_only_attributes(current: u32, read_only: bool) -> u32 {
    if read_only {
        (current & !FILE_ATTRIBUTE_NORMAL) | FILE_ATTRIBUTE_READONLY
    } else {
        let cleared = current & !FILE_ATTRIBUTE_READONLY;
        if cleared == 0 {
            FILE_ATTRIBUTE_NORMAL
        } else {
            cleared
        }
    }
}

/// Extract the substitute name from a Windows REPARSE_DATA_BUFFER. Offsets and lengths
/// are in bytes relative to PathBuffer, which follows an extra flags field for symlinks.
#[cfg(any(windows, test))]
fn reparse_target(data: &[u16]) -> Option<&[u16]> {
    let &[tag_lo, tag_hi, _, _, offset, len, ..] = data else {
        return None;
    };
    let header = match u32::from(tag_lo) | (u32::from(tag_hi) << 16) {
        0xa000_000c => 10, // IO_REPARSE_TAG_SYMLINK
        0xa000_0003 => 8,  // IO_REPARSE_TAG_MOUNT_POINT
        _ => return None,
    };
    if (offset | len) & 1 != 0 || len == 0 {
        return None;
    }
    let start = header + usize::from(offset / 2);
    data.get(start..start + usize::from(len / 2))
}

/// Windows: directory handles, and children opened, created, renamed and removed relative to
/// them with `NtCreateFile` and `SetFileInformationByHandle`. A reparse point (symlink, junction
/// or any other) is opened itself, never followed.
#[cfg(windows)]
mod imp {
    use std::ffi::{OsString, c_void};
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::mem::offset_of;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr::{self, null, null_mut};
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::{
        Dir, EntryKind, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, next_read_only_attributes,
        symlink_refused,
    };
    use shared_kernel_domain::error::{HachiError, Result};

    type Handle = *mut c_void;

    const FILE_LIST_DIRECTORY: u32 = 0x0000_0001;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const FILE_WRITE_ATTRIBUTES: u32 = 0x0000_0100;
    const DELETE: u32 = 0x0001_0000;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const WRITE_OWNER: u32 = 0x0008_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const GENERIC_EXECUTE: u32 = 0x2000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
    const FILE_GENERIC_READ: u32 = 0x0012_0089;
    const FILE_GENERIC_WRITE: u32 = 0x0012_0116;
    const FILE_GENERIC_EXECUTE: u32 = 0x0012_00A0;
    /// Every right that changes a file or directory or what it holds: writing or appending data
    /// (on a directory: adding a file or a subdirectory), writing extended attributes, deleting
    /// an entry inside, writing attributes (the read-only attribute among them), deleting or
    /// renaming it, and changing its DACL or owner.
    const WRITE_RIGHTS: u32 = 0x0000_0002
        | 0x0000_0004
        | 0x0000_0010
        | 0x0000_0040
        | FILE_WRITE_ATTRIBUTES
        | DELETE
        | WRITE_DAC
        | WRITE_OWNER;

    const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0000_0007;
    const FILE_OPEN: u32 = 1;
    const FILE_CREATE: u32 = 2;
    const FILE_DIRECTORY_FILE: u32 = 0x0000_0001;
    const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x0000_0020;
    const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
    const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
    const OBJ_DONT_REPARSE: u32 = 0x0000_1000;

    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

    const STATUS_INVALID_PARAMETER: i32 = 0xC000_000D_u32 as i32;

    // `FILE_INFO_BY_HANDLE_CLASS` values.
    const FILE_BASIC_INFO: i32 = 0;
    const FILE_RENAME_INFO: i32 = 3;
    const FILE_DISPOSITION_INFO: i32 = 4;
    const FILE_FULL_DIRECTORY_INFO: i32 = 14;
    const FILE_FULL_DIRECTORY_RESTART_INFO: i32 = 15;
    const FILE_DISPOSITION_INFO_EX: i32 = 21;
    const FILE_RENAME_INFO_EX: i32 = 22;
    const FILE_RENAME_FLAG_REPLACE_IF_EXISTS: u32 = 0x1;
    const FILE_RENAME_FLAG_POSIX_SEMANTICS: u32 = 0x2;
    const FILE_DISPOSITION_FLAG_DELETE: u32 = 0x1;
    const FILE_DISPOSITION_FLAG_POSIX_SEMANTICS: u32 = 0x2;
    const FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE: u32 = 0x10;

    // `FILE_FULL_DIR_INFO` field offsets.
    const DIR_INFO_FILE_NAME_LENGTH: usize = 60;
    const DIR_INFO_FILE_NAME: usize = 68;

    const ERROR_INVALID_FUNCTION: i32 = 1;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_PATH_NOT_FOUND: i32 = 3;
    const ERROR_NO_MORE_FILES: i32 = 18;
    const ERROR_NOT_SUPPORTED: i32 = 50;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    const ERROR_DIRECTORY: i32 = 267;

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER: i32 = 1;
    const ACL_REVISION: u32 = 2;
    const SECURITY_DESCRIPTOR_REVISION: u32 = 1;
    const OBJECT_INHERIT_ACE: u32 = 0x1;
    const CONTAINER_INHERIT_ACE: u32 = 0x2;
    /// `AceFlags` of an entry that only children inherit, and of one inherited from the parent.
    const INHERIT_ONLY_ACE: u8 = 0x08;
    const INHERITED_ACE: u8 = 0x10;
    const SE_DACL_PROTECTED: u16 = 0x1000;
    const SE_FILE_OBJECT: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;

    #[repr(C)]
    struct BasicInfo {
        creation_time: i64,
        last_access_time: i64,
        last_write_time: i64,
        change_time: i64,
        file_attributes: u32,
    }
    const _: () = assert!(size_of::<BasicInfo>() == 40);

    #[repr(C)]
    struct UnicodeString {
        length: u16,
        maximum_length: u16,
        buffer: *mut u16,
    }

    #[repr(C)]
    struct ObjectAttributes {
        length: u32,
        root_directory: Handle,
        object_name: *const UnicodeString,
        attributes: u32,
        security_descriptor: *const c_void,
        security_quality_of_service: *const c_void,
    }

    #[repr(C)]
    struct IoStatusBlock {
        status: *mut c_void,
        information: usize,
    }

    /// `FILE_RENAME_INFO` and `FILE_LINK_INFORMATION` share this layout.
    #[repr(C)]
    struct RenameInfo {
        flags: u32,
        root_directory: Handle,
        file_name_length: u32,
        file_name: [u16; 1],
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtCreateFile(
            handle: *mut Handle,
            access: u32,
            attributes: *const ObjectAttributes,
            io_status: *mut IoStatusBlock,
            allocation_size: *const i64,
            file_attributes: u32,
            share_access: u32,
            disposition: u32,
            options: u32,
            ea_buffer: *const c_void,
            ea_length: u32,
        ) -> i32;
        fn NtSetInformationFile(
            handle: Handle,
            io_status: *mut IoStatusBlock,
            info: *const c_void,
            size: u32,
            class: i32,
        ) -> i32;
        fn RtlNtStatusToDosError(status: i32) -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DeviceIoControl(
            file: Handle,
            code: u32,
            input: *const c_void,
            input_size: u32,
            output: *mut c_void,
            output_size: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn GetFileInformationByHandle(file: Handle, info: *mut u32) -> i32;
        fn GetFileInformationByHandleEx(
            file: Handle,
            class: i32,
            info: *mut c_void,
            size: u32,
        ) -> i32;
        fn SetFileInformationByHandle(
            file: Handle,
            class: i32,
            info: *const c_void,
            size: u32,
        ) -> i32;
        fn GetCurrentProcess() -> Handle;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn GetTokenInformation(
            token: Handle,
            class: i32,
            info: *mut c_void,
            size: u32,
            returned: *mut u32,
        ) -> i32;
        fn GetLengthSid(sid: *mut c_void) -> u32;
        fn InitializeAcl(acl: *mut c_void, size: u32, revision: u32) -> i32;
        fn AddAccessAllowedAceEx(
            acl: *mut c_void,
            revision: u32,
            flags: u32,
            mask: u32,
            sid: *mut c_void,
        ) -> i32;
        fn InitializeSecurityDescriptor(descriptor: *mut c_void, revision: u32) -> i32;
        fn SetSecurityDescriptorDacl(
            descriptor: *mut c_void,
            present: i32,
            dacl: *mut c_void,
            defaulted: i32,
        ) -> i32;
        fn SetSecurityDescriptorControl(descriptor: *mut c_void, mask: u16, bits: u16) -> i32;
        fn GetSecurityInfo(
            handle: Handle,
            object_type: u32,
            security_info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut c_void,
            sacl: *mut *mut c_void,
            descriptor: *mut *mut c_void,
        ) -> u32;
        fn SetKernelObjectSecurity(
            handle: Handle,
            security_info: u32,
            descriptor: *mut c_void,
        ) -> i32;
    }

    /// The object attribute flags of every open; `OBJ_DONT_REPARSE` is dropped on Windows
    /// releases that predate it (`FILE_OPEN_REPARSE_POINT` alone still never follows a link).
    static OBJECT_FLAGS: AtomicU32 = AtomicU32::new(OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE);

    /// `NtCreateFile` of `name` relative to the open directory `parent`: an empty `name` opens
    /// `parent` itself anew. A reparse point is opened itself, never followed, and every handle
    /// is synchronous.
    fn nt_open(
        parent: &File,
        name: &str,
        access: u32,
        disposition: u32,
        options: u32,
        attributes: u32,
        security: *const c_void,
    ) -> io::Result<File> {
        let mut wide: Vec<u16> = name.encode_utf16().collect();
        let bytes = u16::try_from(wide.len() * 2)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "file name too long"))?;
        let object_name = UnicodeString {
            length: bytes,
            maximum_length: bytes,
            buffer: wide.as_mut_ptr(),
        };
        loop {
            let flags = OBJECT_FLAGS.load(Ordering::Relaxed);
            let object = ObjectAttributes {
                length: size_of::<ObjectAttributes>() as u32,
                root_directory: parent.as_raw_handle(),
                object_name: &object_name,
                attributes: flags,
                security_descriptor: security,
                security_quality_of_service: null(),
            };
            let mut handle: Handle = null_mut();
            let mut io_status = IoStatusBlock {
                status: null_mut(),
                information: 0,
            };
            // SAFETY: every pointer is valid for the duration of the call; `object_name` and the
            // name it points to outlive it.
            let status = unsafe {
                NtCreateFile(
                    &mut handle,
                    access | SYNCHRONIZE,
                    &object,
                    &mut io_status,
                    null(),
                    attributes,
                    FILE_SHARE_READ_WRITE_DELETE,
                    disposition,
                    options | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT,
                    null(),
                    0,
                )
            };
            if status >= 0 {
                // SAFETY: a handle just returned by `NtCreateFile`, owned by nothing else.
                return Ok(unsafe { File::from_raw_handle(handle) });
            }
            if status == STATUS_INVALID_PARAMETER && flags & OBJ_DONT_REPARSE != 0 {
                OBJECT_FLAGS.store(flags & !OBJ_DONT_REPARSE, Ordering::Relaxed);
                continue;
            }
            // SAFETY: converts a status code; no other effect.
            let code = unsafe { RtlNtStatusToDosError(status) };
            return Err(io::Error::from_raw_os_error(code as i32));
        }
    }

    /// The attributes, length, number of names (hard links) and identity of an open file or
    /// directory.
    struct Info {
        attributes: u32,
        len: u64,
        links: u32,
        /// `dwVolumeSerialNumber` and the `nFileIndexHigh`/`nFileIndexLow` pair: together they
        /// name one entry on one volume.
        volume_serial: u32,
        file_index: u64,
    }

    fn info(file: &File) -> io::Result<Info> {
        // `BY_HANDLE_FILE_INFORMATION`: thirteen `DWORD`s.
        let mut raw = [0u32; 13];
        // SAFETY: `raw` has the size and alignment of `BY_HANDLE_FILE_INFORMATION`.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), raw.as_mut_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Info {
            attributes: raw[0],
            len: (u64::from(raw[8]) << 32) | u64::from(raw[9]),
            links: raw[10],
            volume_serial: raw[7],
            file_index: (u64::from(raw[11]) << 32) | u64::from(raw[12]),
        })
    }

    pub(super) fn is_same_dir(first: &Dir, second: &Dir) -> Result<bool> {
        let io_err = |dir: &Dir, err| HachiError::io(&dir.path, err);
        let first_info = info(&first.handle).map_err(|e| io_err(first, e))?;
        let second_info = info(&second.handle).map_err(|e| io_err(second, e))?;
        Ok(first_info.volume_serial == second_info.volume_serial
            && first_info.file_index == second_info.file_index)
    }

    pub(super) fn identity(dir: &Dir) -> Result<super::EntryIdentity> {
        info(&dir.handle)
            .map(|found| {
                super::EntryIdentity::new(u64::from(found.volume_serial), found.file_index)
            })
            .map_err(|e| HachiError::io(&dir.path, e))
    }

    pub(super) fn file_identity(file: &File) -> io::Result<super::EntryIdentity> {
        info(file).map(|found| {
            super::EntryIdentity::new(u64::from(found.volume_serial), found.file_index)
        })
    }

    pub(super) fn file_identity_at(dir: &Dir, name: &str) -> Result<Option<super::EntryIdentity>> {
        let path = dir.path.join(name);
        match nt_open(
            &dir.handle,
            name,
            FILE_READ_ATTRIBUTES,
            FILE_OPEN,
            0,
            0,
            null(),
        ) {
            Ok(file) => {
                let found = info(&file).map_err(|e| HachiError::io(&path, e))?;
                match classify(found.attributes) {
                    EntryKind::File => Ok(Some(super::EntryIdentity::new(
                        u64::from(found.volume_serial),
                        found.file_index,
                    ))),
                    EntryKind::Symlink => Err(symlink_refused(&path)),
                    _ => Ok(None),
                }
            }
            Err(err) if absent(&err) => Ok(None),
            Err(err) => Err(HachiError::io(&path, err)),
        }
    }

    fn classify(attributes: u32) -> EntryKind {
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            EntryKind::Symlink
        } else if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            EntryKind::Dir
        } else {
            EntryKind::File
        }
    }

    fn absent(err: &io::Error) -> bool {
        matches!(
            err.raw_os_error(),
            Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_DIRECTORY)
        )
    }

    /// An older Windows release or a file system without the extended information class.
    fn unsupported(err: &io::Error) -> bool {
        matches!(
            err.raw_os_error(),
            Some(ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED | ERROR_INVALID_FUNCTION)
        )
    }

    pub(super) fn open(path: &Path) -> Result<Dir> {
        let io_err = |e| HachiError::io(path, e);
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(io_err)?;
        match classify(info(&handle).map_err(io_err)?.attributes) {
            EntryKind::Dir => Ok(Dir {
                path: path.to_path_buf(),
                handle,
            }),
            EntryKind::Symlink => Err(symlink_refused(path)),
            _ => Err(io_err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "not a directory",
            ))),
        }
    }

    /// Open `path` as the parent directory for [`remove_tree`], returning `Ok(None)` when `path`
    /// does not exist and resolving symlinks/junctions in `path` (unlike [`open`]) just as Unix
    /// `remove_tree` resolves parent path components.
    pub(super) fn open_parent_for_remove(path: &Path) -> Result<Option<Dir>> {
        let io_err = |e| HachiError::io(path, e);
        let handle = match OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
        {
            Ok(handle) => handle,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(io_err(err)),
        };
        if info(&handle).map_err(io_err)?.attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
            Ok(Some(Dir {
                path: path.to_path_buf(),
                handle,
            }))
        } else {
            Err(io_err(io::Error::new(
                io::ErrorKind::NotADirectory,
                "not a directory",
            )))
        }
    }

    pub(super) fn try_clone(dir: &Dir) -> Result<Dir> {
        Ok(Dir {
            path: dir.path.clone(),
            handle: dir
                .handle
                .try_clone()
                .map_err(|e| HachiError::io(&dir.path, e))?,
        })
    }

    pub(super) fn kind(dir: &Dir, name: &str) -> Result<Option<EntryKind>> {
        let path = dir.path.join(name);
        match nt_open(
            &dir.handle,
            name,
            FILE_READ_ATTRIBUTES,
            FILE_OPEN,
            0,
            0,
            null(),
        ) {
            Ok(file) => {
                let attributes = info(&file)
                    .map_err(|e| HachiError::io(&path, e))?
                    .attributes;
                Ok(Some(classify(attributes)))
            }
            Err(err) if absent(&err) => Ok(None),
            Err(err) => Err(HachiError::io(&path, err)),
        }
    }

    pub(super) fn read_link(dir: &Dir, name: &str) -> Result<OsString> {
        const FSCTL_GET_REPARSE_POINT: u32 = 0x0009_00a8;
        let io_err = |e| HachiError::io(dir.path.join(name), e);
        let link = nt_open(
            &dir.handle,
            name,
            FILE_READ_ATTRIBUTES,
            FILE_OPEN,
            0,
            0,
            null(),
        )
        .map_err(io_err)?;
        let mut data = [0u16; 8192]; // Maximum reparse buffer size is 16 KiB.
        let mut returned = 0;
        // SAFETY: the synchronous handle stays open and both outputs are valid for the call.
        let ok = unsafe {
            DeviceIoControl(
                link.as_raw_handle(),
                FSCTL_GET_REPARSE_POINT,
                null(),
                0,
                data.as_mut_ptr().cast(),
                size_of_val(&data) as u32,
                &mut returned,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io_err(io::Error::last_os_error()));
        }
        data.get(..returned as usize / 2)
            .and_then(super::reparse_target)
            .map(OsString::from_wide)
            .ok_or_else(|| {
                io_err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid link target",
                ))
            })
    }

    pub(super) fn open_dir(dir: &Dir, name: &str) -> Result<Option<Dir>> {
        let path = dir.path.join(name);
        match nt_open(
            &dir.handle,
            name,
            GENERIC_READ,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            0,
            null(),
        ) {
            Ok(handle) => {
                let attributes = info(&handle)
                    .map_err(|e| HachiError::io(&path, e))?
                    .attributes;
                match classify(attributes) {
                    EntryKind::Dir => Ok(Some(Dir { path, handle })),
                    EntryKind::Symlink => Err(symlink_refused(&path)),
                    _ => Ok(None),
                }
            }
            // What is there decides: nothing or a file, a link, or a directory that cannot be
            // opened.
            Err(err) => match kind(dir, name)? {
                None | Some(EntryKind::File | EntryKind::Other) => Ok(None),
                Some(EntryKind::Symlink) => Err(symlink_refused(&path)),
                Some(EntryKind::Dir) => Err(HachiError::io(&path, err)),
            },
        }
    }

    pub(super) fn open_file(dir: &Dir, name: &str) -> Result<Option<(File, u64)>> {
        let path = dir.path.join(name);
        match nt_open(
            &dir.handle,
            name,
            GENERIC_READ,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
            0,
            null(),
        ) {
            Ok(file) => {
                let found = info(&file).map_err(|e| HachiError::io(&path, e))?;
                match classify(found.attributes) {
                    EntryKind::File => Ok(Some((file, found.len))),
                    EntryKind::Symlink => Err(symlink_refused(&path)),
                    _ => Ok(None),
                }
            }
            Err(err) => match kind(dir, name)? {
                None | Some(EntryKind::Dir | EntryKind::Other) => Ok(None),
                Some(EntryKind::Symlink) => Err(symlink_refused(&path)),
                Some(EntryKind::File) => Err(HachiError::io(&path, err)),
            },
        }
    }

    pub(super) fn for_each_entry(
        dir: &Dir,
        visit: &mut dyn FnMut(OsString) -> Result<()>,
    ) -> Result<()> {
        let io_err = |e| HachiError::io(&dir.path, e);
        let malformed = || io_err(io::Error::other("malformed directory listing"));
        // A new handle of the same directory, so no two listings share a position.
        let listing = nt_open(
            &dir.handle,
            "",
            FILE_LIST_DIRECTORY,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            0,
            null(),
        )
        .map_err(io_err)?;
        let mut buffer = vec![0u64; 8 * 1024];
        let size = u32::try_from(buffer.len() * 8).unwrap_or(u32::MAX);
        let mut class = FILE_FULL_DIRECTORY_RESTART_INFO;
        loop {
            // SAFETY: `buffer` is writable for `size` bytes and aligned for `FILE_FULL_DIR_INFO`.
            let filled = unsafe {
                GetFileInformationByHandleEx(
                    listing.as_raw_handle(),
                    class,
                    buffer.as_mut_ptr().cast(),
                    size,
                )
            };
            if filled == 0 {
                let err = io::Error::last_os_error();
                return if err.raw_os_error() == Some(ERROR_NO_MORE_FILES) {
                    Ok(())
                } else {
                    Err(io_err(err))
                };
            }
            class = FILE_FULL_DIRECTORY_INFO;
            // SAFETY: the buffer's bytes are initialized.
            let bytes: &[u8] =
                unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast(), buffer.len() * 8) };
            let field = |at: usize| -> Option<usize> {
                let raw = bytes.get(at..at + 4)?;
                Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]) as usize)
            };
            let mut offset = 0usize;
            loop {
                let next = field(offset).ok_or_else(malformed)?;
                let name_len = field(offset + DIR_INFO_FILE_NAME_LENGTH).ok_or_else(malformed)?;
                let start = offset + DIR_INFO_FILE_NAME;
                let raw_name = bytes.get(start..start + name_len).ok_or_else(malformed)?;
                let wide: Vec<u16> = raw_name
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                let dot = u16::from(b'.');
                if wide != [dot] && wide != [dot, dot] {
                    visit(OsString::from_wide(&wide))?;
                }
                if next == 0 {
                    break;
                }
                offset += next;
            }
        }
    }

    pub(super) fn dir_is_writable(dir: &Dir) -> Result<bool> {
        directory_is_writable(&dir.handle).map_err(|e| HachiError::io(&dir.path, e))
    }

    /// Whether anyone may write to the open directory `handle`: it has no read-only attribute,
    /// or its DACL lets anyone write (see [`dacl_grants_write`]).
    fn directory_is_writable(handle: &File) -> io::Result<bool> {
        Ok(info(handle)?.attributes & FILE_ATTRIBUTE_READONLY == 0 || dacl_grants_write(handle)?)
    }

    /// The access mask `mask` with each generic right replaced by the file rights it stands for.
    fn map_generic(mask: u32) -> u32 {
        let generic = GENERIC_READ | GENERIC_WRITE | GENERIC_EXECUTE | GENERIC_ALL;
        let mut mapped = mask & !generic;
        for (right, rights) in [
            (GENERIC_READ, FILE_GENERIC_READ),
            (GENERIC_WRITE, FILE_GENERIC_WRITE),
            (GENERIC_EXECUTE, FILE_GENERIC_EXECUTE),
            (GENERIC_ALL, FILE_ALL_ACCESS),
        ] {
            if mask & right != 0 {
                mapped |= rights;
            }
        }
        mapped
    }

    /// Whether an entry of type `ace_type` allows access: `ACCESS_ALLOWED_ACE_TYPE` and its
    /// compound, object and callback forms.
    fn allows(ace_type: u8) -> bool {
        matches!(ace_type, 0x0 | 0x4 | 0x5 | 0x9 | 0xB)
    }

    /// The access mask of the entry `ace`, which every entry type keeps right after its header.
    fn mask_of(ace: &[u8]) -> u32 {
        u32::from_le_bytes([ace[4], ace[5], ace[6], ace[7]])
    }

    /// A copy of the bytes of the DACL of the open file or directory `file` (opened with
    /// `READ_CONTROL`); `None` when it has none, which gives everyone full access.
    fn dacl_of(file: &File) -> io::Result<Option<Vec<u8>>> {
        let (mut dacl, mut descriptor) = (null_mut(), null_mut());
        // SAFETY: `file` is an open handle; every out-pointer is valid.
        let status = unsafe {
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                &mut dacl,
                null_mut(),
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let bytes = (!dacl.is_null()).then(|| {
            let base = dacl.cast::<u8>().cast_const();
            // SAFETY: `dacl` points to a valid ACL inside `descriptor`, as long as the `AclSize`
            // (a `u16` at offset 2) of its header says.
            unsafe {
                let size = usize::from(base.add(2).cast::<u16>().read_unaligned());
                std::slice::from_raw_parts(base, size).to_vec()
            }
        });
        // SAFETY: `descriptor` was allocated by `GetSecurityInfo` and is freed exactly once.
        unsafe { LocalFree(descriptor) };
        Ok(bytes)
    }

    /// The entries of the ACL whose bytes are `acl`, each with its header; `None` when they do
    /// not fit in it.
    fn aces(acl: &[u8]) -> Option<Vec<&[u8]>> {
        let field = |at: usize| {
            acl.get(at..at + 2)
                .map(|raw| usize::from(u16::from_le_bytes([raw[0], raw[1]])))
        };
        let count = field(4)?;
        let mut entries = Vec::with_capacity(count);
        let mut at = 8;
        for _ in 0..count {
            let size = field(at + 2)?;
            // The header and the access mask at least.
            if size < 8 {
                return None;
            }
            entries.push(acl.get(at..at + size)?);
            at += size;
        }
        Some(entries)
    }

    /// Whether the DACL of the open file or directory `file` lets anyone write: it has no DACL,
    /// or an entry that applies to `file` itself (not only to its children) allows one of the
    /// [`WRITE_RIGHTS`]. A DACL that cannot be read in full counts as one that does.
    fn dacl_grants_write(file: &File) -> io::Result<bool> {
        let Some(dacl) = dacl_of(file)? else {
            return Ok(true);
        };
        let Some(entries) = aces(&dacl) else {
            return Ok(true);
        };
        Ok(entries.iter().any(|ace| {
            allows(ace[0])
                && ace[1] & INHERIT_ONLY_ACE == 0
                && map_generic(mask_of(ace)) & WRITE_RIGHTS != 0
        }))
    }

    /// Replace the DACL of the open file or directory `file` (opened with `READ_CONTROL` and
    /// `WRITE_DAC`) by a protected copy that allows none of the [`WRITE_RIGHTS`].
    ///
    /// Each allow entry keeps the rest of its access (generic rights mapped to file rights
    /// first) and is dropped when nothing is left; a deny entry is kept as it is; an entry
    /// inherited before becomes one of `file`'s own, as nothing is inherited into a protected
    /// DACL. An object without a DACL gets one that lets everyone read and traverse it. It is set
    /// with `SetKernelObjectSecurity`, which computes no inheritance and changes nothing below.
    fn remove_write_from_dacl(file: &File) -> io::Result<()> {
        // `S-1-1-0` (Everyone): revision 1, one sub-authority, authority 1, sub-authority 0.
        const EVERYONE: [u8; 12] = [1, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        let (revision, kept) = match dacl_of(file)? {
            None => {
                // `ACCESS_ALLOWED_ACE`: type 0, no flags, 20 bytes; the mask; the SID.
                let mut ace = vec![0u8, 0, 20, 0];
                ace.extend_from_slice(&(FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).to_le_bytes());
                ace.extend_from_slice(&EVERYONE);
                (ACL_REVISION as u8, vec![ace])
            }
            Some(dacl) => {
                let entries =
                    aces(&dacl).ok_or_else(|| io::Error::other("the DACL could not be read"))?;
                let mut kept = Vec::with_capacity(entries.len());
                for entry in entries {
                    let mut ace = entry.to_vec();
                    ace[1] &= !INHERITED_ACE;
                    if allows(ace[0]) {
                        let mask = map_generic(mask_of(&ace)) & !WRITE_RIGHTS;
                        if mask == 0 {
                            continue;
                        }
                        ace[4..8].copy_from_slice(&mask.to_le_bytes());
                    }
                    kept.push(ace);
                }
                (dacl[0], kept)
            }
        };
        let too_large = || io::Error::other("the read-only DACL would be too large");
        let size = 8 + kept.iter().map(Vec::len).sum::<usize>();
        let size_u16 = u16::try_from(size).map_err(|_| too_large())?;
        let count = u16::try_from(kept.len()).map_err(|_| too_large())?;
        // `ACL`: revision, padding, size, entry count, padding; then the entries.
        let mut bytes = vec![revision, 0];
        bytes.extend_from_slice(&size_u16.to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        for ace in &kept {
            bytes.extend_from_slice(ace);
        }
        // An ACL is `DWORD`-aligned.
        let mut acl = vec![0u32; size.div_ceil(4)];
        // SAFETY: `acl` holds at least `bytes.len()` bytes and does not overlap `bytes`.
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), acl.as_mut_ptr().cast(), bytes.len()) };
        // An absolute `SECURITY_DESCRIPTOR`, which points to `acl` while it is used.
        let mut descriptor = [0usize; 5];
        let raw = descriptor.as_mut_ptr().cast::<c_void>();
        // SAFETY: `descriptor` has the size and alignment of an absolute `SECURITY_DESCRIPTOR`,
        // `acl` is a well-formed ACL that outlives every call, and `file` is open with
        // `WRITE_DAC`.
        let set = unsafe {
            InitializeSecurityDescriptor(raw, SECURITY_DESCRIPTOR_REVISION) != 0
                && SetSecurityDescriptorDacl(raw, 1, acl.as_mut_ptr().cast(), 0) != 0
                && SetSecurityDescriptorControl(raw, SE_DACL_PROTECTED, SE_DACL_PROTECTED) != 0
                && SetKernelObjectSecurity(
                    file.as_raw_handle(),
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    raw,
                ) != 0
        };
        if set {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Set or clear the read-only attribute of the open file or directory `file` (opened with
    /// `FILE_READ_ATTRIBUTES` and `FILE_WRITE_ATTRIBUTES`).
    fn set_read_only_attribute(file: &File, read_only: bool) -> io::Result<()> {
        let current = info(file)?.attributes;
        let file_attributes = next_read_only_attributes(current, read_only);
        let basic = BasicInfo {
            creation_time: 0,
            last_access_time: 0,
            last_write_time: 0,
            change_time: 0,
            file_attributes,
        };
        // SAFETY: `file` is open with `FILE_WRITE_ATTRIBUTES`, and `basic` is a live, fully
        // initialized `FILE_BASIC_INFO` whose exact size is passed to the call.
        let set = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FILE_BASIC_INFO,
                (&raw const basic).cast(),
                size_of::<BasicInfo>() as u32,
            )
        };
        if set != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub(super) fn make_read_only(dir: &Dir) -> Result<bool> {
        let io_err = |e| HachiError::io(&dir.path, e);
        let read_only =
            info(&dir.handle).map_err(io_err)?.attributes & FILE_ATTRIBUTE_READONLY != 0;
        let access = READ_CONTROL
            | WRITE_DAC
            | FILE_READ_ATTRIBUTES
            | if read_only { 0 } else { FILE_WRITE_ATTRIBUTES };
        let handle = nt_open(
            &dir.handle,
            "",
            access,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            0,
            null(),
        )
        .map_err(io_err)?;
        // The attribute first: the DACL set next leaves nobody the right to change it, while
        // this handle keeps the access it was opened with.
        if !read_only {
            set_read_only_attribute(&handle, true).map_err(io_err)?;
        }
        match remove_write_from_dacl(&handle) {
            Ok(()) => Ok(!directory_is_writable(&handle).map_err(io_err)?),
            // A file system without access control (FAT, exFAT): the directory stays writable.
            Err(err) if unsupported(&err) => Ok(false),
            Err(err) => Err(io_err(err)),
        }
    }

    /// The regular file `name` of `dir`, opened with `access` (including `FILE_READ_ATTRIBUTES`),
    /// never through a reparse point.
    fn open_file_attributes(dir: &Dir, name: &str, access: u32) -> Result<(File, Info)> {
        let path = dir.path.join(name);
        let file = nt_open(
            &dir.handle,
            name,
            access,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
            0,
            null(),
        )
        .map_err(|e| HachiError::io(&path, e))?;
        let found = info(&file).map_err(|e| HachiError::io(&path, e))?;
        match classify(found.attributes) {
            EntryKind::File => Ok((file, found)),
            EntryKind::Symlink => Err(symlink_refused(&path)),
            _ => Err(HachiError::io(
                &path,
                io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"),
            )),
        }
    }

    /// How many names (hard links) the open file has.
    pub(super) fn link_count(file: &File) -> io::Result<u64> {
        Ok(u64::from(info(file)?.links))
    }

    pub(super) fn make_file_read_only(dir: &Dir, name: &str) -> Result<bool> {
        let path = dir.path.join(name);
        let (_, found) = open_file_attributes(dir, name, FILE_READ_ATTRIBUTES)?;
        if found.links > 1 {
            return Err(super::other_names_refused(&path, u64::from(found.links)));
        }
        if found.attributes & FILE_ATTRIBUTE_READONLY != 0 {
            return Ok(true);
        }
        let (file, _) =
            open_file_attributes(dir, name, FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)?;
        set_read_only_attribute(&file, true).map_err(|e| HachiError::io(&path, e))?;
        let attributes = info(&file)
            .map_err(|e| HachiError::io(&path, e))?
            .attributes;
        Ok(attributes & FILE_ATTRIBUTE_READONLY != 0)
    }

    pub(super) fn make_writable(dir: &Dir) -> Result<()> {
        let io_err = |e| HachiError::io(&dir.path, e);
        // The owner may always change the DACL; the attribute only once the DACL allows it.
        let descriptor = PrivateDescriptor::new().map_err(io_err)?;
        let security = nt_open(
            &dir.handle,
            "",
            READ_CONTROL | WRITE_DAC,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            0,
            null(),
        )
        .map_err(io_err)?;
        // SAFETY: `security` is open with `WRITE_DAC` and `descriptor` is a live absolute
        // security descriptor holding a protected DACL.
        if unsafe {
            SetKernelObjectSecurity(
                security.as_raw_handle(),
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                descriptor.as_ptr().cast_mut(),
            )
        } == 0
        {
            let err = io::Error::last_os_error();
            // A file system without access control (FAT, exFAT) has no DACL to change.
            if !unsupported(&err) {
                return Err(io_err(err));
            }
        }
        drop(security);
        let attributes = nt_open(
            &dir.handle,
            "",
            FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES,
            FILE_OPEN,
            FILE_DIRECTORY_FILE,
            0,
            null(),
        )
        .map_err(io_err)?;
        set_read_only_attribute(&attributes, false).map_err(io_err)?;
        let after = info(&attributes).map_err(io_err)?;
        if after.attributes & FILE_ATTRIBUTE_READONLY != 0 {
            return Err(io_err(io::Error::other(
                "could not clear read-only attribute",
            )));
        }
        Ok(())
    }

    pub(super) fn make_file_writable(dir: &Dir, name: &str) -> Result<()> {
        let path = dir.path.join(name);
        let (_, found) = open_file_attributes(dir, name, FILE_READ_ATTRIBUTES)?;
        if found.links > 1 || found.attributes & FILE_ATTRIBUTE_READONLY == 0 {
            return Ok(());
        }
        let (file, _) =
            open_file_attributes(dir, name, FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)?;
        set_read_only_attribute(&file, false).map_err(|e| HachiError::io(&path, e))?;
        let after = info(&file).map_err(|e| HachiError::io(&path, e))?;
        if after.attributes & FILE_ATTRIBUTE_READONLY != 0 {
            return Err(HachiError::io(
                &path,
                io::Error::other("could not clear read-only attribute"),
            ));
        }
        Ok(())
    }

    pub(super) fn create_dir(dir: &Dir, name: &str, private: bool) -> Result<Dir> {
        let path = dir.path.join(name);
        let io_err = |e| HachiError::io(&path, e);
        let descriptor = if private {
            Some(PrivateDescriptor::new().map_err(io_err)?)
        } else {
            None
        };
        let security = descriptor
            .as_ref()
            .map_or(null(), PrivateDescriptor::as_ptr);
        let handle = nt_open(
            &dir.handle,
            name,
            GENERIC_READ,
            FILE_CREATE,
            FILE_DIRECTORY_FILE,
            0,
            security,
        )
        .map_err(io_err)?;
        Ok(Dir { path, handle })
    }

    pub(super) fn create_file(dir: &Dir, name: &str, private: bool) -> Result<File> {
        // A private file is about to take another file's owner, group and DACL.
        let access = GENERIC_READ
            | GENERIC_WRITE
            | if private {
                READ_CONTROL | WRITE_DAC | WRITE_OWNER
            } else {
                0
            };
        nt_open(
            &dir.handle,
            name,
            access,
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE,
            FILE_ATTRIBUTE_NORMAL,
            null(),
        )
        .map_err(|e| HachiError::io(dir.path.join(name), e))
    }

    /// An initially non-replacing name, relative to the held destination directory.
    fn name_buffer(dir: &Dir, to: &str) -> Result<(Vec<u64>, u32)> {
        let name: Vec<u16> = to.encode_utf16().collect();
        let name_bytes = name.len() * 2;
        let size = offset_of!(RenameInfo, file_name) + name_bytes + 2;
        let (Ok(size_u32), Ok(name_bytes_u32)) = (u32::try_from(size), u32::try_from(name_bytes))
        else {
            return Err(HachiError::io(
                dir.path.join(to),
                io::Error::new(io::ErrorKind::InvalidInput, "file name too long"),
            ));
        };
        let mut buffer = vec![0u64; size.div_ceil(8)];
        let info = buffer.as_mut_ptr().cast::<RenameInfo>();
        // SAFETY: the aligned buffer holds the header, the name and its terminating NUL.
        unsafe {
            (&raw mut (*info).root_directory).write(dir.handle.as_raw_handle());
            (&raw mut (*info).file_name_length).write(name_bytes_u32);
            ptr::copy_nonoverlapping(
                name.as_ptr(),
                (&raw mut (*info).file_name).cast::<u16>(),
                name.len(),
            );
        }
        Ok((buffer, size_u32))
    }

    pub(super) fn hard_link(dir: &Dir, from: &str, to: &str) -> Result<()> {
        const FILE_LINK_INFORMATION: i32 = 11;
        let file = nt_open(
            &dir.handle,
            from,
            DELETE,
            FILE_OPEN,
            FILE_NON_DIRECTORY_FILE,
            0,
            null(),
        )
        .map_err(|e| HachiError::io(dir.path.join(from), e))?;
        let (buffer, size) = name_buffer(dir, to)?;
        let mut io_status = IoStatusBlock {
            status: null_mut(),
            information: 0,
        };
        // SAFETY: the synchronous file handle, status block and non-replacing
        // FILE_LINK_INFORMATION buffer are valid for the duration of the call.
        let status = unsafe {
            NtSetInformationFile(
                file.as_raw_handle(),
                &mut io_status,
                buffer.as_ptr().cast(),
                size,
                FILE_LINK_INFORMATION,
            )
        };
        if status < 0 {
            // SAFETY: converts a status code without accessing any memory.
            let code = unsafe { RtlNtStatusToDosError(status) };
            return Err(HachiError::io(
                dir.path.join(to),
                io::Error::from_raw_os_error(code as i32),
            ));
        }
        Ok(())
    }

    pub(super) fn rename(from_dir: &Dir, from: &str, to_dir: &Dir, to: &str) -> Result<()> {
        rename_with(
            from_dir,
            from,
            to_dir,
            to,
            FILE_RENAME_FLAG_REPLACE_IF_EXISTS,
        )
    }

    pub(super) fn rename_new(from_dir: &Dir, from: &str, to_dir: &Dir, to: &str) -> Result<()> {
        rename_with(from_dir, from, to_dir, to, 0)
    }

    fn rename_with(from_dir: &Dir, from: &str, to_dir: &Dir, to: &str, replace: u32) -> Result<()> {
        let file = nt_open(&from_dir.handle, from, DELETE, FILE_OPEN, 0, 0, null())
            .map_err(|e| HachiError::io(from_dir.path.join(from), e))?;
        let (mut buffer, size) = name_buffer(to_dir, to)?;
        let mut set = |class: i32, flags: u32| -> io::Result<()> {
            let info = buffer.as_mut_ptr().cast::<RenameInfo>();
            // SAFETY: `info` points to the aligned, initialized name buffer.
            let ok = unsafe {
                (&raw mut (*info).flags).write(flags);
                SetFileInformationByHandle(file.as_raw_handle(), class, info.cast(), size)
            };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        };
        match set(
            FILE_RENAME_INFO_EX,
            replace | FILE_RENAME_FLAG_POSIX_SEMANTICS,
        ) {
            // The older API takes ReplaceIfExists as a BOOLEAN in the first byte.
            Err(err) if unsupported(&err) => set(FILE_RENAME_INFO, replace),
            result => result,
        }
        .map_err(|e| HachiError::io(to_dir.path.join(to), e))
    }

    /// Delete the entry `name` of `dir`, opened without following a reparse point: with POSIX
    /// semantics, which ignore the entry's own read-only attribute as `unlink` ignores a file's
    /// permissions on Unix (and as the standard library's `remove_dir_all` deletes), or where an
    /// older Windows release or the file system lacks them, marked for deletion on close.
    fn remove(dir: &Dir, name: &str, options: u32) -> Result<()> {
        let path = dir.path.join(name);
        let io_err = |e| HachiError::io(&path, e);
        let file =
            nt_open(&dir.handle, name, DELETE, FILE_OPEN, options, 0, null()).map_err(io_err)?;
        let posix: u32 = FILE_DISPOSITION_FLAG_DELETE
            | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
            | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE;
        // SAFETY: `posix` is a `FILE_DISPOSITION_INFO_EX`.
        let set = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FILE_DISPOSITION_INFO_EX,
                (&raw const posix).cast(),
                4,
            )
        };
        if set != 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if !unsupported(&err) {
            return Err(io_err(err));
        }
        // `DeleteFile`, one `BOOLEAN`.
        let delete: u8 = 1;
        // SAFETY: `delete` is a `FILE_DISPOSITION_INFO`.
        let set = unsafe {
            SetFileInformationByHandle(
                file.as_raw_handle(),
                FILE_DISPOSITION_INFO,
                (&raw const delete).cast(),
                1,
            )
        };
        if set != 0 {
            Ok(())
        } else {
            Err(io_err(io::Error::last_os_error()))
        }
    }

    pub(super) fn remove_file(dir: &Dir, name: &str) -> Result<()> {
        remove(dir, name, FILE_NON_DIRECTORY_FILE)
    }

    pub(super) fn remove_dir(dir: &Dir, name: &str) -> Result<()> {
        remove(dir, name, FILE_DIRECTORY_FILE)
    }

    /// An absolute security descriptor whose protected DACL grants this process's user, and
    /// nobody else, full access, inherited by everything created below.
    struct PrivateDescriptor {
        descriptor: Box<[usize; 5]>,
        /// The DACL the descriptor points to.
        _acl: Vec<u32>,
    }

    impl PrivateDescriptor {
        fn new() -> io::Result<Self> {
            let mut raw_token: Handle = null_mut();
            // SAFETY: a valid out-pointer; the pseudo-handle of this process needs no closing.
            if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: a token handle just opened, owned by nothing else.
            let token = unsafe { OwnedHandle::from_raw_handle(raw_token) };
            let mut needed = 0u32;
            // SAFETY: asks for the size of the token's `TOKEN_USER` only.
            unsafe {
                GetTokenInformation(
                    token.as_raw_handle(),
                    TOKEN_USER,
                    null_mut(),
                    0,
                    &mut needed,
                )
            };
            let mut user = vec![0u64; (needed as usize).div_ceil(8).max(1)];
            // SAFETY: `user` is writable for `needed` bytes and aligned for `TOKEN_USER`.
            if unsafe {
                GetTokenInformation(
                    token.as_raw_handle(),
                    TOKEN_USER,
                    user.as_mut_ptr().cast(),
                    needed,
                    &mut needed,
                )
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: `TOKEN_USER` starts with the pointer to the user's SID, inside `user`.
            let sid = unsafe { user.as_ptr().cast::<*mut c_void>().read() };
            // SAFETY: `sid` is the valid SID the token reported.
            let sid_len = unsafe { GetLengthSid(sid) } as usize;
            // The ACL header, one `ACCESS_ALLOWED_ACE` header and mask, and the SID.
            let mut acl = vec![0u32; (8 + 8 + sid_len).div_ceil(4)];
            let acl_len = u32::try_from(acl.len() * 4)
                .map_err(|_| io::Error::other("the user's SID is too long"))?;
            let descriptor_ok = {
                let mut descriptor = Box::new([0usize; 5]);
                let raw = descriptor.as_mut_ptr().cast::<c_void>();
                // SAFETY: `acl` is writable for `acl_len` bytes and DWORD-aligned, `sid` is valid
                // and `descriptor` has the size and alignment of an absolute
                // `SECURITY_DESCRIPTOR`, which keeps pointing to `acl` (kept with it).
                let ok = unsafe {
                    InitializeAcl(acl.as_mut_ptr().cast(), acl_len, ACL_REVISION) != 0
                        && AddAccessAllowedAceEx(
                            acl.as_mut_ptr().cast(),
                            ACL_REVISION,
                            OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                            FILE_ALL_ACCESS,
                            sid,
                        ) != 0
                        && InitializeSecurityDescriptor(raw, SECURITY_DESCRIPTOR_REVISION) != 0
                        && SetSecurityDescriptorDacl(raw, 1, acl.as_mut_ptr().cast(), 0) != 0
                        && SetSecurityDescriptorControl(raw, SE_DACL_PROTECTED, SE_DACL_PROTECTED)
                            != 0
                };
                ok.then_some(descriptor)
            };
            match descriptor_ok {
                Some(descriptor) => Ok(Self {
                    descriptor,
                    _acl: acl,
                }),
                None => Err(io::Error::last_os_error()),
            }
        }

        fn as_ptr(&self) -> *const c_void {
            self.descriptor.as_ptr().cast()
        }
    }
}

/// Other platforms: the same operations by path name (see the module documentation).
#[cfg(not(any(unix, windows)))]
mod imp {
    use std::ffi::OsString;
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::path::Path;

    use super::{Dir, EntryKind, symlink_refused};
    use shared_kernel_domain::error::{HachiError, Result};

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

    pub(super) fn open_parent_for_remove(path: &Path) -> Result<Option<Dir>> {
        match fs::metadata(path) {
            Ok(meta) if meta.is_dir() => Ok(Some(Dir {
                path: fs::canonicalize(path).map_err(|e| HachiError::io(path, e))?,
            })),
            Ok(_) => Err(HachiError::io(
                path,
                io::Error::new(io::ErrorKind::NotADirectory, "not a directory"),
            )),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(HachiError::io(path, err)),
        }
    }

    pub(super) fn try_clone(dir: &Dir) -> Result<Dir> {
        Ok(Dir {
            path: dir.path.clone(),
        })
    }

    /// This platform keeps no directory handle: the canonical paths the two were opened at are
    /// all there is to compare.
    pub(super) fn is_same_dir(first: &Dir, second: &Dir) -> Result<bool> {
        Ok(first.path == second.path)
    }

    pub(super) fn identity(dir: &Dir) -> Result<super::EntryIdentity> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        dir.path.hash(&mut hasher);
        Ok(super::EntryIdentity::new(0, hasher.finish()))
    }

    pub(super) fn file_identity_at(dir: &Dir, name: &str) -> Result<Option<super::EntryIdentity>> {
        let path = dir.path.join(name);
        match kind_of_path(&path)? {
            Some(EntryKind::File) => Ok(Some(super::EntryIdentity::new(0, 0))),
            Some(EntryKind::Symlink) => Err(symlink_refused(&path)),
            _ => Ok(None),
        }
    }

    pub(super) fn kind(dir: &Dir, name: &str) -> Result<Option<EntryKind>> {
        kind_of_path(&dir.path.join(name))
    }

    pub(super) fn read_link(dir: &Dir, name: &str) -> Result<OsString> {
        let path = dir.path.join(name);
        fs::read_link(&path)
            .map(|target| target.into_os_string())
            .map_err(|e| HachiError::io(path, e))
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
            Some(EntryKind::File) => {
                let io_err = |e| HachiError::io(&path, e);
                let file = File::open(&path).map_err(io_err)?;
                let meta = file.metadata().map_err(io_err)?;
                // Swapped for something else after the look: refused before any read.
                Ok(meta.is_file().then_some((file, meta.len())))
            }
            Some(EntryKind::Symlink) => Err(symlink_refused(&path)),
            _ => Ok(None),
        }
    }

    pub(super) fn for_each_entry(
        dir: &Dir,
        visit: &mut dyn FnMut(OsString) -> Result<()>,
    ) -> Result<()> {
        for entry in fs::read_dir(&dir.path).map_err(|e| HachiError::io(&dir.path, e))? {
            visit(entry.map_err(|e| HachiError::io(&dir.path, e))?.file_name())?;
        }
        Ok(())
    }

    pub(super) fn dir_is_writable(dir: &Dir) -> Result<bool> {
        let meta = fs::symlink_metadata(&dir.path).map_err(|e| HachiError::io(&dir.path, e))?;
        Ok(!meta.permissions().readonly())
    }

    /// Set or clear the read-only attribute of the file or directory at `path`, which must be
    /// of the `wanted` kind; return whether it is read-only afterwards.
    fn set_read_only(path: &Path, wanted: EntryKind, read_only: bool) -> Result<bool> {
        match kind_of_path(path)? {
            Some(kind) if kind == wanted => {}
            Some(EntryKind::Symlink) => return Err(symlink_refused(path)),
            _ => {
                return Err(HachiError::io(
                    path,
                    io::Error::new(io::ErrorKind::InvalidInput, "not the expected entry"),
                ));
            }
        }
        let io_err = |e| HachiError::io(path, e);
        let mut permissions = fs::symlink_metadata(path).map_err(io_err)?.permissions();
        permissions.set_readonly(read_only);
        fs::set_permissions(path, permissions).map_err(io_err)?;
        Ok(fs::symlink_metadata(path)
            .map_err(io_err)?
            .permissions()
            .readonly())
    }

    pub(super) fn make_read_only(dir: &Dir) -> Result<bool> {
        set_read_only(&dir.path, EntryKind::Dir, true)
    }

    pub(super) fn make_file_read_only(dir: &Dir, name: &str) -> Result<bool> {
        set_read_only(&dir.path.join(name), EntryKind::File, true)
    }

    pub(super) fn make_writable(dir: &Dir) -> Result<()> {
        set_read_only(&dir.path, EntryKind::Dir, false).map(drop)
    }

    pub(super) fn make_file_writable(dir: &Dir, name: &str) -> Result<()> {
        set_read_only(&dir.path.join(name), EntryKind::File, false).map(drop)
    }

    pub(super) fn create_dir(dir: &Dir, name: &str, _private: bool) -> Result<Dir> {
        let path = dir.path.join(name);
        fs::create_dir(&path).map_err(|e| HachiError::io(&path, e))?;
        Ok(Dir { path })
    }

    pub(super) fn create_file(dir: &Dir, name: &str, _private: bool) -> Result<File> {
        let path = dir.path.join(name);
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| HachiError::io(&path, e))
    }

    pub(super) fn hard_link(dir: &Dir, from: &str, to: &str) -> Result<()> {
        let dest = dir.path.join(to);
        fs::hard_link(dir.path.join(from), &dest).map_err(|e| HachiError::io(&dest, e))
    }

    pub(super) fn rename(from_dir: &Dir, from: &str, to_dir: &Dir, to: &str) -> Result<()> {
        let dest = to_dir.path.join(to);
        fs::rename(from_dir.path.join(from), &dest).map_err(|e| HachiError::io(&dest, e))
    }

    pub(super) fn rename_new(from_dir: &Dir, from: &str, to_dir: &Dir, to: &str) -> Result<()> {
        // No call here renames without replacing: a look followed by a plain rename would
        // replace an entry created in between, so nothing is renamed.
        let _ = (from_dir, from);
        Err(super::cannot_rename_new(&to_dir.path.join(to)))
    }

    pub(super) fn remove_file(dir: &Dir, name: &str) -> Result<()> {
        let path = dir.path.join(name);
        fs::remove_file(&path).map_err(|e| HachiError::io(&path, e))
    }

    pub(super) fn remove_dir(dir: &Dir, name: &str) -> Result<()> {
        let path = dir.path.join(name);
        fs::remove_dir(&path).map_err(|e| HachiError::io(&path, e))
    }
}

#[cfg(test)]
mod component_tests {
    use super::component_problem;

    #[test]
    fn only_one_ordinary_file_name_is_a_component() {
        for good in ["a", "file.toml", "a b", ".hidden", "naïve.md", "CON", "x."] {
            assert_eq!(component_problem(good), None, "{good:?}");
        }
        // Interior drive prefixes (`a/C:b`, `a/C:\Windows\win.ini`) and alternate data streams
        // (`a/file.toml:stream`) are refused as components wherever they appear in a path.
        for bad in [
            "",
            ".",
            "..",
            "C:b",
            "C:",
            "C:\\Windows\\win.ini",
            "file.toml:stream",
            "a/b",
            "a\\b",
            "\\\\server\\share",
            "nul\0byte",
        ] {
            assert!(component_problem(bad).is_some(), "{bad:?} was accepted");
        }
    }
}

#[test]
fn windows_link_targets_use_byte_offsets_within_the_returned_buffer() {
    let mut link = [0xc, 0xa000, 18, 0, 2, 4, 0, 0, 1, 0, 0, 97, 98];
    assert_eq!(reparse_target(&link), Some(&[97, 98][..]));
    assert_eq!(reparse_target(&link[..12]), None);
    link[4] = 1;
    assert_eq!(reparse_target(&link), None);
    let junction = [3, 0xa000, 12, 0, 0, 4, 0, 0, 97, 98];
    assert_eq!(reparse_target(&junction), Some(&[97, 98][..]));
}

#[cfg(test)]
mod read_only_attribute_tests {
    use super::{FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, next_read_only_attributes};

    #[test]
    fn clearing_only_read_only_selects_normal() {
        let attributes = next_read_only_attributes(FILE_ATTRIBUTE_READONLY, false);
        assert_eq!(attributes, FILE_ATTRIBUTE_NORMAL);
        assert_ne!(attributes, 0);
    }

    #[test]
    fn clearing_read_only_preserves_archive() {
        assert_eq!(next_read_only_attributes(0x21, false), 0x20);
    }

    #[test]
    fn clearing_read_only_preserves_directory() {
        assert_eq!(next_read_only_attributes(0x11, false), 0x10);
    }

    #[test]
    fn setting_read_only_clears_normal() {
        assert_eq!(
            next_read_only_attributes(FILE_ATTRIBUTE_NORMAL, true),
            FILE_ATTRIBUTE_READONLY
        );
    }

    #[test]
    fn setting_read_only_preserves_archive() {
        assert_eq!(next_read_only_attributes(0x20, true), 0x21);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::io::{self, Read, Write};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    pub(super) fn scratch(label: &str) -> PathBuf {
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
    fn a_directory_made_but_not_opened_is_not_left_behind() {
        // SAFETY: reads the effective user ID only.
        if unsafe { libc::geteuid() } == 0 {
            return; // root opens a directory whatever its mode
        }
        let base = scratch("create-dir-open-fails");
        let parent = Dir::open(&base).expect("open");
        // The umask that makes the new directory's mode 000, so opening it fails right after it
        // is made, is set in a forked child alone (it is process-wide). The child makes the one
        // directory and ends with `_exit`; the parent waits for it.
        // SAFETY: the child only allocates (which the system allocator supports after `fork`,
        // having reset its locks for the child) and makes system calls before `_exit`.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork: {}", io::Error::last_os_error());
        if pid == 0 {
            // SAFETY: changes the child's own umask, then ends the child.
            unsafe {
                libc::umask(0o777);
                let code = match parent.create_dir("made", true) {
                    Err(HachiError::Io { source, .. })
                        if source.kind() == io::ErrorKind::PermissionDenied =>
                    {
                        0
                    }
                    Err(_) => 2,
                    Ok(_) => 3,
                };
                libc::_exit(code);
            }
        }
        let mut status = 0;
        // SAFETY: reaps this test's own child.
        while unsafe { libc::waitpid(pid, &mut status, 0) } == -1
            && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
        {}
        assert!(
            libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
            "the open did not fail as expected: {status:#x}"
        );
        assert!(
            fs::symlink_metadata(base.join("made")).is_err(),
            "the directory that could not be opened was left behind"
        );
        fs::remove_dir_all(&base).expect("cleanup");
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
    fn read_link_keeps_the_parent_handle_and_the_full_target() {
        use std::os::unix::ffi::OsStrExt;

        let base = scratch("link-target");
        let root = base.join("root");
        fs::create_dir_all(&root).unwrap();
        let mut target = b"dir/".repeat(80);
        target.push(0xff);
        symlink(std::ffi::OsStr::from_bytes(&target), root.join("link")).unwrap();
        let dir = Dir::open(&root).unwrap();
        fs::rename(&root, base.join("moved")).unwrap();
        fs::create_dir(&root).unwrap();
        symlink("other", root.join("link")).unwrap();
        assert_eq!(dir.read_link("link").unwrap().as_bytes(), target);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn symlinks_and_odd_components_are_refused() {
        let base = scratch("links");
        let root = base.join("root");
        fs::create_dir_all(&root).expect("mkdir");
        fs::write(base.join("outside.toml"), "outside").expect("write");
        symlink(base.join("outside.toml"), root.join("file-link")).expect("symlink");
        symlink(&base, root.join("dir-link")).expect("symlink");
        // A Unix file whose name holds `\` or `:` exists, but no lookup can name it.
        fs::write(root.join("a\\b"), "backslash").expect("write");
        fs::write(root.join("file.toml:stream"), "colon").expect("write");
        let dir = Dir::open(&root).expect("open");
        for name in ["file-link", "dir-link"] {
            assert!(dir.open_file(name).is_err(), "{name}");
            assert!(dir.open_dir(name).is_err(), "{name}");
            assert_eq!(dir.kind(name).expect("kind"), Some(EntryKind::Symlink));
        }
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "C:b",
            "C:\\Windows\\win.ini",
            "file.toml:stream",
        ] {
            assert!(dir.open_file(bad).is_err(), "{bad:?}");
            assert!(dir.open_dir(bad).is_err(), "{bad:?}");
            assert!(dir.read_link(bad).is_err(), "{bad:?}");
            assert!(dir.kind(bad).is_err(), "{bad:?}");
            assert!(dir.create_file(bad, false).is_err(), "{bad:?}");
        }
        let err = Dir::open(&root.join("dir-link")).expect_err("symlinked root");
        assert!(err.to_string().contains("symlink"), "{err}");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_listing_hands_over_each_name_and_stops_at_the_first_refusal() {
        let base = scratch("visit");
        for name in ["a", "b", "c", "d"] {
            fs::write(base.join(name), "x").expect("write");
        }
        let dir = Dir::open(&base).expect("open");
        let mut seen = 0;
        let err = dir
            .for_each_entry(&mut |_| {
                seen += 1;
                if seen == 2 {
                    Err(HachiError::InvalidArgument("enough".to_string()))
                } else {
                    Ok(())
                }
            })
            .expect_err("the visitor's error ends the listing");
        assert!(err.to_string().contains("enough"), "{err}");
        assert_eq!(seen, 2, "the listing went on after the refusal");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn entries_are_created_renamed_and_removed_relative_to_the_held_directory() {
        let base = scratch("write");
        let root = base.join("root");
        fs::create_dir_all(&root).expect("mkdir");
        let dir = Dir::open(&root).expect("open");
        // The handle keeps writing into the directory it opened after its path is reused.
        fs::rename(&root, base.join("moved")).expect("move away");
        fs::create_dir_all(&root).expect("impostor");

        let stage = dir.create_dir("stage", true).expect("private dir");
        let mode = fs::metadata(base.join("moved/stage")).expect("stat").mode() & 0o777;
        assert_eq!(
            mode & 0o077,
            0,
            "a private directory is owner-only: {mode:o}"
        );
        let mut file = stage.create_file("f", true).expect("create");
        file.write_all(b"data").expect("write");
        let file_mode = file.metadata().expect("stat").mode() & 0o777;
        assert_eq!(
            file_mode & 0o077,
            0,
            "a private file is owner-only: {file_mode:o}"
        );
        assert!(stage.create_file("f", true).is_err(), "never replaces");
        stage.rename("f", &dir, "g").expect("rename");
        dir.remove_dir("stage").expect("remove the stage");
        assert_eq!(
            fs::read_to_string(base.join("moved/g")).expect("read"),
            "data"
        );
        assert!(!root.join("g").exists(), "written through the old path");
        dir.hard_link("g", "held").expect("link through handle");
        assert!(dir.hard_link("g", "held").is_err(), "never replaces");
        assert_eq!(file.metadata().expect("linked").nlink(), 2);
        dir.remove_file("held").expect("remove link");
        dir.remove_file("g").expect("remove");
        assert!(dir.entry_names().expect("names").is_empty());
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn renaming_without_replacing_refuses_whatever_is_there() {
        let base = scratch("rename-new");
        let outside = base.join("outside.toml");
        fs::write(&outside, "outside").expect("write");
        let root = base.join("root");
        fs::create_dir_all(root.join("taken-dir")).expect("mkdir");
        symlink(&outside, root.join("taken-link")).expect("symlink");
        symlink(base.join("missing"), root.join("dangling")).expect("symlink");
        let dir = Dir::open(&root).expect("open");

        fs::write(root.join("new"), "first").expect("write");
        dir.rename_new("new", &dir, "published")
            .expect("a free name");
        assert_eq!(
            fs::read_to_string(root.join("published")).expect("read"),
            "first"
        );
        assert!(
            fs::symlink_metadata(root.join("new")).is_err(),
            "the source name is still there"
        );
        assert_eq!(
            fs::metadata(root.join("published")).expect("stat").nlink(),
            1,
            "the published file kept a second name"
        );

        fs::write(root.join("new"), "second").expect("write");
        for taken in ["published", "taken-dir", "taken-link", "dangling"] {
            let err = dir
                .rename_new("new", &dir, taken)
                .expect_err("an existing destination");
            assert!(
                matches!(&err, HachiError::Io { source, .. } if source.kind() == std::io::ErrorKind::AlreadyExists),
                "onto {taken}: {err}"
            );
        }
        assert_eq!(
            fs::read_to_string(root.join("new")).expect("the source stays"),
            "second"
        );
        assert_eq!(
            fs::read_to_string(root.join("published")).expect("read"),
            "first"
        );
        assert!(root.join("taken-dir").is_dir());
        assert_eq!(
            fs::read_link(root.join("taken-link")).expect("still a symlink"),
            outside
        );
        assert_eq!(
            fs::read_link(root.join("dangling")).expect("still a symlink"),
            base.join("missing")
        );
        assert!(
            fs::symlink_metadata(base.join("missing")).is_err(),
            "a dangling symlink was followed"
        );
        assert_eq!(fs::read_to_string(&outside).expect("read"), "outside");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn removing_a_tree_never_changes_anything_outside_it() {
        // SAFETY: reads the effective user ID only.
        if unsafe { libc::geteuid() } == 0 {
            return; // root ignores the permissions this checks
        }
        let base = scratch("remove-tree");
        let root = base.join("root");
        let outside = base.join("outside");
        fs::create_dir_all(root.join("sub/deeper")).expect("mkdir");
        fs::create_dir_all(&outside).expect("mkdir");
        fs::write(outside.join("shared"), "shared").expect("write");
        fs::write(outside.join("target"), "target").expect("write");
        // A hard link inside the tree shares its permissions with the name outside it.
        fs::hard_link(outside.join("shared"), root.join("sub/link")).expect("hard link");
        symlink(outside.join("target"), root.join("sub/symlink")).expect("symlink");
        symlink(&outside, root.join("sub/dir-symlink")).expect("symlink");
        fs::write(root.join("sub/deeper/file"), "x").expect("write");
        for file in [outside.join("shared"), outside.join("target")] {
            fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).expect("chmod");
        }
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o555)).expect("chmod");
        // Read-only directories, as the cache publishes them.
        for dir in [root.join("sub/deeper"), root.join("sub"), root.clone()] {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("chmod");
        }

        remove_tree(&root).expect("remove the tree");
        assert!(!root.exists());
        let mode = |path: &Path| fs::symlink_metadata(path).expect("stat").mode() & 0o777;
        assert_eq!(
            mode(&outside.join("shared")),
            0o444,
            "a hard link's mode changed"
        );
        assert_eq!(
            mode(&outside.join("target")),
            0o444,
            "a symlink was followed"
        );
        assert_eq!(mode(&outside), 0o555, "a directory symlink was followed");
        assert_eq!(
            fs::read_to_string(outside.join("target")).expect("read"),
            "target"
        );
        // Removing what is not there is not an error.
        remove_tree(&root).expect("nothing to remove");
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn deep_removal_keeps_raw_names_and_held_parents_on_a_small_stack() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let base = scratch("deep-remove");
        let held_at = base.join("held");
        let outside = base.join("outside");
        let mut deep = held_at.join("tree");
        // Older trees and arbitrary cleanup may exceed the current export's depth limit.
        for _ in 0..160 {
            deep.push("d");
        }
        // APFS requires UTF-8. Exercise nonportable Unix names everywhere, including
        // non-UTF-8 bytes on Linux.
        let raw: &[u8] = if cfg!(target_os = "linux") {
            b"raw-\xff:a\\b"
        } else {
            b"raw:a\\b"
        };
        deep.push(OsStr::from_bytes(raw));
        fs::create_dir_all(&deep).expect("mkdir");
        fs::create_dir_all(outside.join("tree")).expect("outside");
        fs::write(outside.join("tree/keep"), b"keep").expect("write");
        fs::write(deep.join("file"), b"remove").expect("write");
        symlink(&outside, deep.join("link")).expect("symlink");
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o555)).expect("chmod");
        let held = Dir::open(&held_at).expect("open");
        fs::rename(&held_at, base.join("moved")).expect("move");
        symlink(&outside, &held_at).expect("replace");
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || held.remove_tree("tree"))
            .expect("spawn")
            .join()
            .expect("deep removal")
            .expect("remove through held descriptor");
        assert!(!base.join("moved/tree").exists());
        assert_eq!(fs::read(outside.join("tree/keep")).expect("read"), b"keep");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn portable_cleanup_uses_postorder_on_a_small_stack() {
        let base = scratch("portable-deep-remove");
        let held_at = base.join("held");
        let outside = base.join("outside");
        let mut deep = held_at.join("tree");
        for _ in 0..160 {
            deep.push("d");
        }
        fs::create_dir_all(&deep).expect("mkdir");
        fs::create_dir_all(outside.join("tree")).expect("outside");
        fs::write(outside.join("tree/keep"), b"keep").expect("write");
        fs::write(deep.join("leaf"), b"remove").expect("write");
        fs::write(held_at.join("tree/sibling"), b"remove").expect("write");
        symlink(&outside, deep.join("link")).expect("symlink");
        fs::set_permissions(&deep, fs::Permissions::from_mode(0o555)).expect("chmod");
        let held = Dir::open(&held_at).expect("open");
        fs::rename(&held_at, base.join("moved")).expect("move");
        symlink(&outside, &held_at).expect("replace");
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || {
                let files = std::cell::Cell::new(0);
                for _ in 0..2 {
                    remove_tree_below(&held, "tree", |_, name| {
                        assert!(matches!(name, "leaf" | "sibling"));
                        files.set(files.get() + 1);
                        Ok(())
                    })
                    .expect("remove through held descriptor");
                }
                assert_eq!(files.get(), 2);
            })
            .expect("spawn")
            .join()
            .expect("deep removal");
        assert!(!base.join("moved/tree").exists());
        assert_eq!(fs::read(outside.join("tree/keep")).expect("read"), b"keep");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn removing_a_tree_through_a_held_directory_never_follows_a_swap() {
        let base = scratch("remove-held");
        let held_at = base.join("held");
        let victim = base.join("victim");
        fs::create_dir_all(held_at.join("tree/sub")).expect("mkdir");
        fs::write(held_at.join("tree/sub/file"), "x").expect("write");
        fs::write(held_at.join("file"), "x").expect("write");
        fs::create_dir_all(victim.join("tree")).expect("mkdir");
        fs::write(victim.join("tree/keep"), "keep").expect("write");
        symlink(&victim, held_at.join("link")).expect("symlink");
        // Read-only directories, as the cache publishes them.
        for dir in [held_at.join("tree/sub"), held_at.join("tree")] {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("chmod");
        }
        let held = Dir::open(&held_at).expect("open");
        // The held directory is renamed away and a symlink to another directory left in its
        // place.
        let moved = base.join("moved");
        fs::rename(&held_at, &moved).expect("move");
        symlink(&victim, &held_at).expect("symlink");

        held.remove_tree("tree").expect("remove a tree");
        held.remove_tree("file").expect("remove a file");
        held.remove_tree("link").expect("remove a symlink");
        held.remove_tree("missing").expect("nothing to remove");
        assert!(held.entry_names().expect("names").is_empty());
        assert_eq!(
            fs::read_to_string(victim.join("tree/keep")).expect("the other tree is untouched"),
            "keep"
        );
        let err = held
            .remove_tree("../victim")
            .expect_err("not one component");
        assert!(matches!(err, HachiError::PathEscape(_)), "{err}");
        assert!(victim.join("tree/keep").is_file());
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn an_unwritable_destination_refuses_a_no_replace_rename_and_an_exclusive_create() {
        // SAFETY: reads the effective user ID only.
        if unsafe { libc::geteuid() } == 0 {
            return; // root writes to a directory whatever its mode
        }
        let base = scratch("rename-new-eacces");
        let (from, to) = (base.join("from"), base.join("to"));
        fs::create_dir_all(&from).expect("mkdir");
        fs::create_dir_all(&to).expect("mkdir");
        fs::write(from.join("staged"), "staged").expect("write");
        fs::set_permissions(&to, fs::Permissions::from_mode(0o555)).expect("chmod");
        let (from_dir, to_dir) = (
            Dir::open(&from).expect("open"),
            Dir::open(&to).expect("open"),
        );
        // A directory that really is not writable refuses the rename, and nothing is moved,
        // linked or unlinked on the way to that refusal.
        from_dir
            .rename_new("staged", &to_dir, "published")
            .expect_err("an unwritable destination");
        // The exclusive create is refused there with `PermissionDenied`, leaving nothing
        // behind.
        let err = crate::publication::create_new_in(&to_dir, "published", &mut &b"mine"[..])
            .expect_err("an unwritable directory");
        assert!(
            matches!(&err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::PermissionDenied),
            "{err}"
        );
        assert!(to_dir.entry_names().expect("names").is_empty());
        assert_eq!(
            fs::read_to_string(from.join("staged")).expect("the source stays"),
            "staged"
        );
        fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn a_hard_linked_file_is_refused_and_its_other_name_left_unchanged() {
        let base = scratch("ro-hardlink");
        let outside = base.join("outside");
        fs::create_dir_all(&outside).expect("mkdir");
        let root = base.join("root");
        fs::create_dir_all(root.join("sub")).expect("mkdir");
        let sub = Dir::open(&root.join("sub")).expect("open");
        let mode = |path: &Path| fs::symlink_metadata(path).expect("stat").mode() & 0o777;
        // Writable or already read-only, a file with another name is never reported read-only
        // and never changed.
        for (name, before) in [("writable", 0o644), ("read-only", 0o444)] {
            let shared = outside.join(name);
            fs::write(&shared, "shared").expect("write");
            fs::set_permissions(&shared, fs::Permissions::from_mode(before)).expect("chmod");
            fs::hard_link(&shared, root.join("sub").join(name)).expect("hard link");
            let err = sub
                .make_file_read_only(name)
                .expect_err("a file with two names");
            assert!(err.to_string().contains("2 names (hard links)"), "{err}");
            assert_eq!(
                mode(&shared),
                before,
                "read-only conversion changed another hard link"
            );
        }
        // With its other name gone, the same file is made read-only.
        fs::remove_file(outside.join("writable")).expect("unlink");
        assert!(sub.make_file_read_only("writable").expect("one name"));
        assert_eq!(mode(&root.join("sub/writable")), 0o444);
        fs::remove_dir_all(&base).expect("cleanup");
    }

    #[test]
    fn remove_tree_handles_missing_parent_root_symlink_and_hard_linked_read_only_file() {
        let base = scratch("remove-tree");
        let mode = |path: &Path| fs::symlink_metadata(path).expect("stat").mode() & 0o777;

        remove_tree(&base.join("no-such-parent/leaf")).expect("missing parent");
        remove_tree(&base.join("missing")).expect("missing leaf");

        for bad in [Path::new("/"), &base.join("..")] {
            let err = remove_tree(bad).expect_err("root or parent component");
            assert!(
                matches!(&err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::InvalidInput),
                "{err}"
            );
        }

        let victim = base.join("victim");
        fs::create_dir_all(&victim).expect("mkdir");
        fs::write(victim.join("keep"), "keep").expect("write");
        let sym = base.join("sym");
        symlink(&victim, &sym).expect("symlink");
        remove_tree(&sym).expect("remove symlink");
        assert!(!sym.is_symlink());
        assert_eq!(
            fs::read_to_string(victim.join("keep")).expect("read"),
            "keep"
        );

        let link_a = base.join("link-a");
        let link_b = base.join("link-b");
        fs::write(&link_a, "shared").expect("write");
        fs::hard_link(&link_a, &link_b).expect("hard link");
        fs::set_permissions(&link_a, fs::Permissions::from_mode(0o444)).expect("chmod");
        remove_tree(&link_a).expect("remove read-only hard-linked file");
        assert!(!link_a.exists());
        assert_eq!(fs::read_to_string(&link_b).expect("read sibling"), "shared");
        assert_eq!(mode(&link_b), 0o444);

        fs::set_permissions(&link_b, fs::Permissions::from_mode(0o644)).expect("chmod");
        fs::remove_dir_all(&base).expect("cleanup");
    }
}
