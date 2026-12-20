//! Upgrade a held consumer manifest and retain the verified entry for its optional check.
use crate::{
    cache::{CachedEntry, ensure_cached, ensure_cached_with},
    destination::lock_init_destination,
    pin::{
        HachiPin, config_dir_name, discover_repo_root, read_manifest_at, read_manifest_document_at,
        read_text_capped, stack_version_in_dir, write_manifest_preserving_in,
    },
    resolution::{ResolvedStack, resolved_from_cached},
};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::Dir;
use shared_stack_application::upgrade::{previous_version, published_digest};
use shared_stack_domain::{
    pin::{MANIFEST_FILE_NAME, normalize_sha256, validate_version_ref},
    release::{SemVer, parse_numeric_version, parse_release_tag, upgrade_notes_between},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Safety cap when reading a stack's `STACK.md` for upgrade notes.
const MAX_STACK_MD_BYTES: u64 = 2 * 1024 * 1024;

/// Read-only report data and the exact handles used for publication. Missing
/// sections mean an unreadable STACK.md, distinct from an empty list of matches.
#[must_use]
pub struct Upgrade {
    pub manifest: PathBuf,
    pub previous_ref: String,
    pub previous_version: Option<SemVer>,
    pub new_version: Option<SemVer>,
    pub sections: Option<Vec<String>>,
    new_pin: HachiPin,
    repo_root: PathBuf,
    cached: CachedEntry,
    config: Dir,
}

impl Upgrade {
    pub fn pin(&self) -> &HachiPin {
        &self.new_pin
    }

    /// Do not rediscover the pin after publication. A concurrent writer may
    /// already have published a different stack by the time output is printed.
    pub fn into_stack(self) -> Result<ResolvedStack> {
        resolved_from_cached(
            &self.repo_root,
            &self.new_pin,
            self.cached,
            Some(Arc::new(self.config)),
        )
    }
}

/// Verify the requested stack and publish its pin under the destination lock.
///
/// Open the config directory without following a symlink, then revalidate
/// its identity and the original pin under the same lock taken by initialization.
pub fn upgrade(
    repo_dir: &Path,
    target_version: &str,
    explicit_sha256: Option<&str>,
    offline: bool,
) -> Result<Upgrade> {
    let repo_root = discover_repo_root(repo_dir)?;
    let config_name = config_dir_name(&repo_root);
    let manifest_shown = repo_root.join(config_name).join(MANIFEST_FILE_NAME);
    let not_found = || {
        HachiError::NotFound(format!(
            "cannot upgrade: {} does not exist (legacy subtree repos should migrate via `hachi init`)",
            manifest_shown.display()
        ))
    };
    let repo = Dir::open(&repo_root)?;
    let config = repo.open_dir(config_name)?.ok_or_else(not_found)?;
    let old_pin = read_manifest_at(&config, MANIFEST_FILE_NAME)?.ok_or_else(not_found)?;
    // Inspect the previously pinned stack directly (ignoring HACHI_LOCAL_PATH) so local dev
    // overrides never mask the real previous version when computing upgrade notes.

    let old_version = previous_version(&old_pin.version, offline, |access| {
        let entry = ensure_cached_with(&old_pin, access)?;
        Ok(stack_md_version(entry.lease.stack_dir()))
    });

    // Only an omitted `--sha256` means "no expected digest": an empty one (an unset CI variable)
    // fails instead of silently disabling the check.
    let requested_sha = explicit_sha256.map(normalize_sha256).transpose()?;

    let clean_target = validate_version_ref(target_version)?;
    let candidate_pin = HachiPin {
        repo: old_pin.repo.clone(),
        version: clean_target,
        sha256: requested_sha,
    };

    // Fetch and verify before mutating hachi.toml so a bad version leaves the repo untouched.
    let cached = ensure_cached(&candidate_pin, offline)?;
    let new_pin = HachiPin {
        sha256: published_digest(
            old_pin.sha256.as_deref(),
            candidate_pin.sha256.as_deref(),
            &cached.meta.sha256,
        ),
        ..candidate_pin
    };
    let config = {
        // The pin is replaced under the destination lock `hachi init` takes (see
        // `lock_init_destination`), and only while it is still the pin read before the fetch:
        // otherwise this upgrade would undo the pin (and the templates) another `hachi init` or
        // `hachi upgrade` published meanwhile.
        let _lock = lock_init_destination(&repo, &repo_root)?;
        // The configuration directory opened before the fetch may have been moved away and a new
        // one put in its place while this upgrade waited for the lock. Open it again from the held
        // repository and check that it is still the directory the pin was read from; writing the
        // pin through the old handle would report success while the repository's current
        // config directory kept its own pin.
        let current = repo.open_dir(config_name)?.ok_or_else(|| {
            HachiError::InvalidManifest(format!(
                "{} disappeared while `hachi upgrade` fetched '{}'; nothing was written: rerun `hachi upgrade` against the pin now in place",
                manifest_shown.display(),
                new_pin.version
            ))
        })?;
        if !config.is_same_dir(&current)? {
            return Err(HachiError::InvalidManifest(format!(
                "{} was replaced while `hachi upgrade` fetched '{}' (the configuration directory is no longer the one the pin was read from); nothing was written: rerun `hachi upgrade` against the pin now in place",
                manifest_shown.display(),
                new_pin.version
            )));
        }
        let changed = || {
            HachiError::InvalidManifest(format!(
                "{} changed while `hachi upgrade` fetched '{}' (another `hachi init` or `hachi upgrade` wrote it); nothing was written: rerun `hachi upgrade` against the pin now in place",
                manifest_shown.display(),
                new_pin.version
            ))
        };
        let Some(current_manifest) = read_manifest_document_at(&current, MANIFEST_FILE_NAME)?
        else {
            return Err(changed());
        };
        if current_manifest.pin != old_pin {
            return Err(changed());
        }
        // Only the pin's own keys are rewritten: every other key and table the manifest holds
        // (`[hachi].owner`, `[automation]`, ...) is kept as it was read under the lock.
        write_manifest_preserving_in(
            &current,
            MANIFEST_FILE_NAME,
            &new_pin,
            &current_manifest.document,
        )?;
        current
    };

    let new_version =
        stack_md_version(cached.lease.stack_dir()).or_else(|| parse_release_tag(&new_pin.version));
    let sections = read_stack_md(cached.lease.stack_dir())
        .map(|md| upgrade_notes_between(&md, old_version, new_version));
    Ok(Upgrade {
        manifest: manifest_shown,
        previous_ref: old_pin.version,
        previous_version: old_version,
        new_version,
        sections,
        new_pin,
        repo_root,
        cached,
        config,
    })
}

/// The `Stack version X.Y.Z` the opened stack root `stack` declares in its `STACK.md`.
fn stack_md_version(stack: &Dir) -> Option<SemVer> {
    stack_version_in_dir(stack).and_then(|v| parse_numeric_version(&v))
}

/// The text of the `STACK.md` in the opened stack root `stack`, if it has a readable one.
fn read_stack_md(stack: &Dir) -> Option<String> {
    let (file, len) = stack.open_file("STACK.md").ok()??;
    read_text_capped(
        file,
        len,
        &stack.path().join("STACK.md"),
        MAX_STACK_MD_BYTES,
    )
    .ok()
}
