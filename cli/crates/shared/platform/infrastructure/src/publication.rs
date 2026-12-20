//! Stage and publish files through held directory handles, preserving access controls.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use shared_kernel_domain::error::{HachiError, Result};

use crate::dir::{self, Dir, EntryIdentity, EntryKind};

static TMP_NONCE: AtomicU64 = AtomicU64::new(0);

/// Atomically stream `source` to the entry `name` of the opened directory `dir`, never through a
/// symlink, and with every step relative to that held directory handle.
///
/// When `name` already holds a regular file, the replacement is staged in a private directory
/// created beside it for this one write: its owner's alone from the start (mode `0700` with any
/// inherited ACL removed on Unix, a protected owner-only DACL on Windows), so nobody else can
/// reach the bytes while they are written. The staged file then takes the original's access
/// control (on Unix its owner, group, permission bits and ACL, the extended ACL on macOS and the
/// POSIX access ACL on Linux; on Windows its owner, primary group and DACL) and only then is it
/// renamed over the original, and the private directory removed. Replacing a file therefore
/// never widens who can read or change it, not even while the replacement is written, and it
/// works for an original that denies writing to everyone (mode `0444` or a `deny write` ACL
/// entry), which is never written to. When that access control cannot be given to the
/// replacement (for example a file owned by another user), nothing is replaced and the original
/// stays exactly as it was. A new file is created without replacing anything that appeared at its
/// name meanwhile (see [`create_new_in`]), so it gets the usual creation mode and inherited ACL.
/// A caller that must never replace a file, not even one that appears after it looked, calls
/// [`create_new_in`] itself.
fn atomic_write_in(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    publication: Publication<'_>,
) -> Result<EntryIdentity> {
    atomic_write_with(dir, name, source, &access::copy, publication)
}

/// A durable marker must reach disk before a journaled file becomes visible. Both require
/// an atomic rename: an exclusive copy would publish a different inode before it was ready.
pub enum Publication<'a> {
    Normal,
    Durable,
    /// Record both possible locations before the rename. The staging components
    /// are relative to the same held directory as the destination.
    Journaled(&'a mut dyn FnMut(EntryIdentity, &[&str]) -> Result<()>),
}

impl Publication<'_> {
    fn prepare(&mut self, staged: &File, path: &Path, staging: &[&str]) -> Result<EntryIdentity> {
        let identity = dir::file_identity(staged).map_err(|e| HachiError::io(path, e))?;
        match self {
            Self::Normal => {}
            Self::Durable => staged.sync_all().map_err(|e| HachiError::io(path, e))?,
            Self::Journaled(record) => record(identity, staging)?,
        }
        Ok(identity)
    }
}

/// Publish a staged file under its descriptor's identity. For durable writes also persist
/// the rename through the held directory on Unix.
pub fn publish_in(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    replace: bool,
    publication: Publication<'_>,
) -> Result<EntryIdentity> {
    #[cfg(unix)]
    let durable = matches!(publication, Publication::Durable);
    let identity = if replace {
        atomic_write_in(dir, name, source, publication)?
    } else {
        create_new_in_with_identity(dir, name, source, publication)?
    };
    #[cfg(unix)]
    if durable {
        dir.as_fd()
            .try_clone_to_owned()
            .and_then(|fd| File::from(fd).sync_all())
            .map_err(|e| HachiError::io(dir.path(), e))?;
    }
    Ok(identity)
}

/// What the replacement is called inside its private staging directory.
pub const STAGED_NAME: &str = "replacement";

/// Make the directory `dir`, just created private (see [`Dir::create_dir`]), its owner's alone,
/// checked: on Unix mode `0700` without any ACL entry (one inherited from its parent is removed,
/// so nothing created inside inherits one either); on Windows the protected owner-only DACL it
/// was created with.
pub(crate) fn make_private(dir: &Dir) -> Result<()> {
    access::make_private(dir).map_err(|e| HachiError::io(dir.path(), e))
}

/// [`atomic_write_in`] with the original's access control given to the replacement by
/// `keep_access(original, replacement)` (injectable for tests), returning the written file's
/// staging identity (see [`publish_in`]).
fn atomic_write_with(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    keep_access: &dyn Fn(&File, &File) -> io::Result<()>,
    publication: Publication<'_>,
) -> Result<EntryIdentity> {
    let path = dir.path().join(name);
    let original = match dir.kind(name)? {
        None => return create_new_in_with_identity(dir, name, source, publication),
        Some(EntryKind::Symlink) => return Err(symlink_refused(&path)),
        Some(EntryKind::File) => dir.open_file(name)?.map(|(file, _)| file),
        Some(_) => None,
    }
    .ok_or_else(|| {
        HachiError::InvalidManifest(format!(
            "'{}' exists and is not a regular file",
            path.display()
        ))
    })?;
    let (stage, stage_name, identity) =
        stage_replacement(dir, &path, source, original, keep_access, publication)?;
    let replaced = (|| {
        // Checked again right before the rename, so a symlink put there meanwhile is refused.
        if dir.kind(name)? == Some(EntryKind::Symlink) {
            return Err(symlink_refused(&path));
        }
        stage.rename(STAGED_NAME, dir, name)
    })();
    if replaced.is_err() {
        let _ = stage.remove_file(STAGED_NAME);
    }
    let _ = dir.remove_dir(&stage_name);
    replaced.map(|()| identity)
}

fn symlink_refused(path: &Path) -> HachiError {
    HachiError::PathEscape(format!(
        "refusing to overwrite symlink '{}'",
        path.display()
    ))
}

/// Prepare the replacement in a private directory. The caller publishes the staged
/// inode by rename and removes the directory.
fn stage_replacement(
    dir: &Dir,
    path: &Path,
    source: &mut dyn Read,
    original: File,
    keep_access: &dyn Fn(&File, &File) -> io::Result<()>,
    mut publication: Publication<'_>,
) -> Result<(Dir, String, EntryIdentity)> {
    let stage_name = temp_name("stage");
    let stage = dir.create_dir(&stage_name, true)?;
    let prepared = (|| {
        make_private(&stage)?;
        let staged_path = stage.path().join(STAGED_NAME);
        let mut staged = stage.create_file(STAGED_NAME, true)?;
        io::copy(source, &mut staged)
            .and_then(|_| staged.flush())
            .map_err(|e| HachiError::io(&staged_path, e))?;
        keep_access(&original, &staged).map_err(|err| {
            HachiError::io(
                path,
                io::Error::new(err.kind(), format!("{err}; the file is left unchanged")),
            )
        })?;
        // Before publication, from the staging descriptor itself: the rename below keeps this
        // identity, so it names the file this call wrote and no later replacement of `name`.
        publication.prepare(&staged, &staged_path, &[&stage_name, STAGED_NAME])
    })();
    if prepared.is_err() {
        let _ = stage.remove_file(STAGED_NAME);
        let _ = dir.remove_dir(&stage_name);
    }
    prepared.map(|identity| (stage, stage_name, identity))
}

/// Create the new entry `name` of `dir` with what `source` holds, never replacing, nor writing
/// into, anything that is there or appears there meanwhile: a create-only write.
///
/// The bytes go to a temporary file beside it, which is then renamed to `name` in one step that
/// refuses an existing destination (see [`Dir::rename_new`]). A file system that has no such step
/// (exFAT on macOS, for example) gets `name` created exclusively instead, which every file system
/// can do, and the staged bytes copied into it: a reader may then find the file before it is
/// complete, but nothing is ever replaced. Either way an entry at `name`, even one created after
/// the caller looked, is refused with [`HachiError::AlreadyExists`] and left exactly as it is.
/// A staging failure creates no destination. A failed exclusive copy can leave a partial file.
pub fn create_new_in(dir: &Dir, name: &str, source: &mut dyn Read) -> Result<()> {
    create_new_in_with_identity(dir, name, source, Publication::Normal).map(|_| ())
}

/// [`create_new_in`] that also returns the written file's identity, taken from its staging file
/// descriptor before the no-replace rename publishes it (see
/// [`publish_in`]). On the exclusive-create path the identity comes from the
/// created file's own descriptor, which no rename follows.
fn create_new_in_with_identity(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    publication: Publication<'_>,
) -> Result<EntryIdentity> {
    create_new_with(dir, name, source, publication, &|dir, from, to| {
        dir.rename_new(from, dir, to)
    })
}

/// [`create_new_in`] with the no-replace rename `rename_new(dir, from, to)` (injectable for
/// tests), returning the written file's staging identity.
fn create_new_with(
    dir: &Dir,
    name: &str,
    source: &mut dyn Read,
    mut publication: Publication<'_>,
    rename_new: &dyn Fn(&Dir, &str, &str) -> Result<()>,
) -> Result<EntryIdentity> {
    let tmp = temp_name("tmp");
    let path = dir.path().join(&tmp);
    let staged_identity = {
        let mut staged = dir.create_file(&tmp, false)?;
        io::copy(source, &mut staged)
            .and_then(|_| staged.flush())
            .map_err(|e| HachiError::io(&path, e))
            .and_then(|()| publication.prepare(&staged, &path, &[&tmp]))
    };
    let identity = match staged_identity {
        Ok(identity) => identity,
        Err(err) => {
            let _ = dir.remove_file(&tmp);
            return Err(err);
        }
    };
    let published = match rename_new(dir, &tmp, name) {
        Ok(()) => return Ok(identity),
        Err(HachiError::Io { source, .. })
            if source.kind() == io::ErrorKind::Unsupported
                && matches!(publication, Publication::Normal) =>
        {
            copy_into_new(dir, &tmp, name)
        }
        Err(err) => Err(err),
    };
    let _ = dir.remove_file(&tmp);
    published.map_err(|err| match err {
        HachiError::Io { source, .. } if source.kind() == io::ErrorKind::AlreadyExists => {
            HachiError::AlreadyExists(format!(
                "'{}' already exists (another writer published it first)",
                dir.path().join(name).display()
            ))
        }
        other => other,
    })
}

/// Copy the staged file `staged` of `dir` into its entry `name`, created exclusively, for a file
/// system that cannot rename without replacing (see [`create_new_in`]), returning the created
/// file's identity from its own descriptor. An entry already there is an error of kind
/// `AlreadyExists`.
fn copy_into_new(dir: &Dir, staged: &str, name: &str) -> Result<EntryIdentity> {
    let (mut source, _) = dir.open_file(staged)?.ok_or_else(|| {
        HachiError::io(
            dir.path().join(staged),
            io::Error::new(io::ErrorKind::NotFound, "the staged file disappeared"),
        )
    })?;
    copy_exclusively(dir, name, &mut source)
}

/// Never unlink `name` on failure. Another writer can replace it between an identity check
/// and removal, or edit the same file in place.
fn copy_exclusively(dir: &Dir, name: &str, source: &mut impl Read) -> Result<EntryIdentity> {
    let mut file = dir.create_file(name, false)?;
    io::copy(source, &mut file)
        .and_then(|_| file.flush())
        .map_err(|err| {
            HachiError::io(
                dir.path().join(name),
                io::Error::new(
                    err.kind(),
                    format!(
                        "{err}. The destination may be incomplete. Inspect it before retrying."
                    ),
                ),
            )
        })?;
    dir::file_identity(&file).map_err(|e| HachiError::io(dir.path().join(name), e))
}

/// A unique name for a temporary entry: `.hachi-<label>-<pid>-<seq>-<nanos>`.
pub fn temp_name(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = TMP_NONCE.fetch_add(1, Ordering::Relaxed);
    format!(".hachi-{label}-{}-{seq}-{nanos}", std::process::id())
}

/// Move the file `tmp` over `dest` in one native atomic rename.
///
/// On Unix this is `rename(2)`; on Windows the standard library's rename is `MoveFileExW` with
/// `MOVEFILE_REPLACE_EXISTING` (or `SetFileInformationByHandle` with `FileRenameInfoEx` and
/// `FILE_RENAME_FLAG_REPLACE_IF_EXISTS | FILE_RENAME_FLAG_POSIX_SEMANTICS`). Either way `dest`
/// names the original until it names the replacement: it is never moved aside, so a concurrent
/// reader never finds it missing. When the rename fails (a read-only or busy destination on
/// Windows), the error is returned with the original still in place.
pub fn replace_file(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    fs::rename(tmp, dest)
}

/// Giving a replacement file the access control of the file it replaces, and keeping a staging
/// directory private.
#[cfg(unix)]
mod access {
    use std::fs::{self, File};
    use std::io;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use crate::acl;
    use crate::dir::Dir;

    /// Make the freshly created staging directory `stage` its owner's alone: no ACL entry (one
    /// inherited from the directory it was created in is removed, so nothing created inside
    /// inherits one either) and mode `0700`, both checked.
    pub(super) fn make_private(stage: &Dir) -> io::Result<()> {
        let fd = stage.as_fd().as_raw_fd();
        acl::clear(fd)?;
        // SAFETY: `fd` is the open directory descriptor of `stage`.
        if unsafe { libc::fchmod(fd, 0o700) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `stat` is plain data that `fstat` fills in.
        let mut stat: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: `fd` is open and `stat` is a valid out-pointer.
        if unsafe { libc::fstat(fd, &mut stat) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: reads the effective user ID only.
        let owner = unsafe { libc::geteuid() };
        if stat.st_uid != owner || stat.st_mode & 0o7777 != 0o700 {
            return Err(io::Error::other(
                "the staging directory could not be made private to its owner",
            ));
        }
        Ok(())
    }

    /// Give `replacement` the owner, group, permission bits and ACL of the regular file
    /// `original`, or fail.
    pub(super) fn copy(original: &File, replacement: &File) -> io::Result<()> {
        let refuse = |what: &str, err: io::Error| {
            io::Error::new(
                err.kind(),
                format!("cannot give its replacement the same {what} ({err})"),
            )
        };
        let want = original.metadata()?;
        let have = replacement.metadata()?;
        // Owner and group first: changing them can clear the set-user-ID and set-group-ID bits.
        if (have.uid(), have.gid()) != (want.uid(), want.gid()) {
            std::os::unix::fs::fchown(replacement, Some(want.uid()), Some(want.gid()))
                .map_err(|e| refuse("owner and group", e))?;
        }
        acl::copy(original, replacement).map_err(|e| refuse("access control list", e))?;
        replacement
            .set_permissions(fs::Permissions::from_mode(want.mode() & 0o7777))
            .map_err(|e| refuse("permissions", e))?;
        let got = replacement.metadata()?;
        if (got.uid(), got.gid(), got.mode() & 0o7777)
            != (want.uid(), want.gid(), want.mode() & 0o7777)
        {
            return Err(refuse(
                "owner, group and permissions",
                io::Error::other("they did not take effect"),
            ));
        }
        Ok(())
    }
}

/// Giving a replacement file the owner, primary group and DACL of the file it replaces.
#[cfg(windows)]
mod access {
    use std::ffi::c_void;
    use std::fs::File;
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;

    use crate::dir::Dir;

    const SE_FILE_OBJECT: u32 = 1;
    const OWNER_SECURITY_INFORMATION: u32 = 0x0000_0001;
    const GROUP_SECURITY_INFORMATION: u32 = 0x0000_0002;
    const DACL_SECURITY_INFORMATION: u32 = 0x0000_0004;
    const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
    const UNPROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x2000_0000;
    const SE_DACL_PROTECTED: u16 = 0x1000;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetSecurityInfo(
            handle: *mut c_void,
            object_type: u32,
            security_info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut c_void,
            sacl: *mut *mut c_void,
            descriptor: *mut *mut c_void,
        ) -> u32;
        fn SetKernelObjectSecurity(
            handle: *mut c_void,
            security_info: u32,
            descriptor: *mut c_void,
        ) -> i32;
        fn GetSecurityDescriptorControl(
            descriptor: *mut c_void,
            control: *mut u16,
            revision: *mut u32,
        ) -> i32;
        fn EqualSid(first: *mut c_void, second: *mut c_void) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    /// The owner, primary group and DACL of an open file, as `GetSecurityInfo` reported them;
    /// the three pointers point into `descriptor`, which is freed when this is dropped.
    struct Security {
        descriptor: *mut c_void,
        owner: *mut c_void,
        group: *mut c_void,
        dacl: *mut c_void,
        protected: bool,
    }

    impl Drop for Security {
        fn drop(&mut self) {
            // SAFETY: `descriptor` was allocated by `GetSecurityInfo` and is freed exactly once.
            unsafe { LocalFree(self.descriptor) };
        }
    }

    impl Security {
        fn of(file: &File) -> io::Result<Self> {
            let (mut owner, mut group, mut dacl) = (null_mut(), null_mut(), null_mut());
            let mut descriptor = null_mut();
            // SAFETY: `file` is an open handle with `READ_CONTROL`; every out-pointer is valid.
            let status = unsafe {
                GetSecurityInfo(
                    file.as_raw_handle(),
                    SE_FILE_OBJECT,
                    OWNER_SECURITY_INFORMATION
                        | GROUP_SECURITY_INFORMATION
                        | DACL_SECURITY_INFORMATION,
                    &mut owner,
                    &mut group,
                    &mut dacl,
                    null_mut(),
                    &mut descriptor,
                )
            };
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            let mut security = Self {
                descriptor,
                owner,
                group,
                dacl,
                protected: false,
            };
            let (mut control, mut revision) = (0u16, 0u32);
            // SAFETY: `descriptor` is the live security descriptor just returned.
            if unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) } == 0
            {
                return Err(io::Error::last_os_error());
            }
            security.protected = control & SE_DACL_PROTECTED != 0;
            Ok(security)
        }
    }

    /// Whether the SIDs `a` and `b` are equal (two absent ones included).
    fn same_sid(a: *mut c_void, b: *mut c_void) -> bool {
        match (a.is_null(), b.is_null()) {
            (true, true) => true,
            // SAFETY: both are valid SIDs inside live security descriptors.
            (false, false) => unsafe { EqualSid(a, b) != 0 },
            _ => false,
        }
    }

    /// The revision, entry count and entries of the ACL `acl` (each entry as long as its header
    /// says); `None` for an absent DACL.
    ///
    /// # Safety
    ///
    /// `acl` is null or points to a valid ACL that outlives the returned bytes.
    unsafe fn acl_entries<'a>(acl: *mut c_void) -> Option<(u8, u16, &'a [u8])> {
        if acl.is_null() {
            return None;
        }
        let base = acl.cast::<u8>().cast_const();
        // `ACL`: `AclRevision` (u8) at 0, `AclSize` (u16) at 2, `AceCount` (u16) at 4, then the
        // entries, each starting with an `ACE_HEADER` whose `AceSize` (u16) is at 2.
        // SAFETY: the header and every entry header read lie within the ACL's `AclSize` bytes.
        unsafe {
            let revision = base.read();
            let size = usize::from(base.add(2).cast::<u16>().read_unaligned());
            let count = base.add(4).cast::<u16>().read_unaligned();
            let mut used = 8usize;
            for _ in 0..count {
                if used + 4 > size {
                    break;
                }
                let entry = usize::from(base.add(used + 2).cast::<u16>().read_unaligned());
                if entry < 4 || used + entry > size {
                    break;
                }
                used += entry;
            }
            Some((
                revision,
                count,
                std::slice::from_raw_parts(base.add(8), used - 8),
            ))
        }
    }

    /// Give `replacement` the owner, primary group and DACL of `original` (protected from
    /// inheritance exactly when the original's is), check all of them, or fail.
    ///
    /// They are set as the original has them with the low-level `SetKernelObjectSecurity`,
    /// which computes no inheritance: the original's inherited entries stay as they are instead
    /// of being replaced by those of the private staging directory. The owner and group are set
    /// only where they differ, which needs the right to give the file that owner (for example a
    /// file owned by another user needs a privilege); without it nothing is replaced.
    pub(super) fn copy(original: &File, replacement: &File) -> io::Result<()> {
        let refuse = |err: io::Error| {
            io::Error::new(
                err.kind(),
                format!(
                    "cannot give its replacement the same owner, group and access control list ({err})"
                ),
            )
        };
        let want = Security::of(original).map_err(refuse)?;
        let have = Security::of(replacement).map_err(refuse)?;
        let mut info = DACL_SECURITY_INFORMATION
            | if want.protected {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
        if !same_sid(want.owner, have.owner) {
            info |= OWNER_SECURITY_INFORMATION;
        }
        if !same_sid(want.group, have.group) {
            info |= GROUP_SECURITY_INFORMATION;
        }
        drop(have);
        // SAFETY: `replacement` is open with `WRITE_DAC` and `WRITE_OWNER`, and `want.descriptor`
        // is a live security descriptor holding the owner, group and DACL to set.
        if unsafe { SetKernelObjectSecurity(replacement.as_raw_handle(), info, want.descriptor) }
            == 0
        {
            return Err(refuse(io::Error::last_os_error()));
        }
        let got = Security::of(replacement).map_err(refuse)?;
        // SAFETY: both DACLs (or nulls) belong to live security descriptors.
        let same_dacl = unsafe { acl_entries(want.dacl) == acl_entries(got.dacl) };
        if same_sid(want.owner, got.owner)
            && same_sid(want.group, got.group)
            && same_dacl
            && want.protected == got.protected
        {
            Ok(())
        } else {
            Err(refuse(io::Error::other("they did not take effect")))
        }
    }

    /// Nothing more to do: the staging directory was created with an owner-only, protected DACL
    /// (see [`Dir::create_dir`]).
    pub(super) fn make_private(_stage: &Dir) -> io::Result<()> {
        Ok(())
    }
}

/// No access control to carry over on other platforms.
#[cfg(not(any(unix, windows)))]
mod access {
    use std::fs::File;
    use std::io;

    use crate::dir::Dir;

    pub(super) fn copy(_original: &File, _replacement: &File) -> io::Result<()> {
        Ok(())
    }

    pub(super) fn make_private(_stage: &Dir) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(temp_name(label));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// [`atomic_write_in`] for the file at `path`.
    #[cfg(unix)]
    fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
        let dir = Dir::open(path.parent().expect("parent")).expect("open the directory");
        atomic_write_in(
            &dir,
            path.file_name().unwrap().to_str().unwrap(),
            &mut &*bytes,
            Publication::Normal,
        )
        .map(|_| ())
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_replacement_that_cannot_take_the_originals_access_control_replaces_nothing() {
        let dir = scratch("keep-access");
        let path = dir.join("hachi.toml");
        fs::write(&path, "original").expect("write original");
        let refuse = |_: &File, _: &File| -> io::Result<()> {
            Err(io::Error::other(
                "cannot give its replacement the same owner",
            ))
        };
        let held = Dir::open(&dir).expect("open");
        let err = atomic_write_with(
            &held,
            "hachi.toml",
            &mut &b"replacement"[..],
            &refuse,
            Publication::Normal,
        )
        .expect_err("refused");
        assert!(err.to_string().contains("same owner"), "{err}");
        assert!(err.to_string().contains("left unchanged"), "{err}");
        assert_eq!(fs::read_to_string(&path).expect("read"), "original");
        assert_eq!(
            entries(&dir),
            ["hachi.toml"],
            "no staging directory or temporary file is left"
        );
        // A new file needs no access control from anywhere.
        atomic_write_with(
            &held,
            "new.toml",
            &mut &b"new"[..],
            &refuse,
            Publication::Normal,
        )
        .expect("create");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_copy_streams_through_a_fixed_buffer_into_new_and_replaced_files() {
        /// 32 MiB of one byte, handed out in whatever pieces the reader asks for, noting the
        /// largest piece asked for.
        struct Source {
            left: usize,
            largest_request: usize,
        }
        impl Read for Source {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.largest_request = self.largest_request.max(buf.len());
                let n = buf.len().min(self.left);
                buf[..n].fill(b'x');
                self.left -= n;
                Ok(n)
            }
        }
        const LEN: usize = 32 * 1024 * 1024;
        let dir = scratch("stream");
        let held = Dir::open(&dir).expect("open");
        fs::write(dir.join("replaced.bin"), "before").expect("write original");
        for name in ["created.bin", "replaced.bin"] {
            let mut source = Source {
                left: LEN,
                largest_request: 0,
            };
            atomic_write_in(&held, name, &mut source, Publication::Normal).expect("copy");
            assert_eq!(
                fs::metadata(dir.join(name)).expect("stat").len(),
                LEN as u64
            );
            assert!(
                source.largest_request <= 64 * 1024,
                "{name}: the copy asked for {} bytes at once",
                source.largest_request
            );
        }
        // A source that fails part-way creates and replaces nothing.
        let failing = |name: &str| {
            let mut source = io::Read::chain(&b"partial"[..], FailingReader);
            atomic_write_in(&held, name, &mut source, Publication::Normal)
                .expect_err("a failed read")
        };
        failing("never.bin");
        failing("replaced.bin");
        assert!(!dir.join("never.bin").exists());
        assert_eq!(
            fs::metadata(dir.join("replaced.bin")).expect("stat").len(),
            LEN as u64
        );
        assert_eq!(entries(&dir), ["created.bin", "replaced.bin"]);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// A reader whose every read fails.
    struct FailingReader;

    impl Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("the source failed"))
        }
    }

    #[test]
    fn publishing_a_new_file_refuses_an_existing_destination() {
        let dir = scratch("publish-new");
        let held = Dir::open(&dir).expect("open");
        let tmp = ".hachi-publish-tmp";
        held.create_file(tmp, false)
            .expect("stage")
            .write_all(b"new")
            .expect("write staged bytes");
        fs::write(dir.join("taken.toml"), "existing").expect("write");
        let err = held
            .rename_new(tmp, &held, "taken.toml")
            .expect_err("no clobber");
        assert!(
            matches!(&err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::AlreadyExists),
            "{err}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("taken.toml")).expect("read"),
            "existing"
        );
        // A new file whose name another writer took first is refused, never replaced, and its
        // temporary file is removed.
        let err = create_new_in(&held, "taken.toml", &mut &b"mine"[..]).expect_err("taken");
        assert!(
            matches!(&err, HachiError::AlreadyExists(message) if message.contains("another writer published it first")),
            "{err}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("taken.toml")).expect("read"),
            "existing"
        );
        assert_eq!(entries(&dir), [tmp, "taken.toml"]);
        create_new_in(&held, "free.toml", &mut &b"mine"[..]).expect("a free name");
        assert_eq!(
            fs::read_to_string(dir.join("free.toml")).expect("read"),
            "mine"
        );
        let _ = held.remove_file(tmp);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn the_returned_identity_is_the_staging_identity_from_before_publication() {
        let dir = scratch("staging-identity");
        let held = Dir::open(&dir).expect("open");
        // A create-only write: the identity observed on the staging file, inside the rename
        // step and so before publication, is exactly the identity the write returns.
        let seen_before_rename = std::cell::Cell::new(None);
        let observing = |dir: &Dir, from: &str, to: &str| {
            let (staged, _) = dir
                .open_file(from)
                .expect("open staged file")
                .expect("staged file is there");
            seen_before_rename.set(Some(
                crate::dir::file_identity(&staged).expect("staging identity"),
            ));
            drop(staged);
            dir.rename_new(from, dir, to)
        };
        let created = create_new_with(
            &held,
            "created.toml",
            &mut &b"mine"[..],
            Publication::Normal,
            &observing,
        )
        .expect("a free name");
        assert_eq!(Some(created), seen_before_rename.get());
        assert_eq!(
            held.file_identity("created.toml")
                .expect("identity")
                .expect("a regular file"),
            created
        );
        // A file another writer puts at the destination after publication (the very same
        // bytes under a new identity) is not the file the returned identity names: a caller
        // that recorded the staging identity rejects it instead of adopting it, as a lookup
        // of the destination after publication would have done.
        fs::write(dir.join("replacement.toml"), b"mine").expect("write replacement");
        fs::rename(dir.join("replacement.toml"), dir.join("created.toml"))
            .expect("replace the published file");
        let adopted = held
            .file_identity("created.toml")
            .expect("identity")
            .expect("a regular file");
        assert_ne!(adopted, created, "the replacement was adopted as ours");
        // A replacing write keeps the same promise through its private staging directory.
        fs::write(dir.join("replaced.toml"), b"old").expect("write original");
        let replaced = publish_in(
            &held,
            "replaced.toml",
            &mut &b"new"[..],
            true,
            Publication::Durable,
        )
        .expect("replace");
        assert_eq!(
            held.file_identity("replaced.toml")
                .expect("identity")
                .expect("a regular file"),
            replaced
        );
        fs::write(dir.join("replacement.toml"), b"new").expect("write replacement");
        fs::rename(dir.join("replacement.toml"), dir.join("replaced.toml"))
            .expect("replace the published file");
        assert_ne!(
            held.file_identity("replaced.toml")
                .expect("identity")
                .expect("a regular file"),
            replaced,
            "the replacement was adopted as ours"
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_create_only_write_never_replaces_a_file_that_appears_meanwhile() {
        let dir = scratch("create-only");
        let held = Dir::open(&dir).expect("open");
        let editor_saves = |dir: &Dir, to: &str| {
            fs::write(dir.path().join(to), "the editor's").expect("an editor saves first");
        };
        // The file appears between the caller's look and the final rename.
        let racing = |dir: &Dir, from: &str, to: &str| {
            editor_saves(dir, to);
            dir.rename_new(from, dir, to)
        };
        // A file system with no no-replace rename (exFAT on macOS).
        let unsupported = |dir: &Dir, _: &str, to: &str| -> Result<()> {
            Err(HachiError::io(
                dir.path().join(to),
                io::Error::new(io::ErrorKind::Unsupported, "no such rename"),
            ))
        };
        let racing_unsupported = |dir: &Dir, from: &str, to: &str| {
            editor_saves(dir, to);
            unsupported(dir, from, to)
        };
        type Rename<'a> = &'a dyn Fn(&Dir, &str, &str) -> Result<()>;
        let renames: [(&str, Rename); 2] = [
            ("racing", &racing),
            ("racing without a way", &racing_unsupported),
        ];
        for (label, rename) in renames {
            let name = format!("{}.toml", label.replace(' ', "-"));
            let err = create_new_with(&held, &name, &mut &b"mine"[..], Publication::Normal, rename)
                .expect_err("a file appeared");
            assert!(
                matches!(err, HachiError::AlreadyExists(_)),
                "{label}: {err}"
            );
            assert_eq!(
                fs::read_to_string(dir.join(&name)).expect("read"),
                "the editor's",
                "{label}: the file that appeared was replaced"
            );
        }

        // A journaled staging identity cannot be transferred by exclusive copying.
        let err = create_new_with(
            &held,
            "journaled.toml",
            &mut &b"mine"[..],
            Publication::Journaled(&mut |_, _| Ok(())),
            &unsupported,
        )
        .expect_err("an atomic rename is required");
        assert!(
            matches!(err, HachiError::Io { source, .. } if source.kind() == io::ErrorKind::Unsupported)
        );
        assert!(!dir.join("journaled.toml").exists());

        // Without a way to rename without replacing, a free name is created exclusively in place.
        create_new_with(
            &held,
            "free.toml",
            &mut &b"mine"[..],
            Publication::Normal,
            &unsupported,
        )
        .expect("free");
        assert_eq!(
            fs::read_to_string(dir.join("free.toml")).expect("read"),
            "mine"
        );
        #[cfg(unix)]
        {
            // A symlink there is refused, never followed.
            std::os::unix::fs::symlink(dir.join("outside.toml"), dir.join("link.toml"))
                .expect("symlink");
            let err = create_new_with(
                &held,
                "link.toml",
                &mut &b"mine"[..],
                Publication::Normal,
                &unsupported,
            )
            .expect_err("a symlink");
            assert!(matches!(err, HachiError::AlreadyExists(_)), "{err}");
            assert!(
                !dir.join("outside.toml").exists(),
                "the symlink was followed"
            );
            fs::remove_file(dir.join("link.toml")).expect("remove symlink");
        }
        // A failed read creates nothing, and no temporary file is left behind either way.
        let mut failing = io::Read::chain(&b"partial"[..], FailingReader);
        create_new_with(
            &held,
            "never.toml",
            &mut failing,
            Publication::Normal,
            &unsupported,
        )
        .expect_err("failed read");
        assert_eq!(
            entries(&dir),
            ["free.toml", "racing-without-a-way.toml", "racing.toml"]
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_failed_exclusive_copy_leaves_the_destination_in_place() {
        let dir = scratch("exclusive-copy");
        let held = Dir::open(&dir).expect("open");
        let mut failing = io::Read::chain(&b"partial"[..], FailingReader);
        let err = copy_exclusively(&held, "partial", &mut failing).expect_err("failed copy");
        assert!(err.to_string().contains("the source failed"), "{err}");
        assert_eq!(
            fs::read(dir.join("partial")).expect("partial file"),
            b"partial"
        );

        // Even a matching file identity cannot establish ownership of an in-place edit.
        struct EditThenFail<'a>(&'a Path);
        impl Read for EditThenFail<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                fs::write(self.0, b"editor's save").expect("edit the open file");
                FailingReader.read(buf)
            }
        }
        let dest = held.path().join("edited");
        let err = copy_exclusively(&held, "edited", &mut EditThenFail(&dest))
            .expect_err("failed copy after edit");
        assert!(
            matches!(&err, HachiError::Io { path, .. } if path == &dest),
            "{err}"
        );
        assert_eq!(fs::read(&dest).expect("edited file"), b"editor's save");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn a_failed_rename_leaves_the_original_in_place() {
        let dir = scratch("rename-fails");
        let dest = dir.join("dest");
        fs::create_dir_all(dest.join("occupied")).expect("non-empty directory");
        let tmp = dir.join("tmp");
        fs::write(&tmp, "replacement").expect("write");
        assert!(replace_file(&tmp, &dest).is_err());
        assert!(dest.join("occupied").is_dir(), "the original is untouched");
        assert_eq!(fs::read_to_string(&tmp).expect("tmp"), "replacement");
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch("perms");
        // A read-only original (0444) is replaced too: it is never written to.
        for mode in [0o600, 0o640, 0o755, 0o444] {
            let path = dir.join(format!("file-{mode:o}"));
            fs::write(&path, "before").expect("write");
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("chmod");
            atomic_write(&path, b"after").expect("replace");
            assert_eq!(fs::read_to_string(&path).expect("read"), "after");
            let kept = fs::metadata(&path).expect("stat").permissions().mode() & 0o7777;
            assert_eq!(kept, mode, "mode {mode:o} became {kept:o}");
        }
        // A new file gets the ordinary creation mode, not an owner-only one.
        let plain = dir.join("plain");
        fs::write(&plain, "x").expect("write plain");
        let created = dir.join("created");
        atomic_write(&created, b"x").expect("create");
        assert_eq!(
            fs::metadata(&created).expect("stat").permissions().mode() & 0o7777,
            fs::metadata(&plain).expect("stat").permissions().mode() & 0o7777
        );
        assert_eq!(
            entries(&dir)
                .iter()
                .filter(|n| n.starts_with(".hachi-"))
                .count(),
            0
        );
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// A group this user belongs to other than `gid`, if any.
    #[cfg(unix)]
    fn another_group_than(gid: libc::gid_t) -> Option<libc::gid_t> {
        let mut groups: Vec<libc::gid_t> = vec![0; 256];
        // SAFETY: `groups` has room for 256 entries.
        let count = unsafe { libc::getgroups(256, groups.as_mut_ptr()) };
        let count = usize::try_from(count).ok()?;
        groups[..count].iter().copied().find(|&g| g != gid)
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_group() {
        use std::os::unix::fs::MetadataExt;

        let dir = scratch("group");
        let path = dir.join("hachi.toml");
        fs::write(&path, "before").expect("write");
        let original_gid = fs::metadata(&path).expect("stat").gid();
        let Some(other) = another_group_than(original_gid) else {
            fs::remove_dir_all(&dir).expect("cleanup");
            return; // a user in a single group cannot set up this case
        };
        std::os::unix::fs::chown(&path, None, Some(other)).expect("chgrp to another own group");
        atomic_write(&path, b"after").expect("replace");
        assert_eq!(fs::read_to_string(&path).expect("read"), "after");
        assert_eq!(fs::metadata(&path).expect("stat").gid(), other);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// The ACL entries `ls -led` shows for `path` (every line after the first), exactly as this
    /// host renders their principals.
    #[cfg(target_os = "macos")]
    fn acl_entries(path: &Path) -> Vec<String> {
        let out = std::process::Command::new("/bin/ls")
            .arg("-led")
            .arg(path)
            .output()
            .expect("ls -led");
        assert!(out.status.success(), "ls -led {}", path.display());
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .map(|line| line.trim().to_string())
            .collect()
    }

    #[cfg(target_os = "macos")]
    fn chmod_acl(args: &[&str], path: &Path) {
        let status = std::process::Command::new("/bin/chmod")
            .args(args)
            .arg(path)
            .status()
            .expect("chmod");
        assert!(status.success(), "chmod {args:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_replaced_file_keeps_its_acl_and_never_gains_an_inherited_one() {
        let dir = scratch("acl");
        // A file with an explicit ACL entry, one that denies writing even to its owner, keeps
        // exactly the entries it had. They are compared as this host renders them, whatever
        // name (or UUID) it shows for the principal.
        let with_acl = dir.join("with-acl.toml");
        fs::write(&with_acl, "before").expect("write");
        chmod_acl(&["+a", "group:everyone deny write"], &with_acl);
        let before = acl_entries(&with_acl);
        assert_eq!(before.len(), 1, "{before:?}");
        assert!(before[0].contains("deny write"), "{before:?}");
        atomic_write(&with_acl, b"after").expect("replace");
        assert_eq!(fs::read_to_string(&with_acl).expect("read"), "after");
        assert_eq!(acl_entries(&with_acl), before);

        // A directory whose ACL is inherited by new files: a file without an ACL stays without.
        let inheriting = dir.join("inheriting");
        fs::create_dir_all(&inheriting).expect("mkdir");
        let plain = inheriting.join("plain.toml");
        fs::write(&plain, "before").expect("write");
        chmod_acl(
            &[
                "+a",
                "group:everyone allow read,list,search,file_inherit,directory_inherit",
            ],
            &inheriting,
        );
        let fresh = inheriting.join("fresh.toml");
        fs::write(&fresh, "x").expect("write");
        assert!(
            !acl_entries(&fresh).is_empty(),
            "new files inherit the entry"
        );
        assert!(acl_entries(&plain).is_empty());
        // While the bytes are written, they sit in a private staging directory that inherited
        // nothing from `inheriting`: nobody else can reach them before the access control is
        // copied.
        let held = Dir::open(&inheriting).expect("open");
        let checked = std::cell::Cell::new(false);
        let inspect = |original: &File, replacement: &File| -> io::Result<()> {
            let stages: Vec<PathBuf> = fs::read_dir(&inheriting)
                .expect("list")
                .map(|entry| entry.expect("entry").path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(".hachi-stage-"))
                })
                .collect();
            assert_eq!(stages.len(), 1, "{stages:?}");
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::symlink_metadata(&stages[0])
                .expect("stat")
                .permissions()
                .mode();
            assert_eq!(mode & 0o7777, 0o700, "the staging directory is not private");
            assert!(
                acl_entries(&stages[0]).is_empty(),
                "the staging directory inherited an ACL"
            );
            assert!(acl_entries(&stages[0].join(STAGED_NAME)).is_empty());
            checked.set(true);
            access::copy(original, replacement)
        };
        atomic_write_with(
            &held,
            "plain.toml",
            &mut &b"after"[..],
            &inspect,
            Publication::Normal,
        )
        .expect("replace");
        assert!(checked.get(), "the replacement was never staged");
        assert_eq!(fs::read_to_string(&plain).expect("read"), "after");
        assert!(
            acl_entries(&plain).is_empty(),
            "the replacement widened access: {:?}",
            acl_entries(&plain)
        );
        assert_eq!(
            entries(&inheriting),
            ["fresh.toml", "plain.toml"],
            "the staging directory is removed"
        );
        chmod_acl(&["-N"], &inheriting);
        fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[test]
    fn replacement_bytes_are_staged_in_an_owner_only_directory() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch("stage");
        let path = dir.join("hachi.toml");
        fs::write(&path, "before").expect("write");
        // Others may read the destination directory; the staged bytes must still be out of reach.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let held = Dir::open(&dir).expect("open");
        let inspect = |original: &File, replacement: &File| -> io::Result<()> {
            let stage = fs::read_dir(&dir)
                .expect("list")
                .map(|entry| entry.expect("entry").path())
                .find(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.starts_with(".hachi-stage-"))
                })
                .expect("a staging directory");
            let stage_mode = fs::metadata(&stage).expect("stat").permissions().mode() & 0o7777;
            assert_eq!(stage_mode, 0o700);
            let staged = replacement.metadata().expect("stat").permissions().mode() & 0o777;
            assert_eq!(
                staged & 0o077,
                0,
                "the staged file is readable by others: {staged:o}"
            );
            access::copy(original, replacement)
        };
        atomic_write_with(
            &held,
            "hachi.toml",
            &mut &b"after"[..],
            &inspect,
            Publication::Normal,
        )
        .expect("replace");
        assert_eq!(fs::read_to_string(&path).expect("read"), "after");
        assert_eq!(
            fs::metadata(&path).expect("stat").permissions().mode() & 0o7777,
            0o600
        );
        assert_eq!(entries(&dir), ["hachi.toml"]);
        fs::remove_dir_all(&dir).expect("cleanup");
    }
}
