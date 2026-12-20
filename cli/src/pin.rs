//! Consumer pin manifests and stack locations.

pub use shared_stack_domain::pin::{
    CONFIG_DIR_NAME, DEFAULT_STACK_REPO, ENV_LOCAL_PATH, LEGACY_CONFIG_DIR_NAME,
    MANIFEST_FILE_NAME, is_config_dir_name, normalize_sha256, redact_repo_url, validate_repo_url,
    validate_version_ref,
};
pub use shared_stack_infrastructure::pin::{
    HachiManifest, HachiPin, absolutize_path, confine_repo_subpath, discover_repo_root,
    manifest_path, read_manifest, resolve_config_dir, write_manifest,
};
pub use shared_stack_infrastructure::resolution::{ResolutionMode, ResolvedStack};

pub(crate) use shared_platform_infrastructure::publication::temp_name;
pub(crate) use shared_stack_infrastructure::pin::config_dir_name;
