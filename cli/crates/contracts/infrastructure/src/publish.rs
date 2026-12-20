//! Stage both the neutral lock and cache, then publish together with rollback.
use contracts_domain::{CONTRACTS_STAGE, NEUTRAL_CACHE_DIR, NEUTRAL_LOCK_FILE};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::publication::replace_file;
use std::{
    fs,
    path::{Path, PathBuf},
};
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).map_err(|source| HachiError::Io {
        path: dst.to_path_buf(),
        source,
    })?;
    for entry in fs::read_dir(src).map_err(|source| HachiError::Io {
        path: src.to_path_buf(),
        source,
    })? {
        let entry = entry.map_err(|source| HachiError::Io {
            path: src.to_path_buf(),
            source,
        })?;
        let ty = entry.file_type().map_err(|source| HachiError::Io {
            path: entry.path(),
            source,
        })?;
        if ty.is_symlink() {
            return Err(HachiError::PathEscape(format!(
                "refusing symlink during contract sync: {}",
                entry.path().display()
            )));
        }
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), &target).map_err(|source| HachiError::Io {
                path: target,
                source,
            })?;
        }
    }
    Ok(())
}

// Keep the previous cache until both the complete staged tree and the requested
// neutral lock are in place. Never copy a local override into or over itself.
pub(crate) fn publish_sync(
    root: &Path,
    sources: &[(&Path, PathBuf)],
    lock_json: Option<&str>,
) -> Result<()> {
    let root = root.canonicalize().map_err(|e| HachiError::io(root, e))?;
    let cache = root.join(NEUTRAL_CACHE_DIR);
    let stage = root.join(CONTRACTS_STAGE);
    let next = stage.join("next");
    let previous = stage.join("previous");
    let staged_lock = stage.join(NEUTRAL_LOCK_FILE);
    let lock = root.join(NEUTRAL_LOCK_FILE);
    let sync = !sources.is_empty();
    if sync && (cache.is_symlink() || (cache.exists() && !cache.is_dir())) {
        return Err(HachiError::InvalidArgument(format!(
            "expected an owned cache directory at {}",
            cache.display()
        )));
    }
    for (src, _) in sources {
        let source = src.canonicalize().map_err(|e| HachiError::io(src, e))?;
        if source.starts_with(&cache) || cache.starts_with(&source) || stage.starts_with(&source) {
            return Err(HachiError::InvalidArgument(format!(
                "bundle source {} overlaps sync destination {}",
                source.display(),
                cache.display()
            )));
        }
    }
    // Exclusive creation also leaves an interrupted sync's backup available for recovery.
    fs::create_dir(&stage).map_err(|e| HachiError::io(&stage, e))?;
    let mut backed_up = false;
    let mut installed = false;
    let mut publish = || -> Result<()> {
        if let Some(json) = lock_json {
            fs::write(&staged_lock, json).map_err(|e| HachiError::io(&staged_lock, e))?;
        }
        for (src, suffix) in sources {
            copy_dir_recursive(src, &next.join(suffix))?;
        }
        if sync {
            if cache.try_exists().map_err(|e| HachiError::io(&cache, e))? {
                fs::rename(&cache, &previous).map_err(|e| HachiError::io(&cache, e))?;
                backed_up = true;
            }
            fs::rename(&next, &cache).map_err(|e| HachiError::io(&cache, e))?;
            installed = true;
        }
        if lock_json.is_some() {
            replace_file(&staged_lock, &lock).map_err(|e| HachiError::io(&lock, e))?;
        }
        Ok(())
    };
    let result = publish();
    if result.is_err() && sync {
        // If recovery itself fails, retain the staging directory and its original tree.
        if installed {
            fs::rename(&cache, &next).map_err(|e| HachiError::io(&cache, e))?;
        }
        if backed_up {
            fs::rename(&previous, &cache).map_err(|e| HachiError::io(&previous, e))?;
        }
    }
    let _ = fs::remove_dir_all(&stage);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared_platform_infrastructure::publication::temp_name;

    #[test]
    fn lock_replacement_failure_restores_the_previous_cache() {
        // Exercise the publisher directly as if a directory appeared after preflight.
        let root = std::env::temp_dir().join(temp_name("lock-rollback"));
        let cache = root.join(NEUTRAL_CACHE_DIR);
        let source = root.join("source");
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir(&source).unwrap();
        fs::create_dir(root.join(NEUTRAL_LOCK_FILE)).unwrap();
        fs::write(cache.join("old"), b"previous").unwrap();
        fs::write(source.join("new"), b"replacement").unwrap();
        let error = publish_sync(&root, &[(&source, "contract".into())], Some("{}")).unwrap_err();
        assert!(error.to_string().contains(NEUTRAL_LOCK_FILE), "{error}");
        assert_eq!(fs::read(cache.join("old")).unwrap(), b"previous");
        assert!(!cache.join("contract").exists());
        assert!(root.join(NEUTRAL_LOCK_FILE).is_dir());
        assert!(!root.join(CONTRACTS_STAGE).exists());
        fs::remove_dir_all(&root).unwrap();
    }
}
