//! Clone-independent CLI and scoped MCP server for the hachi reusable stack (S-67).

pub mod cache;
pub(crate) use shared_text_infrastructure::casefold;
pub mod commands;
mod commits;
pub mod contracts_artifact;
pub use shared_kernel_domain::error;
pub(crate) use shared_platform_infrastructure::{dir, proc};
pub mod export;
pub mod gates;
pub mod mcp;
pub mod pin;
pub mod python;
pub mod query;
pub use catalog_infrastructure::trakr_bridge;

pub use proc::install_termination_handling;
pub use query::graph;
