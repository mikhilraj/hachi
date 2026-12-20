//! Both pin writers serialize on the destination, regardless of their cache path.
use shared_kernel_domain::error::Result;
use shared_platform_infrastructure::dir::Dir;
use std::{fs, path::Path};
#[cfg(not(unix))]
use {crate::pin::config_dir_name, shared_kernel_domain::error::HachiError};

/// The exclusive lock that serializes `hachi init` runs on one destination.
#[cfg(unix)]
pub(super) type InitLock = fs::File;
#[cfg(not(unix))]
pub(super) type InitLock = crate::cache::OsLockGuard;

/// The lock file that serializes `hachi init` runs on platforms that cannot lock a directory,
/// kept inside the destination's configuration directory.
#[cfg(not(unix))]
const INIT_LOCK_FILE_NAME: &str = ".hachi-init.lock";

/// Take the [`InitLock`] for the destination opened as `repo` (at `repo_root`); it is released
/// when dropped (or when the process ends).
///
/// The lock lives at the destination, so every `init` of one directory takes the same lock,
/// whatever cache directory (`HACHI_CACHE_DIR`) each caller uses. On Unix the destination
/// directory itself is locked (`flock` on a new open of the held directory), so nothing is
/// written into the repository. Other platforms cannot lock a directory: there a persistent lock
/// file, `.hachi-init.lock`, is created in the destination and locked.
pub(super) fn lock_init_destination(repo: &Dir, repo_root: &Path) -> Result<InitLock> {
    #[cfg(unix)]
    {
        let _ = repo_root;
        repo.lock_exclusive()
    }
    #[cfg(not(unix))]
    {
        let _ = repo;
        let config_name = config_dir_name(repo_root);
        let cfg_dir = crate::pin::confine_repo_subpath(repo_root, &[config_name])?;
        fs::create_dir_all(&cfg_dir).map_err(|e| HachiError::io(&cfg_dir, e))?;
        let lock_path =
            crate::pin::confine_repo_subpath(repo_root, &[config_name, INIT_LOCK_FILE_NAME])?;
        crate::cache::lock_file_exclusive(&lock_path)
    }
}
