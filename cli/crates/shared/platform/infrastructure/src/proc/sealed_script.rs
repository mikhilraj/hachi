//! Private temporary copies cleaned up together with supervised children.

use std::env;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use shared_kernel_domain::error::{HachiError, Result};

use super::hold_termination;
#[cfg(unix)]
use super::sealed_script_registry;
use crate::dir::{self, Dir};
use crate::publication::make_private;

/// A private, read-only copy removed on drop and registered for Unix termination cleanup.
pub struct SealedScriptCopy {
    /// The private directory holding the copy.
    dir: PathBuf,
    /// The copy that runs.
    path: PathBuf,
    /// The registry pair that has the termination handler remove `dir` and `path`; `None` when
    /// every pair was taken.
    #[cfg(unix)]
    slot: Option<usize>,
}

impl SealedScriptCopy {
    /// Write the checked script bytes under a single file name in a new owner-only directory.
    pub fn create(name: &str, bytes: &[u8]) -> Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir_name = format!(
            "hachi-gate-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let temp = temp_root()?;
        // Validate before registering either path with the termination handler.
        dir::check_component(name, temp.path())?;
        let dir = temp.path().join(&dir_name);
        let path = dir.join(name);
        // Both paths are registered for the termination handler before either exists, and every
        // entry is created with the termination signals held off. A signal therefore never finds
        // the directory or the copy on disk without its registration, nor a registered path
        // that belongs to anyone else: an entry already at the name makes the creation fail, and
        // both registrations are withdrawn before the signal is handled. Writing the bytes
        // afterwards creates no entry, so it needs no holding off.
        let (sealed, mut copy) = hold_termination(|| -> Result<(Self, File)> {
            #[cfg(unix)]
            let pending = sealed_script_registry::register(&dir, &path);
            let private = temp.create_dir(&dir_name, true)?;
            // From here on, dropping `sealed` removes the directory and then withdraws both
            // registrations.
            let sealed = Self {
                dir,
                path,
                #[cfg(unix)]
                slot: pending.commit(),
            };
            make_private(&private)?;
            let copy = private.create_file(name, true)?;
            Ok((sealed, copy))
        })
        .map_err(|e| HachiError::io(temp.path(), e))??;
        copy.write_all(bytes)
            .and_then(|()| copy.flush())
            .and_then(|()| {
                let mut permissions = copy.metadata()?.permissions();
                permissions.set_readonly(true);
                copy.set_permissions(permissions)
            })
            .map_err(|e| HachiError::io(&sealed.path, e))?;
        Ok(sealed)
    }

    /// The copy stays in place until its owner is dropped.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SealedScriptCopy {
    fn drop(&mut self) {
        // Removed first and unregistered after, with the termination signals held off, so a
        // signal never finds the directory on disk unregistered, nor a registered path that
        // someone else may have created after the removal. If the handler has already begun
        // ending this process, it removes both registered paths itself.
        let _ = hold_termination(|| {
            let _ = dir::remove_tree(&self.dir);
            #[cfg(unix)]
            sealed_script_registry::unregister(self.slot);
        });
    }
}

/// The system's temporary directory, opened. On Unix it is resolved first, so a temporary
/// directory reached through a symlink (`/tmp` on macOS) is opened where it really is.
fn temp_root() -> Result<Dir> {
    let temp = env::temp_dir();
    #[cfg(unix)]
    let temp = std::fs::canonicalize(&temp).map_err(|e| HachiError::io(&temp, e))?;
    Dir::open(&temp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_copy_requires_one_ordinary_name() {
        for name in [
            "",
            "..",
            "../check.py",
            "sub/check.py",
            r"sub\check.py",
            "check.py:stream",
        ] {
            assert!(matches!(
                SealedScriptCopy::create(name, b""),
                Err(HachiError::PathEscape(_))
            ));
        }
    }

    #[test]
    fn unwinding_removes_the_private_copy_and_its_directory() {
        let copy = SealedScriptCopy::create("check.py", b"print()").expect("seal");
        let directory = copy.path().parent().expect("directory").to_owned();
        assert_eq!(std::fs::read(copy.path()).expect("copy"), b"print()");
        let result = std::panic::catch_unwind(move || {
            let _copy = copy;
            panic!("interrupted gate");
        });
        assert!(result.is_err());
        assert_eq!(
            std::fs::symlink_metadata(directory).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    }
}
