//! Snapshot readers for configuration checks 8 through 12.

mod manifest;
mod mirrors;
mod registry;
mod scopes;
pub(crate) use scopes::{coverage::FILES as COVERAGE_FILES, inner as scope_tables};
mod words;
pub use manifest::manifest;
pub use mirrors::mirrors;
pub use registry::registry;
pub use scopes::scopes;
pub use words::product_words;
