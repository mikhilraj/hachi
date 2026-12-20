//! Deterministic occurrence reporting over a stream of tracked files.
mod scan;
pub use scan::{Line, Report, Scan};
