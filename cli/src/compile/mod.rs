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
pub(crate) mod scaffold;
mod symbols;
pub(super) mod trace;

pub(super) use plan::feature_index;
pub(crate) use plan::path;
use plan::{Args, ChangePlan, Compiler, arg, hash, invalid, parse};
