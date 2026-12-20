//! Native analysis of declaration examples from source-preserving stack documents.

mod data;
mod input;
mod markers;
mod snippets;

pub use declarations_domain::model::Report;
pub use input::{Input, Prepared, prepare, scan};
mod python;
