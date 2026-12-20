//! Rules for pinned, versioned contract artifacts. No I/O or wire codecs.
mod model;
pub use model::*;
mod identity;
pub use identity::*;
pub mod compatibility;
pub mod drift;
pub mod evidence;
pub mod fixtures;
pub mod policy;
/// Neutral git-ignored local directory synced with verified contract artifacts.
pub const NEUTRAL_CACHE_DIR: &str = ".contracts-cache";
/// Neutral Hachi-free root lockfile for exported consumer CI.
pub use shared_architecture_domain::paths::CONTRACTS_LOCK as NEUTRAL_LOCK_FILE;
