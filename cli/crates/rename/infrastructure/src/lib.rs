//! Read-only identity scan. No project module or repository script is executed.
mod catalog;
mod derived;
mod positions;
mod repository;
mod xml;
pub use rename_application::Report;
pub use repository::{run, run_with_index};
