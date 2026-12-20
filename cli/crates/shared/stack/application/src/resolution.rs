//! Select the stack without opening paths, inspecting the environment or acquiring locks here.

use std::path::{Path, PathBuf};

use shared_kernel_domain::error::{HachiError, Result};
use shared_stack_domain::pin::{ENV_LOCAL_PATH, MANIFEST_FILE_NAME, PinSpec};

/// A read-only lookup may not even create a missing lock file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheAccess {
    Normal,
    Offline,
    ReadOnly,
}

impl CacheAccess {
    pub fn from_offline_flag(offline: bool) -> Self {
        if offline { Self::Offline } else { Self::Normal }
    }
}

/// Operations on one repository and its already selected configuration directory.
/// Trees and verified entries are opaque so the adapter can keep their handles alive.
pub trait Sources {
    type Tree;
    type Cached;

    fn manifest(&self) -> Result<Option<PinSpec>>;
    fn local_override(&self) -> Result<Option<PathBuf>>;
    fn canonical_local(&self, path: &Path) -> Option<PathBuf>;
    fn open_local(&self, path: &Path) -> Result<Self::Tree>;
    fn legacy(&self) -> Result<Option<Self::Tree>>;
    fn has_stack_marker(&self, tree: &Self::Tree) -> Result<bool>;
    fn stack_version(&self, tree: &Self::Tree) -> Option<String>;
    fn cached(&self, pin: PinSpec, access: CacheAccess) -> Result<Self::Cached>;
    fn config_path(&self) -> PathBuf;
}

#[derive(Debug)]
pub enum Resolution<T, C> {
    Local {
        tree: T,
        version: String,
        repo_url: Option<String>,
    },
    Cached(C),
    Legacy {
        tree: T,
        version: String,
    },
}

/// Read the manifest first, including when an override is set. An invalid manifest,
/// a broken explicit override or a cache failure must never select a different stack.
pub fn resolve<S: Sources>(
    sources: &S,
    repo_root: &Path,
    access: CacheAccess,
) -> Result<Resolution<S::Tree, S::Cached>> {
    let manifest = sources.manifest()?;
    if let Some(local) = sources.local_override()? {
        let path = sources.canonical_local(&local).ok_or_else(|| {
            HachiError::NotFound(format!(
                "{ENV_LOCAL_PATH} points to '{}' which does not exist",
                local.display()
            ))
        })?;
        let tree = sources.open_local(&path)?;
        if !sources.has_stack_marker(&tree)? {
            return Err(HachiError::InvalidManifest(format!(
                "{ENV_LOCAL_PATH}='{}' is not a valid hachi stack root (missing _cross_target/)",
                path.display()
            )));
        }
        let declared = sources.stack_version(&tree);
        // The digest identifies a cached export, never a working checkout.
        let (version, repo_url) = match manifest {
            Some(pin) => {
                let (repo, version, _) = pin.into_parts();
                (format!("{version}+local"), Some(repo))
            }
            None => (
                declared.map_or_else(|| "local".into(), |v| format!("v{v}+local")),
                None,
            ),
        };
        return Ok(Resolution::Local {
            tree,
            version,
            repo_url,
        });
    }
    if let Some(pin) = manifest {
        return sources.cached(pin, access).map(Resolution::Cached);
    }
    if let Some(tree) = sources.legacy()?
        && sources.has_stack_marker(&tree)?
    {
        let version = sources.stack_version(&tree).map_or_else(
            || "legacy-subtree".into(),
            |v| format!("v{v} (legacy subtree)"),
        );
        return Ok(Resolution::Legacy { tree, version });
    }
    let config = sources.config_path();
    Err(HachiError::NotFound(format!(
        "neither {} nor {}/stack/ found under {}; run `hachi init` to configure this repository",
        config.join(MANIFEST_FILE_NAME).display(),
        config.display(),
        repo_root.display()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Inputs {
        version: Option<&'static str>,
        local: Option<&'static str>,
        legacy: bool,
        declared: Option<&'static str>,
        fail_cache: bool,
    }

    impl Sources for Inputs {
        type Tree = &'static str;
        type Cached = CacheAccess;

        fn manifest(&self) -> Result<Option<PinSpec>> {
            self.version
                .map(|version| {
                    PinSpec::validate("https://example.org/stack", version, Some(&"ab".repeat(32)))
                })
                .transpose()
        }

        fn local_override(&self) -> Result<Option<PathBuf>> {
            Ok(self.local.map(PathBuf::from))
        }

        fn canonical_local(&self, path: &Path) -> Option<PathBuf> {
            (path != Path::new("missing")).then(|| path.to_owned())
        }

        fn open_local(&self, _: &Path) -> Result<Self::Tree> {
            Ok(self.local.unwrap())
        }

        fn legacy(&self) -> Result<Option<Self::Tree>> {
            assert!(self.version.is_none() && self.local.is_none());
            Ok(self.legacy.then_some("vendored"))
        }

        fn has_stack_marker(&self, tree: &Self::Tree) -> Result<bool> {
            Ok(*tree != "invalid")
        }

        fn stack_version(&self, _: &Self::Tree) -> Option<String> {
            self.declared.map(String::from)
        }

        fn cached(&self, pin: PinSpec, access: CacheAccess) -> Result<Self::Cached> {
            assert!(self.local.is_none());
            let (_, version, digest) = pin.into_parts();
            assert_eq!(Some(version.as_str()), self.version);
            assert_eq!(digest, Some("ab".repeat(32)));
            if self.fail_cache {
                Err(HachiError::Cancelled)
            } else {
                Ok(access)
            }
        }

        fn config_path(&self) -> PathBuf {
            ".hachi".into()
        }
    }

    fn select(input: &Inputs) -> Result<Resolution<&'static str, CacheAccess>> {
        resolve(input, Path::new("repo"), CacheAccess::ReadOnly)
    }

    #[test]
    fn local_uses_the_manifest_version_before_the_checkout_version() {
        let mut input = Inputs {
            version: Some("main"),
            local: Some("checkout"),
            declared: Some("1.2.3"),
            legacy: true,
            ..Default::default()
        };
        assert!(
            matches!(select(&input).unwrap(), Resolution::Local {tree: "checkout", version, repo_url: Some(url)} if version == "main+local" && url == "https://example.org/stack")
        );
        input.version = None;
        assert!(
            matches!(select(&input).unwrap(), Resolution::Local {version, repo_url: None, ..} if version == "v1.2.3+local")
        );
        input.declared = None;
        assert!(
            matches!(select(&input).unwrap(), Resolution::Local {version, ..} if version == "local")
        );
    }

    #[test]
    fn errors_do_not_fall_back_to_lower_priority_sources() {
        let mut input = Inputs {
            version: Some("-bad"),
            local: Some("missing"),
            legacy: true,
            ..Default::default()
        };
        assert!(matches!(
            select(&input),
            Err(HachiError::InvalidManifest(_))
        ));
        input.version = Some("main");
        assert!(matches!(select(&input), Err(HachiError::NotFound(_))));
        input.local = Some("invalid");
        assert!(matches!(
            select(&input),
            Err(HachiError::InvalidManifest(_))
        ));
        input.local = None;
        input.fail_cache = true;
        assert!(matches!(select(&input), Err(HachiError::Cancelled)));
    }

    #[test]
    fn pinned_lookup_passes_through_the_requested_cache_access() {
        let input = Inputs {
            version: Some("main"),
            legacy: true,
            ..Default::default()
        };
        for access in [
            CacheAccess::Normal,
            CacheAccess::Offline,
            CacheAccess::ReadOnly,
        ] {
            assert!(
                matches!(resolve(&input, Path::new("repo"), access).unwrap(), Resolution::Cached(actual) if actual == access)
            );
        }
    }

    #[test]
    fn legacy_requires_no_explicit_source() {
        let mut input = Inputs::default();
        assert!(
            matches!(select(&input), Err(HachiError::NotFound(message)) if message.contains("hachi init"))
        );
        input.legacy = true;
        assert!(
            matches!(select(&input).unwrap(), Resolution::Legacy {tree: "vendored", version} if version == "legacy-subtree")
        );
        input.declared = Some("1.2.3");
        assert!(
            matches!(select(&input).unwrap(), Resolution::Legacy {version, ..} if version == "v1.2.3 (legacy subtree)")
        );
    }
}
