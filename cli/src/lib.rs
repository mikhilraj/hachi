//! Clone-independent CLI and scoped MCP server for the hachi reusable stack (S-67).

#[cfg(unix)]
pub(crate) mod acl;
pub mod cache;
pub(crate) mod casefold;
pub mod commands;
mod commits;
pub mod contracts_artifact;
pub(crate) mod dir;
pub mod error;
pub mod export;
pub mod gates;
pub mod mcp;
pub mod pin;
pub(crate) mod proc;
pub mod python;
pub mod query;
pub mod trakr_bridge;

pub use proc::install_termination_handling;
pub use query::graph;
