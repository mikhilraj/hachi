//! Resolve through held repository handles and keep verified cache leases alive.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use shared_kernel_domain::error::Result;
use shared_platform_infrastructure::dir::Dir;
use shared_serialization_infrastructure::serde::{Deserialize, Serialize};
use shared_stack_application::resolution::{self, CacheAccess, Resolution, Sources};
use shared_stack_domain::pin::{MANIFEST_FILE_NAME, PinSpec};

use crate::cache::{CacheLease, CachedEntry, ensure_cached_with};
use crate::pin::{self, HachiPin, stack_version_in_dir};

/// How a consumer repository resolves its stack tree.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
#[serde(rename_all = "kebab-case")]
pub enum ResolutionMode {
    LocalOverride,
    CachedPin,
    LegacySubtree,
}

/// Fully resolved stack and consumer repository locations.
#[derive(Debug, Clone)]
pub struct ResolvedStack {
    pub repo_root: PathBuf,
    pub app_root: PathBuf,
    pub stack_root: PathBuf,
    pub mode: ResolutionMode,
    pub version: String,
    pub repo_url: Option<String>,
    pub sha256: Option<String>,
    /// Parent of `stack/` inside the shared cache (e.g. `~/.cache/hachi/<key>/`),
    /// enabling `--config-root` fallback for older stack releases prior to `--stack-root`.
    pub cache_version_dir: Option<PathBuf>,
    /// For a cached pin, the lease that keeps the verified cache entry in place (its shared lock
    /// and opened `stack/` directory) until this resolution, and every clone, is dropped.
    pub cache_lease: Option<CacheLease>,
    /// `app_root` as opened once while resolving: every product and configuration read goes
    /// through this handle. `None` when the repository has no config directory.
    app_dir: Option<Arc<Dir>>,
    /// `stack_root` as opened while resolving (for a cached pin, the verified `stack/` directory
    /// of its lease): every stack read goes through this handle.
    stack_dir: Arc<Dir>,
}

impl ResolvedStack {
    /// A local example or standalone checkout already opened by the caller.
    /// There is no cache entry or digest associated with these handles.
    pub fn from_local(repo_root: PathBuf, app_root: PathBuf, app: Option<Dir>, stack: Dir) -> Self {
        let version = stack_version_in_dir(&stack).unwrap_or_else(|| "local".to_owned());
        Self {
            repo_root,
            app_root,
            stack_root: stack.path().to_owned(),
            mode: ResolutionMode::LocalOverride,
            version,
            repo_url: None,
            sha256: None,
            cache_version_dir: None,
            cache_lease: None,
            app_dir: app.map(Arc::new),
            stack_dir: Arc::new(stack),
        }
    }

    pub fn app_dir(&self) -> Option<&Dir> {
        self.app_dir.as_deref()
    }

    pub fn stack_dir(&self) -> &Dir {
        &self.stack_dir
    }

    /// Choose a single named example under the same verified stack and lease.
    pub fn select_example(&mut self, name: &str) -> Result<()> {
        let example = self.stack_dir.walk(&["examples", name])?.ok_or_else(|| {
            shared_kernel_domain::error::HachiError::NotFound(format!(
                "missing stack example '{name}'"
            ))
        })?;
        self.app_root = example.path().to_owned();
        self.app_dir = Some(Arc::new(example));
        Ok(())
    }
}

/// A single lookup holds the configuration directory from the first manifest read
/// through any legacy lookup and all later product reads.
struct Repository<'a> {
    root: &'a Path,
    config: Option<Dir>,
}

impl<'a> Repository<'a> {
    fn open(root: &'a Path) -> Result<Self> {
        let repo = Dir::open(root)?;
        let config = pin::open_config_dir(&repo)?.map(|(_, dir)| dir);
        Ok(Self { root, config })
    }
}

impl Sources for Repository<'_> {
    type Tree = Dir;
    type Cached = (HachiPin, CachedEntry);

    fn manifest(&self) -> Result<Option<PinSpec>> {
        match &self.config {
            Some(config) => Ok(pin::read_spec_at(config, MANIFEST_FILE_NAME)?.map(|(pin, _)| pin)),
            None => Ok(None),
        }
    }

    fn local_override(&self) -> Result<Option<PathBuf>> {
        pin::local_path_override()
            .as_deref()
            .map(pin::absolutize_path)
            .transpose()
    }

    fn canonical_local(&self, path: &Path) -> Option<PathBuf> {
        fs::canonicalize(path).ok()
    }

    fn open_local(&self, path: &Path) -> Result<Dir> {
        Dir::open(path)
    }

    fn legacy(&self) -> Result<Option<Dir>> {
        match &self.config {
            Some(config) => config.open_dir("stack"),
            None => Ok(None),
        }
    }

    fn has_stack_marker(&self, stack: &Dir) -> Result<bool> {
        Ok(stack.open_dir("_cross_target")?.is_some())
    }

    fn stack_version(&self, stack: &Dir) -> Option<String> {
        stack_version_in_dir(stack)
    }

    fn cached(&self, pin: PinSpec, access: CacheAccess) -> Result<Self::Cached> {
        let pin = HachiPin::from(pin);
        let cached = ensure_cached_with(&pin, access)?;
        Ok((pin, cached))
    }

    fn config_path(&self) -> PathBuf {
        pin::resolve_config_dir(self.root)
    }
}

/// Resolve a consumer repository's active stack tree (honoring `HACHI_LOCAL_PATH`,
/// `hachi.toml`, and legacy `stack/`).
///
/// The resolution retains the selected configuration directory for later product reads and
/// the verified stack directory for stack reads. Neither needs to be reopened by path.
pub fn resolve_stack(repo_root: &Path, offline_flag: bool) -> Result<ResolvedStack> {
    let access = CacheAccess::from_offline_flag(offline_flag);
    resolve_stack_with(repo_root, access)
}

/// Require an existing verified pin and lock. Even an offline lookup would otherwise
/// create a missing lock file in the stack cache.
pub fn resolve_stack_read_only(repo_root: &Path) -> Result<ResolvedStack> {
    resolve_stack_with(repo_root, CacheAccess::ReadOnly)
}

// Keep the caller's spelling of the repo root (for example /tmp on macOS).
// The directory handle's diagnostic path canonicalizes the parent.
fn app_path(repo_root: &Path, config: Option<&Dir>) -> PathBuf {
    match config.and_then(|dir| dir.path().file_name()) {
        Some(name) => repo_root.join(name),
        None => pin::resolve_config_dir(repo_root),
    }
}

fn resolve_stack_with(repo_root: &Path, access: CacheAccess) -> Result<ResolvedStack> {
    let sources = Repository::open(repo_root)?;
    let choice = resolution::resolve(&sources, repo_root, access)?;
    let app_dir = sources.config.map(Arc::new);
    let (stack, mode, version, repo_url) = match choice {
        Resolution::Local {
            tree,
            version,
            repo_url,
        } => (tree, ResolutionMode::LocalOverride, version, repo_url),
        Resolution::Legacy { tree, version } => {
            (tree, ResolutionMode::LegacySubtree, version, None)
        }
        Resolution::Cached((pin, cached)) => {
            return resolved_from_cached(repo_root, &pin, cached, app_dir);
        }
    };
    Ok(ResolvedStack {
        repo_root: repo_root.to_path_buf(),
        app_root: app_path(repo_root, app_dir.as_deref()),
        stack_root: stack.path().to_owned(),
        mode,
        version,
        repo_url,
        sha256: None,
        cache_version_dir: None,
        cache_lease: None,
        app_dir,
        stack_dir: Arc::new(stack),
    })
}

/// The resolved stack of the consumer repository `repo_root` pinned by `pin`, served from the
/// verified cache entry `cached`, whose lease it keeps until its last use. `app_dir` is the
/// repository's configuration directory as already opened, if any.
pub fn resolved_from_cached(
    repo_root: &Path,
    pin: &HachiPin,
    cached: CachedEntry,
    app_dir: Option<Arc<Dir>>,
) -> Result<ResolvedStack> {
    let stack_dir = Arc::new(cached.lease.stack_dir().try_clone()?);
    Ok(ResolvedStack {
        repo_root: repo_root.to_path_buf(),
        app_root: app_path(repo_root, app_dir.as_deref()),
        stack_root: cached.stack_root,
        mode: ResolutionMode::CachedPin,
        version: pin.version.clone(),
        repo_url: Some(pin.repo.clone()),
        sha256: Some(cached.meta.sha256),
        cache_version_dir: Some(cached.version_dir),
        cache_lease: Some(cached.lease),
        app_dir,
        stack_dir,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use shared_platform_infrastructure::publication::temp_name;
    use shared_stack_domain::pin::CONFIG_DIR_NAME;

    use super::*;

    #[test]
    fn manifest_and_legacy_reads_keep_the_opened_config_after_a_rename() {
        let root = std::env::temp_dir().join(temp_name("held-config"));
        let config = root.join(CONFIG_DIR_NAME);
        fs::create_dir_all(config.join("stack/_cross_target")).expect("original stack");
        fs::write(
            config.join(MANIFEST_FILE_NAME),
            "[hachi]\nrepo = 'https://example.org/stack'\nversion = 'original'\n",
        )
        .expect("original pin");
        let sources = Repository::open(&root).expect("open config");
        fs::rename(&config, root.join("previous")).expect("rename");
        fs::create_dir(&config).expect("replacement");
        fs::write(config.join(MANIFEST_FILE_NAME), "invalid").expect("replacement pin");

        let (_, version, _) = sources
            .manifest()
            .expect("manifest")
            .expect("pin")
            .into_parts();
        assert_eq!(version, "original");
        let tree = sources
            .legacy()
            .expect("legacy lookup")
            .expect("original tree");
        assert!(sources.has_stack_marker(&tree).expect("marker lookup"));
        fs::remove_dir_all(root).expect("cleanup");
    }
}
