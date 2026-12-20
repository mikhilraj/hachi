//! Application use cases and hexagonal ports for Hachi's building-block catalog.

pub mod glob;
pub mod install;
pub mod kernel;
pub mod ports;
pub mod search;
pub(crate) mod validation;
pub mod verify;

pub use blocks_domain as domain;
