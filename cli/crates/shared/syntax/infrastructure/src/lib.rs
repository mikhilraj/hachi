//! In-process parsers. Loading a tree never imports a module, expands
//! application macros, runs a build script or evaluates project settings.
pub mod python;
pub mod rust;
pub use proc_macro2;
pub use syn;
pub use unicode_ident;
