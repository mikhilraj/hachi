//! Archive transport and extraction shared with independent release verifiers.
mod portable;
pub use portable::{ArchiveError, MAX_STREAM, curl, extract};

mod render;
pub use render::render_verifier;
