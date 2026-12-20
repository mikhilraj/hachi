//! Local commit policy shared by the CLI and MCP. No stack pin or network required.
use crate::{error::Result, graph, pin, query::QueryRoot};
use shared_serialization_infrastructure::serde_json::Value;
use std::path::Path;

pub(crate) fn check(
    repo: &Path,
    guidelines: bool,
    message: Option<&str>,
    base: Option<&str>,
    count: u64,
) -> Result<Value> {
    release_application::commits::validate_count(count)?;
    let root = QueryRoot::open(repo)?;
    release_infrastructure::commits::check(
        pin::config_dir_name(repo),
        guidelines,
        message,
        |path| root.read_optional(path),
        || graph::commit_log(repo, base, count),
    )
}
