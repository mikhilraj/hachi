//! Resolve and lock a consumer destination before publishing its starter files.
mod journal;

use crate::{
    cache::ensure_cached,
    destination::lock_init_destination,
    pin::{
        HachiPin, absolutize_path, config_dir_name, local_path_override, read_manifest_at,
        stack_version_in_dir,
    },
};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::dir::{Dir, EntryKind};
use shared_stack_domain::pin::{
    DEFAULT_STACK_REPO, ENV_LOCAL_PATH, MANIFEST_FILE_NAME, validate_repo_url, validate_version_ref,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// A published pin. Cleanup warnings are non-fatal and only exist after commit.
#[must_use]
pub struct Initialization {
    pub manifest: PathBuf,
    pub pin: HachiPin,
    pub copied_files: usize,
    pub skipped_files: usize,
    pub warnings: Vec<String>,
}

/// Marker written inside the config directory before the first template of an `init` and
/// removed only after its pin is published. Its presence without a completed pin means an
/// earlier `init` ended (for example on a termination signal, which runs no rollback) with
/// templates that may be partial, so a later plain `init` must not preserve them silently.
const INIT_IN_PROGRESS_FILE_NAME: &str = ".hachi-init-incomplete";

/// Default pinned tag written by `hachi init` when `--version` is not supplied.
pub fn default_init_version() -> String {
    format!("v{}", env!("CARGO_PKG_VERSION"))
}

/// Initialize `hachi.toml` and starter `config/` + `product/` templates.
///
/// The templates are read from the stack through directory handles (for a cached pin, the very
/// tree whose digest the pin records), each file from a descriptor verified to be a regular
/// file, never by path. The destination is written the same way: the repository directory is
/// opened once, and every directory below it is opened (or created) relative to its held parent,
/// with every file created and renamed into place relative to its held directory (see
/// [`publish_in`](shared_platform_infrastructure::publication::publish_in)).
pub fn initialize(
    repo_dir: &Path,
    version: Option<String>,
    repo_url: Option<String>,
    force: bool,
    offline: bool,
) -> Result<Initialization> {
    // Do NOT walk upward into an enclosing parent git repo during `init`: initialize the exact
    // target directory requested by the caller.
    let abs_target = absolutize_path(repo_dir)?;
    let repo_root = if fs::symlink_metadata(&abs_target).is_ok() {
        fs::canonicalize(&abs_target).map_err(|e| HachiError::io(&abs_target, e))?
    } else {
        abs_target
    };
    let config_name = config_dir_name(&repo_root);
    let manifest_shown = repo_root.join(config_name).join(MANIFEST_FILE_NAME);

    // A symlink or other non-regular entry at the manifest path is refused even with `--force`.
    // This early check only avoids a needless fetch; it is repeated under the init lock below.
    if fs::symlink_metadata(&repo_root).is_ok() {
        let repo = Dir::open(&repo_root)?;
        if manifest_exists_for_init(&repo, config_name, force)? && !force {
            return Err(HachiError::AlreadyExists(format!(
                "{} already exists (pass --force to overwrite)",
                manifest_shown.display()
            )));
        }
    }

    let repo_str = validate_repo_url(&repo_url.unwrap_or_else(|| DEFAULT_STACK_REPO.to_string()))?;

    // A cached stack's lease is kept until the templates are copied, so the tree they come from
    // is exactly the one whose digest the pin records.
    let (stack, pin, _lease) = if let Some(local) = local_path_override() {
        let local_abs = absolutize_path(&local)?;
        let local_path = fs::canonicalize(&local_abs).map_err(|_| {
            HachiError::NotFound(format!(
                "{ENV_LOCAL_PATH}='{}' does not exist",
                local.display()
            ))
        })?;
        let stack = Dir::open(&local_path)?;
        if stack.open_dir("_cross_target")?.is_none() {
            return Err(HachiError::InvalidManifest(format!(
                "{ENV_LOCAL_PATH}='{}' is missing _cross_target/",
                local_path.display()
            )));
        }
        let ver_raw = version.unwrap_or_else(|| {
            stack_version_in_dir(&stack)
                .map(|v| format!("v{v}"))
                .unwrap_or_else(default_init_version)
        });
        let ver = validate_version_ref(&ver_raw)?;
        let pin = HachiPin {
            repo: repo_str,
            version: ver,
            sha256: None,
        };
        (stack, pin, None)
    } else {
        let ver = validate_version_ref(&version.unwrap_or_else(default_init_version))?;
        let probe_pin = HachiPin {
            repo: repo_str.clone(),
            version: ver.clone(),
            sha256: None,
        };
        let cached = ensure_cached(&probe_pin, offline)?;
        let pin = HachiPin {
            repo: repo_str,
            version: ver,
            sha256: Some(cached.meta.sha256),
        };
        (
            cached.lease.stack_dir().try_clone()?,
            pin,
            Some(cached.lease),
        )
    };

    // Validate template directories exist before mutating the repository.
    let mut template_sources = Vec::new();
    for layer in ["config", "product"] {
        let src = stack.walk(&["templates", layer])?.ok_or_else(|| {
            HachiError::NotFound(format!(
                "stack templates missing directory {}",
                stack.path().join("templates").join(layer).display()
            ))
        })?;
        template_sources.push((layer, src));
    }

    if !repo_root.exists() {
        fs::create_dir_all(&repo_root).map_err(|e| HachiError::io(&repo_root, e))?;
    }
    let repo = Dir::open(&repo_root)?;
    // From here to the pin's publication, one `init` at a time owns this destination: two runs
    // (for example of two versions) would otherwise both pass the manifest check and mix their
    // templates under one pin. The check is repeated under the lock.
    let _init_lock = lock_init_destination(&repo, &repo_root)?;
    if config_name != config_dir_name(&repo_root) {
        return Err(HachiError::InvalidManifest(
            "configuration directory changed during init".into(),
        ));
    }
    if manifest_exists_for_init(&repo, config_name, force)? && !force {
        return Err(HachiError::AlreadyExists(format!(
            "{} already exists (another `hachi init` published it first; pass --force to overwrite)",
            manifest_shown.display()
        )));
    }
    // An `init` that ended on a termination signal runs no rollback and leaves its marker
    // behind. Preserving whatever templates it managed to write would mix its version's files
    // with this run's under this run's pin, so a plain retry refuses instead.
    refuse_incomplete_init(&repo, force)?;

    journal::install(repo, config_name, template_sources, pin, force)
}

/// Check an existing init destination, parsing it only when its contents must be preserved.
fn manifest_exists_for_init(repo: &Dir, config_name: &str, force: bool) -> Result<bool> {
    let Some(config) = repo.open_dir(config_name)? else {
        return Ok(false);
    };
    if !force {
        return Ok(read_manifest_at(&config, MANIFEST_FILE_NAME)?.is_some());
    }
    let path = config.path().join(MANIFEST_FILE_NAME);
    match config.kind(MANIFEST_FILE_NAME)? {
        None => Ok(false),
        Some(EntryKind::File) => Ok(true),
        Some(EntryKind::Symlink) => Err(HachiError::PathEscape(format!(
            "refusing to overwrite symlinked manifest '{}'",
            path.display()
        ))),
        Some(EntryKind::Dir | EntryKind::Other) => Err(HachiError::InvalidManifest(format!(
            "{} exists but is not a regular file",
            path.display()
        ))),
    }
}

/// Refuse a plain `init` over the leftovers of one that never finished (see
/// [`INIT_IN_PROGRESS_FILE_NAME`]). With `force` every staged template is rewritten, so a
/// leftover marker is the recovery path rather than a refusal.
fn refuse_incomplete_init(repo: &Dir, force: bool) -> Result<()> {
    let Some(config) = repo.open_dir(config_dir_name(repo.path()))? else {
        return Ok(());
    };
    let path = config.path().join(INIT_IN_PROGRESS_FILE_NAME);
    match config.kind(INIT_IN_PROGRESS_FILE_NAME)? {
        None => Ok(()),
        Some(EntryKind::File) if force => Ok(()),
        Some(EntryKind::File) => Err(HachiError::InvalidManifest(format!(
            "a previous `hachi init` did not finish ({} is present). Review the incomplete templates and rerun `hachi init --force` to overwrite them",
            path.display()
        ))),
        Some(EntryKind::Symlink) => Err(HachiError::PathEscape(format!(
            "refusing to treat symlinked initialization marker '{}' as an incomplete `hachi init`",
            path.display()
        ))),
        Some(EntryKind::Dir | EntryKind::Other) => Err(HachiError::InvalidManifest(format!(
            "{} exists but is not a regular file",
            path.display()
        ))),
    }
}
