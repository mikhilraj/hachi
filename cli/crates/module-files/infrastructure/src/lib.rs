//! Static readers for module files. No project code is loaded or executed.
mod kotlin;
mod python;
mod reader;
pub mod repository;
mod rust;
mod typescript;
mod umbrella;
pub use reader::{check, is_input};
