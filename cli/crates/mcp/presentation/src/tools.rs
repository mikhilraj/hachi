pub const GATE_DESCRIPTION: &str = concat!(
    "Run a Hachi gate against the consumer repository with this server's permissions. ",
    "Current stacks use native Rust checks. Older pins can execute scripts from the stack and the consumer repository. ",
    "Only run gates on trusted inputs. ",
    "The JSON report includes gate, passed, exit_code, stdout, stderr, and timed_out only when true. ",
    "A failed or timed-out gate returns the report with isError: true. Setup or precondition errors return plain text with isError: true."
);

pub const ALLOWED_GATES: &[&str] = &[
    "check",
    "todo",
    "boundaries",
    "module-files",
    "rename-check",
    "contracts-verify",
    "contracts-drift",
];

pub fn allowed_keys_for_tool(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "hachi_workflow_start" => Some(&[
            "workflow",
            "scope",
            "target",
            "module",
            "artifact_path",
            "base_ref",
            "goal",
            "repo_dir",
            "max_bytes",
        ]),
        "hachi_workflow_step" => Some(&["token", "event", "inputs", "base_ref", "max_bytes"]),
        "hachi_project_context" => Some(&["repo_path"]),
        "hachi_list_rules" => Some(&[
            "repo_path",
            "target",
            "category",
            "query",
            "limit",
            "offset",
        ]),
        "hachi_task_pack" => Some(&[
            "repo_dir",
            "task",
            "target",
            "files",
            "category",
            "max_bytes",
        ]),
        "hachi_expand_sections" => Some(&["repo_dir", "ids", "snapshot_id", "max_bytes"]),
        "hachi_check_file" => Some(&["repo_dir", "path", "max_bytes"]),
        "hachi_review_diff" => Some(&["repo_dir", "base_ref", "include_untracked", "max_bytes"]),
        "hachi_impact" => Some(&[
            "repo_dir",
            "paths",
            "contract",
            "rule",
            "target",
            "max_depth",
            "max_bytes",
        ]),
        "hachi_get_rule" => Some(&["repo_path", "target", "rule_id"]),
        "hachi_get_folder_structure" => Some(&["repo_path", "target", "category"]),
        "hachi_get_template" => Some(&["repo_path", "target", "path"]),
        "hachi_get_compliance_checklist" => Some(&["repo_path", "target", "category", "query"]),
        "hachi_run_gates" => Some(&["repo_path", "gate"]),
        _ => None,
    }
}

/// Tool-specific top-level graph fields, shared by schema and response negotiation.
pub fn graph_fields(name: &str) -> Option<&'static [(&'static str, &'static str, &'static str)]> {
    Some(match name {
        "hachi_task_pack" => &[
            ("targets", "array", "Selected targets in precedence order."),
            ("rules", "array", "Ranked rule summaries and paths."),
            (
                "sections",
                "array",
                "Folded RFC-6901 section hits expandable via hachi_expand_sections.",
            ),
            (
                "unresolved_mandatory",
                "array",
                "Mandatory constraints that did not fit within the byte budget.",
            ),
            (
                "mandatory_context_complete",
                "boolean",
                "True only when output is not truncated and unresolved_mandatory is empty (context retrieval coverage only; never replaces mechanical gates).",
            ),
            (
                "authoritative_gates",
                "array",
                "Mechanical gates required to verify compliance.",
            ),
            ("templates", "array", "Relevant template paths."),
            ("compliance", "array", "Matching checklist rows."),
            ("contracts", "array", "Relevant contracts and their owners."),
            (
                "code_intelligence",
                "object",
                "Optional local Trakr code-intelligence evidence when .trakr/index.db exists.",
            ),
            (
                "graph_stats",
                "object",
                "Node, edge and cycle counts and cache status.",
            ),
        ],
        "hachi_expand_sections" => &[
            (
                "sections",
                "array",
                "Expanded full section contents keyed by RFC-6901 section_id.",
            ),
            (
                "missing_ids",
                "array",
                "Requested section_ids not found in the active snapshot.",
            ),
        ],
        "hachi_check_file" => &[
            ("path", "string", "Repository-relative file path."),
            ("exists", "boolean", "Whether the file exists."),
            ("ownership", "object", "Owning targets, layer and evidence."),
            ("findings", "array", "File diagnostics."),
            ("rules", "array", "Applicable rule pointers."),
            ("templates", "array", "Applicable template paths."),
            ("compliance", "array", "Relevant checklist rows."),
        ],
        "hachi_review_diff" => &[
            (
                "base_ref",
                "string",
                "Comparison ref, null for working tree changes.",
            ),
            ("mode", "string", "working_tree or base_ref."),
            ("changed_files", "array", "Git paths, status and ownership."),
            (
                "affected_targets",
                "array",
                "Targets affected by the changes.",
            ),
            ("findings", "array", "Change diagnostics."),
            ("rules", "array", "Applicable rule pointers."),
            ("compliance", "array", "Relevant checklist rows."),
            ("recommended_gates", "array", "Suggested mechanical checks."),
            (
                "recommended_commands",
                "array",
                "Target-native lint and test commands.",
            ),
            (
                "code_intelligence",
                "object",
                "Optional local Trakr diff blast-radius and affected tests mapped to architectural ownership.",
            ),
        ],
        "hachi_impact" => &[
            ("seeds", "array", "Starting paths and targets."),
            (
                "affected_targets",
                "array",
                "Reached targets and their roles.",
            ),
            (
                "traced_files",
                "array",
                "Source and supporting files on disk.",
            ),
            (
                "traced_symbols",
                "array",
                "Source declarations by file and line.",
            ),
            ("affected_contracts", "array", "Reached product contracts."),
            ("affected_rules", "array", "Reached design rules."),
            (
                "affected_folder_structures",
                "array",
                "Reached folder structures.",
            ),
            ("affected_templates", "array", "Reached templates."),
            (
                "declared_impacts",
                "array",
                "Declared and derived dependencies.",
            ),
            ("advisory_impacts", "array", "Inferred dependencies."),
            ("recommended_gates", "array", "Suggested mechanical checks."),
            (
                "code_intelligence",
                "object",
                "Optional local Trakr code-intelligence evidence when .trakr/index.db exists.",
            ),
        ],
        _ => return None,
    })
}
