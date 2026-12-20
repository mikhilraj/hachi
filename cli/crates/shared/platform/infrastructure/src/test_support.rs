//! Unix fixtures for testing file-system errors without leaking platform constants.

/// Low-level signal and socket fixtures share the platform owner's bindings.
pub use libc;

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub fn is_root() -> bool {
    // SAFETY: reads the effective user ID only.
    unsafe { libc::geteuid() == 0 }
}

pub fn create_fifo(path: &Path, mode: u16) -> io::Result<()> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // mode_t is wider than u16 on some Unix targets.
    // SAFETY: path remains a valid NUL-terminated string for the call.
    if unsafe { libc::mkfifo(path.as_ptr(), mode as libc::mode_t) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn device_io_error() -> io::Error {
    io::Error::from_raw_os_error(libc::EIO)
}

pub fn open_file_limit_error() -> io::Error {
    io::Error::from_raw_os_error(libc::EMFILE)
}
