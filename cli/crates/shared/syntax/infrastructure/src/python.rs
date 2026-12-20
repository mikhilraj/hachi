//! Python syntax with byte ranges for exact import and declaration reports.
pub use rustpython_ast as ast;
pub use rustpython_parser::{self as parser, Parse, ParseError};

pub fn suite(path: &str, source: &str) -> Result<ast::Suite, ParseError> {
    ast::Suite::parse(source.strip_prefix('\u{feff}').unwrap_or(source), path)
}
