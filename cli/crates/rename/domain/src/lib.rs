//! L-140 project identity and derived identifier scopes.
mod identity;
mod scope;
pub use identity::Identity;
pub use scope::{build_file, excluded, generated};
