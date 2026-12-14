use std::path::PathBuf;

use thiserror::Error;

/// Unified error type for the `hachi` CLI and MCP server.
#[derive(Debug, Error)]
pub enum HachiError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid manifest: {0}")]
    InvalidManifest(String),

    #[error(
        "stack version '{version}' is not in the local cache ({cache_dir}) and offline mode is active; run `hachi fetch` while online or unset HACHI_OFFLINE"
    )]
    OfflineCacheMiss { version: String, cache_dir: PathBuf },

    #[error(
        "integrity mismatch for stack version '{version}': expected sha256 {expected}, got {actual}"
    )]
    IntegrityMismatch {
        version: String,
        expected: String,
        actual: String,
    },

    /// The pin's digest was recorded from a cache entry an earlier release exported through a git
    /// checkout, whose filters can change file bytes; the committed tree digests differently.
    #[error(
        "the pinned sha256 {recorded} of stack version '{version}' was recorded from a cache entry an earlier hachi release exported through a git checkout, where local filters (end-of-line conversion, Git LFS, ident) can change file bytes; the committed tree of '{version}' digests to {actual}. Check that '{version}' is the version you pinned, then record the new digest with `hachi upgrade {version} --sha256 {actual} --no-check`"
    )]
    LegacyDigest {
        version: String,
        recorded: String,
        actual: String,
    },

    #[error(
        "commit pin mismatch: pinned commit {expected}, but {location} resolved to commit {actual}"
    )]
    CommitMismatch {
        expected: String,
        actual: String,
        location: String,
    },

    #[error("git command failed: {0}")]
    Git(String),

    #[error("Python >= 3.11 required to run check_config.py: {0}")]
    PythonNotFound(String),

    #[error("path escapes allowed root: {0}")]
    PathEscape(String),

    #[error(
        "target '{target}' is not active in this project (active targets: {active}); {remediation}"
    )]
    InactiveTarget {
        target: String,
        active: String,
        /// What to change so the target (or rule) becomes active. Computed where the cause
        /// is known, so a target already listed for activation but kept inactive by a
        /// malformed registry entry is never told to add itself to that list again.
        remediation: String,
    },

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("already exists: {0}")]
    AlreadyExists(String),

    /// A stack tree holds something its export never writes, or changed while it was read.
    #[error("stack tree refused: {0}")]
    StackTree(String),

    /// A gate would inspect files outside the project it was asked to check.
    #[error("gate scope error: {0}")]
    GateScope(String),

    /// The caller cancelled the gate while its subprocess was still running.
    #[error("cancelled")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, HachiError>;

impl HachiError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    /// Process exit code for CLI usage: 2 for configuration/usage/offline errors.
    pub fn exit_code(&self) -> i32 {
        2
    }
}
