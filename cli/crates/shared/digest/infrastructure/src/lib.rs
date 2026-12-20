//! Streaming SHA-256 for stack snapshots, artifacts and command reports.
mod sha256;

pub use sha2::{Digest, Sha256};
pub use sha256::{DigestWriter, finalize_hex, sha256_hex};
