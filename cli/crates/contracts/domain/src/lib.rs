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
