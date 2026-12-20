//! Catalog tools and selector constraints, independent of the transport.
use catalog_application::compile::Command;
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub keys: &'static [&'static str],
    pub required: &'static [&'static str],
}

const CONTRACT: &[&str] = &["repo_dir", "target", "feature", "contract"];
pub const TOOLS: &[Tool] = &[
    Tool {
        name: "hachi_audit",
        description: "Audit repo, target, module, feature or paths. For stack-upgrade supply from and to local directories, tags or commits. JSON includes any mechanical change_plan.",
        keys: &[
            "repo_dir", "scope", "target", "module", "feature", "path", "paths", "from", "to",
            "format",
        ],
        required: &[],
    },
    Tool {
        name: "hachi_trace",
        description: "Trace a contract, rule ID or path, module, feature or target to live files, symbols, tests and docs. Reverse by source path and optional symbol.",
        keys: &[
            "repo_dir", "target", "contract", "module", "feature", "rule", "path", "symbol",
        ],
        required: &[],
    },
    Tool {
        name: "hachi_apply_plan",
        description: "Validate a ChangePlan without writing. Only approve=true publishes validated operations, including any explicit deletes. Supply the complete preview to retain all preconditions.",
        keys: &[
            "repo_dir",
            "plan",
            "approve",
            "expected_snapshot_id",
            "expected_contract_fingerprint",
        ],
        required: &["plan"],
    },
    Tool {
        name: "hachi_resolve_contract",
        description: "Trace contract ownership, producers, consumers and missing bindings.",
        keys: CONTRACT,
        required: &[],
    },
    Tool {
        name: "hachi_inspect_artifacts",
        description: "Inspect source declarations, signatures and documentation coverage. Scope is repository, target or a relative directory or file.",
        keys: &[
            "repo_dir",
            "target",
            "paths",
            "scope",
            "include_symbols",
            "include_comments",
        ],
        required: &[],
    },
    Tool {
        name: "hachi_finalize_product",
        description: "Preview mechanical contract repairs and list unresolved domain decisions.",
        keys: CONTRACT,
        required: &[],
    },
    Tool {
        name: "hachi_scaffold",
        description: "Preview target layouts, module skeletons and workspace membership. Use kind=oss for repository release files without a target or name.",
        keys: &[
            "repo_dir",
            "target",
            "kind",
            "name",
            "feature",
            "output_dir",
            "license",
        ],
        required: &["kind"],
    },
    Tool {
        name: "hachi_render_artifact",
        description: "Preview one code template with literal substitutions. For a Goose build companion, request its declared .build filename as output_path in a separate preview. Unfilled fields remain questions.",
        keys: &[
            "repo_dir",
            "target",
            "template_path",
            "mode",
            "output_path",
            "substitutions",
        ],
        required: &["target", "template_path", "mode", "output_path"],
    },
    Tool {
        name: "hachi_docs",
        description: "Compile comment schemas, render documentation, audit drift or preview comment repairs.",
        keys: &["repo_dir", "target", "action", "paths", "symbol_kind"],
        required: &["target", "action"],
    },
];

pub fn choices(key: &str) -> Option<&'static [&'static str]> {
    match key {
        "format" => Some(&["json", "sarif", "text"]),
        "license" => Some(&["Apache-2.0", "MIT"]),
        "action" => Some(&["schema", "render", "audit", "repair-preview"]),
        "kind" => Some(&[
            "repo",
            "target",
            "workspace",
            "module",
            "feature",
            "layer",
            "artifact",
            "oss",
        ]),
        "mode" => Some(&["skeleton", "stub", "complete"]),
        _ => None,
    }
}

pub fn command(name: &str) -> Option<Command> {
    Some(match name {
        "hachi_trace" => Command::Trace,
        "hachi_audit" => Command::Audit,
        "hachi_resolve_contract" => Command::ResolveContract,
        "hachi_finalize_product" => Command::FinalizeProduct,
        "hachi_inspect_artifacts" | "hachi_docs" => Command::Docs,
        "hachi_scaffold" => Command::Scaffold,
        "hachi_render_artifact" => Command::Render,
        _ => return None,
    })
}
pub fn validate_selectors(
    tool: &Tool,
    has: impl Fn(&str) -> bool,
    kind: Option<&str>,
) -> Result<(), String> {
    let name = tool.name;
    for key in tool.required {
        if !has(key) {
            return Err(format!("missing argument '{key}'"));
        }
    }
    if name == "hachi_scaffold" {
        if kind == Some("oss") {
            if has("output_dir") || has("feature") {
                return Err("oss scaffolding always covers the repository root".into());
            }
        } else if !has("target") || !has("name") || has("license") {
            return Err(
                "non-oss scaffolding requires target and name and does not accept license".into(),
            );
        }
    }
    if name == "hachi_trace"
        && (!["target", "module", "feature", "rule", "contract", "path"]
            .iter()
            .any(|k| has(k))
            || has("symbol") && !has("path"))
    {
        return Err("provide a trace selector and a path for symbol lookup".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_preview_tool_maps_to_a_typed_command() {
        for tool in TOOLS {
            assert_eq!(
                command(tool.name).is_some(),
                tool.name != "hachi_apply_plan"
            );
        }
        assert_eq!(command("hachi_export_clean"), None);
    }
}
