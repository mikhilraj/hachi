//! Language-specific readers for the dependency boundary gate.
pub mod abi;
pub mod apple;
pub mod cargo;
pub mod goose;
pub mod gradle;
pub mod inspect;
pub mod native;
mod paths;
pub mod registry;
pub mod swift;
pub mod web;
pub mod worker;
