//! Cross-repository versioned contract artifacts, neutral lockfiles, bidirectional compatibility
//! checks, binding drift detection, and shared fixture conformance verification (S-69).

mod adapter;
mod archive;
mod convert;
mod publish;
mod repository;
mod wire;

pub use adapter::*;
pub use archive::{sha256_file, validate_and_extract_tarball};
pub use contracts_domain::policy::ENV_CONTRACT_BUNDLE_PATH;
pub use contracts_domain::{
    NEUTRAL_CACHE_DIR, NEUTRAL_LOCK_FILE, SemVer, is_valid_commit_sha, is_valid_sha256,
    validate_bundle_url,
};
pub use repository::summarize_repo_contracts;
pub use wire::*;
