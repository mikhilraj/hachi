//! Source ownership and allowed dependency edges.
pub mod android;
mod finding;
pub mod mobile;
pub use finding::Finding;
pub mod apple;
pub mod goose;
pub mod native;
pub mod registry;
pub mod web;
pub mod worker;
