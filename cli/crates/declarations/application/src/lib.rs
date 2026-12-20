//! Build all declaration indexes before checking references, contracts and calls.
mod calls;
mod conformance;
mod index;
mod report;
mod scan;
mod typescript;
pub use scan::check;
