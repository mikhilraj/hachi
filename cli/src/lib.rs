//! Clone-independent CLI and scoped MCP server for the hachi reusable stack (S-67).

pub mod cache;
pub(crate) mod casefold;
pub mod commands;
pub(crate) mod dir;
pub mod error;
pub mod gates;
pub mod mcp;
pub mod pin;
pub(crate) mod proc;
pub mod python;
pub mod query;

pub use proc::install_termination_handling;
