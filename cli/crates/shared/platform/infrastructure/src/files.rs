//! Path-based permission probes and regular lock files.

use std::fs::{self, File, OpenOptions};
use std::path::Path;

/// Whether an existing path has write permissions and, on Unix, allows this user to write.
/// A hint for deciding whether to attempt work, never authorization for a later open.
/// Never opens any file for writing and never creates any file.
pub fn path_is_writable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.permissions().readonly() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let Ok(cstr) = CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: cstr is a valid NUL-terminated path; access(2) performs a read-only permission check.
        unsafe { libc::access(cstr.as_ptr(), libc::W_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Open the lock file at `path` for locking: read-write, creating it if needed, when `writable`,
/// otherwise read-only (which still carries a shared lock).
///
/// A symlink is never followed. On Unix the file is opened without blocking
/// (`O_NOFOLLOW | O_NONBLOCK`) and must then be a regular file on the opened descriptor, so a
/// FIFO, device or socket at the lock path is refused before any lock call could block on it.
pub fn open_lock_file(path: &Path, writable: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    if writable {
        options.write(true).create(true).truncate(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: open a symlink itself, never its target.
        options.custom_flags(0x0020_0000);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use crate::publication::temp_name;

    use super::*;

    #[test]
    fn a_read_only_lock_never_creates_and_a_writable_one_never_truncates() {
        let path = std::env::temp_dir().join(temp_name("lock"));
        assert!(!path_is_writable(&path));
        assert_eq!(
            open_lock_file(&path, false).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
        fs::write(&path, b"existing").expect("create lock");
        drop(open_lock_file(&path, true).expect("writable lock"));
        assert_eq!(fs::read(&path).expect("contents"), b"existing");
        fs::remove_file(path).expect("cleanup");
    }
}
