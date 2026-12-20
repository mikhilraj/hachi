//! Access control lists (ACLs) on Unix, read and written through open descriptors.
//!
//! macOS file systems keep an extended ACL (`ACL_TYPE_EXTENDED`) beside the permission bits: its
//! `allow` entries grant access whatever the permission bits say. Linux keeps POSIX ACLs
//! (`system.posix_acl_access`, and on a directory `system.posix_acl_default`), whose named
//! entries never grant more than the mask the group permission bits show, so the permission bits
//! alone tell whether anyone may write. Other Unix systems keep no ACL handled here.

pub(crate) use imp::{clear, copy, grants_write};

/// The extended ACL macOS file systems keep (`ACL_TYPE_EXTENDED`), read and written through
/// descriptors and copied exactly: entries the replacement inherited from its directory are
/// replaced by the original's (none when the original has none), and the result is checked.
#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;
    use std::ptr::null_mut;

    /// `ACL_TYPE_EXTENDED` from `<sys/acl.h>`.
    const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;
    /// `ACL_FIRST_ENTRY` and `ACL_NEXT_ENTRY`.
    const ACL_FIRST_ENTRY: c_int = 0;
    const ACL_NEXT_ENTRY: c_int = -1;
    /// The `acl_tag_t` of an entry that allows.
    const ACL_EXTENDED_ALLOW: c_int = 1;
    /// The `acl_flag_t` of an entry that only the children of a directory inherit.
    const ACL_ENTRY_ONLY_INHERIT: c_int = 1 << 8;
    /// Every `acl_perm_t` that changes a file or directory or what it holds: writing or
    /// appending data (on a directory: adding a file or a subdirectory), deleting it or an entry
    /// inside it, and changing its attributes, extended attributes, permissions or owner.
    const WRITE_PERMISSIONS: [c_int; 8] = [
        1 << 2,  // ACL_WRITE_DATA, ACL_ADD_FILE
        1 << 4,  // ACL_DELETE
        1 << 5,  // ACL_APPEND_DATA, ACL_ADD_SUBDIRECTORY
        1 << 6,  // ACL_DELETE_CHILD
        1 << 8,  // ACL_WRITE_ATTRIBUTES
        1 << 10, // ACL_WRITE_EXTATTRIBUTES
        1 << 12, // ACL_WRITE_SECURITY
        1 << 13, // ACL_CHANGE_OWNER
    ];

    unsafe extern "C" {
        fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
        fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_int) -> c_int;
        fn acl_init(count: c_int) -> *mut c_void;
        fn acl_to_text(acl: *mut c_void, len: *mut isize) -> *mut c_char;
        fn acl_free(object: *mut c_void) -> c_int;
        fn acl_get_entry(acl: *mut c_void, entry_id: c_int, entry: *mut *mut c_void) -> c_int;
        fn acl_get_tag_type(entry: *mut c_void, tag: *mut c_int) -> c_int;
        fn acl_get_flagset_np(object: *mut c_void, flags: *mut *mut c_void) -> c_int;
        fn acl_get_flag_np(flags: *mut c_void, flag: c_int) -> c_int;
        fn acl_get_permset(entry: *mut c_void, permissions: *mut *mut c_void) -> c_int;
        fn acl_get_perm_np(permissions: *mut c_void, permission: c_int) -> c_int;
    }

    /// An ACL owned by this process, freed when dropped.
    struct Acl(*mut c_void);

    impl Drop for Acl {
        fn drop(&mut self) {
            // SAFETY: the ACL was allocated by the ACL library and is freed exactly once.
            unsafe { acl_free(self.0) };
        }
    }

    /// The ACL an ACL library call returned, or its error when it returned null.
    fn owned(raw: *mut c_void) -> io::Result<Acl> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Acl(raw))
        }
    }

    /// A failed ACL read means no ACL only when the file has none or its file system has no
    /// extended ACLs; every other error is preserved.
    fn read_failed(err: io::Error) -> io::Result<Option<Acl>> {
        if matches!(
            err.raw_os_error(),
            Some(libc::ENOENT | libc::ENOTSUP | libc::EOPNOTSUPP)
        ) {
            Ok(None)
        } else {
            Err(err)
        }
    }

    /// The entries of `acl` as text, without the header line; empty for no ACL.
    fn entries(acl: Option<&Acl>) -> io::Result<String> {
        let Some(acl) = acl else {
            return Ok(String::new());
        };
        let mut len: isize = 0;
        // SAFETY: `acl.0` is a valid ACL and `len` a valid out-pointer.
        let text = unsafe { acl_to_text(acl.0, &mut len) };
        if text.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `acl_to_text` returned a NUL-terminated string, freed right after.
        let rendered = unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: the text was allocated by the ACL library and is freed exactly once.
        unsafe { acl_free(text.cast()) };
        Ok(rendered
            .lines()
            .filter(|line| !line.starts_with("!#acl"))
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn of_fd(fd: c_int) -> io::Result<Option<Acl>> {
        // SAFETY: `fd` is an open descriptor.
        owned(unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) })
            .map(Some)
            .or_else(read_failed)
    }

    /// Give the open file or directory `fd` exactly the entries of `wanted` (none for `None`).
    fn set(fd: c_int, wanted: Option<Acl>, wanted_text: &str) -> io::Result<()> {
        let acl = match wanted {
            Some(acl) => acl,
            // SAFETY: `acl_init` has no preconditions; a null result is checked.
            None => owned(unsafe { acl_init(0) })?,
        };
        // SAFETY: `fd` is an open descriptor and `acl.0` a valid ACL.
        if unsafe { acl_set_fd_np(fd, acl.0, ACL_TYPE_EXTENDED) } != 0 {
            return Err(io::Error::last_os_error());
        }
        if entries(of_fd(fd)?.as_ref())? != wanted_text {
            return Err(io::Error::other("the ACL did not take effect"));
        }
        Ok(())
    }

    /// Give `replacement` exactly the ACL entries of `original`.
    pub(crate) fn copy(original: &File, replacement: &File) -> io::Result<()> {
        let wanted = of_fd(original.as_raw_fd())?;
        let wanted_text = entries(wanted.as_ref())?;
        let fd = replacement.as_raw_fd();
        if wanted_text == entries(of_fd(fd)?.as_ref())? {
            return Ok(());
        }
        set(fd, wanted, &wanted_text)
    }

    /// Remove every ACL entry of the open file or directory `fd`.
    pub(crate) fn clear(fd: c_int) -> io::Result<()> {
        if entries(of_fd(fd)?.as_ref())?.is_empty() {
            return Ok(());
        }
        set(fd, None, "")
    }

    /// Whether an entry of the ACL of the open file or directory `fd` allows anyone one of the
    /// [`WRITE_PERMISSIONS`]. An entry only the children of a directory inherit does not apply
    /// to the directory itself and is not counted; a `deny` entry never grants anything. No ACL,
    /// or a file system without extended ACLs, grants nothing beyond the permission bits.
    pub(crate) fn grants_write(fd: c_int) -> io::Result<bool> {
        let Some(acl) = of_fd(fd)? else {
            return Ok(false);
        };
        let failed = |what: &str| {
            let err = io::Error::last_os_error();
            io::Error::new(err.kind(), format!("cannot read the ACL {what}: {err}"))
        };
        let mut which = ACL_FIRST_ENTRY;
        loop {
            let mut entry = null_mut();
            // SAFETY: `acl.0` is a valid ACL and `entry` a valid out-pointer.
            if unsafe { acl_get_entry(acl.0, which, &mut entry) } != 0 {
                // `EINVAL` past the last entry.
                let err = io::Error::last_os_error();
                return if err.raw_os_error() == Some(libc::EINVAL) {
                    Ok(false)
                } else {
                    Err(err)
                };
            }
            which = ACL_NEXT_ENTRY;
            let mut tag: c_int = 0;
            // SAFETY: `entry` is an entry of `acl` and `tag` a valid out-pointer.
            if unsafe { acl_get_tag_type(entry, &mut tag) } != 0 {
                return Err(failed("entry type"));
            }
            if tag != ACL_EXTENDED_ALLOW {
                continue;
            }
            let mut flags = null_mut();
            // SAFETY: `entry` is an entry of `acl` and `flags` a valid out-pointer.
            if unsafe { acl_get_flagset_np(entry, &mut flags) } != 0 {
                return Err(failed("entry flags"));
            }
            // SAFETY: `flags` is the flag set of `entry`.
            match unsafe { acl_get_flag_np(flags, ACL_ENTRY_ONLY_INHERIT) } {
                0 => {}
                1 => continue,
                _ => return Err(failed("entry flags")),
            }
            let mut permissions = null_mut();
            // SAFETY: `entry` is an entry of `acl` and `permissions` a valid out-pointer.
            if unsafe { acl_get_permset(entry, &mut permissions) } != 0 {
                return Err(failed("entry permissions"));
            }
            for permission in WRITE_PERMISSIONS {
                // SAFETY: `permissions` is the permission set of `entry`.
                match unsafe { acl_get_perm_np(permissions, permission) } {
                    0 => {}
                    1 => return Ok(true),
                    _ => return Err(failed("entry permissions")),
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use std::io;

        use super::read_failed;

        #[test]
        fn failed_reads_ignore_only_absent_or_unsupported() {
            for code in [libc::ENOENT, libc::ENOTSUP, libc::EOPNOTSUPP] {
                assert!(matches!(
                    read_failed(io::Error::from_raw_os_error(code)),
                    Ok(None)
                ));
            }
            for code in [libc::EACCES, libc::EBADF] {
                match read_failed(io::Error::from_raw_os_error(code)) {
                    Err(err) => assert_eq!(err.raw_os_error(), Some(code)),
                    Ok(_) => panic!("errno {code} was ignored"),
                }
            }
        }
    }
}

/// The POSIX ACLs (`system.posix_acl_access`, and on directories `system.posix_acl_default`),
/// read and written through descriptors. The access ACL is copied exactly: one the replacement
/// inherited from its directory's default ACL is removed when the original has none.
#[cfg(any(target_os = "linux", target_os = "android"))]
mod imp {
    use std::ffi::{CStr, c_int};
    use std::fs::File;
    use std::io;
    use std::os::fd::AsRawFd;

    const ACCESS_ACL: &CStr = c"system.posix_acl_access";
    const DEFAULT_ACL: &CStr = c"system.posix_acl_default";

    /// No such attribute, or a file system without extended attributes.
    fn absent(err: &io::Error) -> bool {
        err.raw_os_error().is_some_and(|code| {
            code == libc::ENODATA || code == libc::ENOTSUP || code == libc::EOPNOTSUPP
        })
    }

    fn read(original: &File) -> io::Result<Option<Vec<u8>>> {
        let fd = original.as_raw_fd();
        for _ in 0..4 {
            // SAFETY: valid descriptor and name; a null buffer asks for the size.
            let size = unsafe { libc::fgetxattr(fd, ACCESS_ACL.as_ptr(), std::ptr::null_mut(), 0) };
            if size < 0 {
                let err = io::Error::last_os_error();
                return if absent(&err) { Ok(None) } else { Err(err) };
            }
            let mut value = vec![0u8; size.unsigned_abs()];
            // SAFETY: `value` is writable for its whole length.
            let got = unsafe {
                libc::fgetxattr(
                    fd,
                    ACCESS_ACL.as_ptr(),
                    value.as_mut_ptr().cast(),
                    value.len(),
                )
            };
            if got >= 0 {
                value.truncate(got.unsigned_abs());
                return Ok(Some(value));
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::ERANGE) {
                return if absent(&err) { Ok(None) } else { Err(err) };
            }
            // The ACL grew between the two calls: measure it again.
        }
        Err(io::Error::other(
            "the access control list kept changing while it was read",
        ))
    }

    fn remove(fd: c_int, name: &CStr) -> io::Result<()> {
        // SAFETY: valid descriptor and NUL-terminated name.
        if unsafe { libc::fremovexattr(fd, name.as_ptr()) } != 0 {
            let err = io::Error::last_os_error();
            if !absent(&err) {
                return Err(err);
            }
        }
        Ok(())
    }

    /// Give `replacement` exactly the access ACL of `original` (none when it has none).
    pub(crate) fn copy(original: &File, replacement: &File) -> io::Result<()> {
        let fd = replacement.as_raw_fd();
        match read(original)? {
            Some(value) => {
                // SAFETY: valid descriptor and name; `value` is readable for its length.
                let set = unsafe {
                    libc::fsetxattr(
                        fd,
                        ACCESS_ACL.as_ptr(),
                        value.as_ptr().cast(),
                        value.len(),
                        0,
                    )
                };
                if set != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            }
            None => remove(fd, ACCESS_ACL),
        }
    }

    /// Remove the access and default ACLs of the open file or directory `fd`.
    pub(crate) fn clear(fd: c_int) -> io::Result<()> {
        remove(fd, DEFAULT_ACL)?;
        remove(fd, ACCESS_ACL)
    }

    /// Never: a POSIX ACL grants a named user or group no more than the mask, which the group
    /// permission bits show, so the permission bits alone tell whether anyone may write.
    pub(crate) fn grants_write(_fd: c_int) -> io::Result<bool> {
        Ok(false)
    }
}

/// Other Unix systems: no ACL is copied (owner, group and permission bits still are), the mode
/// alone keeps a directory private, and the permission bits alone tell who may write.
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
mod imp {
    use std::ffi::c_int;
    use std::fs::File;
    use std::io;

    pub(crate) fn copy(_original: &File, _replacement: &File) -> io::Result<()> {
        Ok(())
    }

    pub(crate) fn clear(_fd: c_int) -> io::Result<()> {
        Ok(())
    }

    pub(crate) fn grants_write(_fd: c_int) -> io::Result<bool> {
        Ok(false)
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::fs::{self, File};
    use std::os::fd::AsRawFd;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::{clear, grants_write};

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hachi-acl-{label}-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn chmod_acl(entry: &str, path: &Path) {
        let status = Command::new("/bin/chmod")
            .args(["+a", entry])
            .arg(path)
            .status()
            .expect("chmod");
        assert!(status.success(), "chmod +a {entry}");
    }

    fn grants(path: &Path) -> bool {
        let file = File::open(path).expect("open");
        grants_write(file.as_raw_fd()).expect("read the ACL")
    }

    #[test]
    fn only_an_allow_entry_with_a_modifying_right_grants_write() {
        let dir = scratch("grants");
        let file = dir.join("file.toml");
        fs::write(&file, "x").expect("write");
        assert!(!grants(&file), "no ACL at all");
        chmod_acl("group:everyone deny write", &file);
        chmod_acl("group:everyone allow read,readattr", &file);
        assert!(!grants(&file), "a deny entry and a read-only allow entry");
        chmod_acl("group:everyone allow append", &file);
        assert!(grants(&file), "an allow entry that appends");

        let sub = dir.join("sub");
        fs::create_dir(&sub).expect("mkdir");
        chmod_acl(
            "group:everyone allow add_file,file_inherit,only_inherit",
            &sub,
        );
        assert!(!grants(&sub), "an entry only children inherit");
        chmod_acl("group:everyone allow delete_child", &sub);
        assert!(grants(&sub), "an allow entry that deletes entries");

        let opened = File::open(&sub).expect("open");
        clear(opened.as_raw_fd()).expect("clear");
        assert!(!grants(&sub), "a cleared ACL");
        fs::remove_dir_all(&dir).expect("cleanup");
    }
}
