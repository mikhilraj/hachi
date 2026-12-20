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

pub(crate) use shared_platform_infrastructure::publication::{
    Publication, publish_in, replace_file, temp_name,
};
pub(crate) use shared_stack_domain::pin::{stack_version_in_md, strip_config_prefix};
pub(crate) use shared_stack_infrastructure::pin::{
    config_dir_name, create_manifest_in, is_init_artifact, is_staging_path, local_path_override,
    read_manifest_at, read_manifest_document_at, read_text_capped, stack_version_in_dir,
    toml_error_position, write_manifest_in, write_manifest_preserving_in,
};
