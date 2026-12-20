//! Compilation shares held stack and product roots with the graph. Only
//! the approved plan executor publishes preconditioned edits.
use super::*;
use shared_serialization_infrastructure::serde_json::{Map, Value, json};
use shared_serialization_infrastructure::toml::Value as Toml;

mod apply;
pub(crate) mod audit;
mod contracts;
mod docs;
mod plan;
mod render;
pub mod scaffold;
mod symbols;
pub(super) mod trace;

use catalog_application::compile::{Command, Request as Args};
use catalog_domain::preview::{ChangePlan, Scope};
pub(super) use plan::feature_index;
pub use plan::path;
use plan::{Compiler, decode, hash, invalid, parse};
