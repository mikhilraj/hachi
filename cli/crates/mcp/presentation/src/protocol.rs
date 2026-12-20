const SUPPORTED_PROTOCOL_VERSIONS: &[&str] =
    &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
pub const DEFAULT_PROTOCOL_VERSION: &str = "2025-11-25";

pub const SERVER_INSTRUCTIONS: &str = concat!(
    "Start with hachi_project_context(repo_path) to discover the pinned Hachi stack and active targets. ",
    "Use tools/list for the installed tools and their path arguments. Architecture queries follow the active targets. ",
    "Queries and previews are read-only. hachi_apply_plan and hachi_export_clean write only with explicit approval. ",
    "Workflow tools keep session state in memory. ",
    "hachi_run_gates uses native Rust checks on current stacks. Older pins can run stack and repository scripts with the server's permissions."
);

/// Protocol revision whose `tools/call` reports known-tool argument validation failures as
/// `result.isError: true` instead of JSON-RPC `-32602`.
pub const TOOL_VALIDATION_IS_ERROR_VERSION: &str = "2025-11-25";

pub fn negotiate(requested_version: &str) -> &'static str {
    SUPPORTED_PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|supported| *supported == requested_version)
        .unwrap_or(DEFAULT_PROTOCOL_VERSION)
}

pub fn structured_output(version: Option<&str>) -> bool {
    matches!(version, Some("2025-06-18" | "2025-11-25"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revisions_keep_their_output_format_and_unknown_clients_get_the_default() {
        for (version, structured) in [
            ("2024-11-05", false),
            ("2025-03-26", false),
            ("2025-06-18", true),
            ("2025-11-25", true),
        ] {
            assert_eq!(negotiate(version), version);
            assert_eq!(structured_output(Some(version)), structured);
        }
        assert!(!structured_output(None));
        assert_eq!(negotiate("unknown"), DEFAULT_PROTOCOL_VERSION);
    }
}
