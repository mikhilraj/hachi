//! Combine host, catalog and workflow schemas for tools/list.
use super::*;
use crate::graph::{DEFAULT_BYTES, MAX_BYTES, MIN_BYTES};
use mcp_presentation::tools::{ALLOWED_GATES, graph_fields};

impl McpServer {
    pub(super) fn list_tools(&self) -> Value {
        let mut tools = tool_definitions(self.offline);
        if self.structured_output() {
            for tool in tools.as_array_mut().unwrap() {
                if let Some(schema) = output_schema(tool["name"].as_str().unwrap()) {
                    tool["outputSchema"] = schema;
                }
            }
        }
        tools
    }
}

fn output_schema(name: &str) -> Option<Value> {
    if name.starts_with("hachi_workflow_") {
        return Some(workflow::schema());
    }
    if compiler::keys(name).is_some() {
        return Some(compiler::schema(name));
    }
    let fields = graph_fields(name)?;
    let mut properties = json!({
        "snapshot_id":{"type":"string","description":"Content identifier for session snapshot resources."},
        "repo_dir":{"type":"string","description":"Repository directory."},
        "warnings":{"type":"array","description":"Graph and query diagnostics."},
        "budget":{"type":"object","description":"Compact JSON byte limit, usage and truncation status."}
    });
    for &(field, kind, description) in fields {
        let ty = if field == "base_ref" {
            json!([kind, "null"])
        } else {
            json!(kind)
        };
        properties[field] = json!({"type":ty,"description":description});
    }
    let required: Vec<_> = properties
        .as_object()?
        .keys()
        .filter(|k| {
            !matches!(
                k.as_str(),
                "traced_files" | "traced_symbols" | "code_intelligence"
            )
        })
        .cloned()
        .collect();
    properties["guidance"] = workflow::guidance_schema();
    Some(json!({"type":"object","properties":properties,"required":required}))
}

/// JSON Schema definitions for all MCP tools exposed by `hachi mcp`.
///
/// `offline` is the server's cache mode: an offline server never contacts a git remote.
pub fn tool_definitions(offline: bool) -> Value {
    // The remote-capable query tools only read stack and product files. With a cold cache an online
    // server fetches the pinned stack from its git remote first, so only an offline server
    // can promise a closed world.
    let query = json!({
        "readOnlyHint": true,
        "destructiveHint": false,
        "idempotentHint": true,
        "openWorldHint": !offline
    });
    // A gate executes the resolved stack's script, and any consumer-repository checker that
    // script invokes, with this server's permissions: the server can assure none of
    // read-only, non-destructive, idempotent or closed-world behavior.
    let gate = json!({
        "readOnlyHint": false,
        "destructiveHint": true,
        "idempotentHint": false,
        "openWorldHint": true
    });

    let local = json!({"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false});
    let repo = json!({"type":"string","description":"Absolute path to the consumer repository or examples/library."});
    let bytes =
        json!({"type":"integer","minimum":MIN_BYTES,"maximum":MAX_BYTES,"default":DEFAULT_BYTES});
    let path = json!({"type":"string","minLength":1,"description":"Nonblank repo-relative file path, without traversal or symlinks."});
    let mut definitions = json!([
        {
            "name": "hachi_project_context",
            "description": "Return the repository's pinned hachi stack version, resolution mode, active targets from product/product.toml, reading order, and module manifest summary.",
            "annotations": query,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repo_path": {
                        "type": "string",
                        "description": "Absolute path to the consumer repository root (or any path inside it); used exactly as given."
                    }
                },
                "required": ["repo_path"],
                "additionalProperties": false
            }
        },
        {
            "name": "hachi_list_rules",
            "description": "List design rules (including product/overrides/<target>/ rules) scoped strictly to the repository's active targets (plus _cross_target), optionally filtered by target, category and free-text query, and paged with limit/offset. The answer carries total (every match), returned (this page's count) and has_more, so a client can page through large listings with offset += returned instead of ingesting every rule at once.",
            "annotations": query,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repo_path": {
                        "type": "string",
                        "description": "Absolute path to the consumer repository root."
                    },
                    "target": {
                        "type": "string",
                        "description": "Optional active target ID (e.g. '_cross_target', 'rust-backend'). Inactive targets are rejected."
                    },
                    "category": {
                        "type": "string",
                        "description": "Optional category or folder substring filter (e.g. 'organization', 'contracts', 'security', 'naming')."
                    },
                    "query": {
                        "type": "string",
                        "description": "Optional case-insensitive substring searched across each rule's rule_id, name, category, path and raw TOML text (e.g. 'domain-events', 'event_id')."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Optional maximum number of rules to return (at least 1; omit to return every matching rule)."
                    },
                    "offset": {
                        "type": "integer",
                        "minimum": 0,
                        "description": "Optional number of matching rules to skip before the page (at least 0; defaults to 0). Page on with offset += returned while has_more is true."
                    }
                },
                "required": ["repo_path"],
                "additionalProperties": false
            }
        },
        {
            "name": "hachi_get_rule",
            "description": "Return a design rule's full TOML specification (from stack or product/overrides/), _cross_target precedence notes and inner-scope exclusions for that target, and any matching product override.",
            "annotations": query,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repo_path": {
                        "type": "string",
                        "description": "Absolute path to the consumer repository root."
                    },
                    "target": {
                        "type": "string",
                        "description": "Active target ID owning the rule."
                    },
                    "rule_id": {
                        "type": "string",
                        "description": "Rule identifier ([metadata] rule_id, exact relative path under design-rules/, or unambiguous filename stem)."
                    }
                },
                "required": ["repo_path", "target", "rule_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "hachi_get_folder_structure",
            "description": "Return exact folder/file naming rules from <target>/folder-structures/ along with L-148 module-file rules (mod.rs, lib.rs, __init__.py, .kt).",
            "annotations": query,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repo_path": {
                        "type": "string",
                        "description": "Absolute path to the consumer repository root."
                    },
                    "target": {
                        "type": "string",
                        "description": "Active target ID."
                    },
                    "category": {
                        "type": "string",
                        "description": "Optional folder-structure file stem or path substring filter (omit to retrieve all folder-structure specs for the target)."
                    }
                },
                "required": ["repo_path", "target"],
                "additionalProperties": false
            }
        },
        {
            "name": "hachi_get_template",
            "description": "Return a code-structures or comment-structures template on demand for an active target, or list available templates when path is omitted, empty, or a directory.",
            "annotations": query,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repo_path": {
                        "type": "string",
                        "description": "Absolute path to the consumer repository root."
                    },
                    "target": {
                        "type": "string",
                        "description": "Active target ID."
                    },
                    "path": {
                        "type": "string",
                        "description": "Optional relative path under <target>/code-structures/ or <target>/comment-structures/ (omit or pass '' to list all templates for the target)."
                    }
                },
                "required": ["repo_path", "target"],
                "additionalProperties": false
            }
        },
        {
            "name": "hachi_get_compliance_checklist",
            "description": "Return the LLM compliance prompt checklists for an active target plus any product/compliance/<target>.md rows. Pass category and/or query to narrow a large checklist to the matching markdown sections and table rows instead of ingesting it whole.",
            "annotations": query,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repo_path": {
                        "type": "string",
                        "description": "Absolute path to the consumer repository root."
                    },
                    "target": {
                        "type": "string",
                        "description": "Active target ID."
                    },
                    "category": {
                        "type": "string",
                        "description": "Optional case-insensitive substring: keep only markdown sections whose heading or text holds it (e.g. 'organization', 'Scan Roots')."
                    },
                    "query": {
                        "type": "string",
                        "description": "Optional case-insensitive substring: keep only markdown table rows that hold it, with their table header and separator row (e.g. a rule_id such as 'domain-events')."
                    }
                },
                "required": ["repo_path", "target"],
                "additionalProperties": false
            }
        },
        {
            "name":"hachi_task_pack",
            "description":"Pack ranked rule summaries, folded sections, templates, compliance rows and contracts for a task. Uses a local stack or an already cached pin. Inferred matches are advisory. The byte limit covers the compact JSON text.",
            "annotations": local,
            "inputSchema":{
                "type":"object",
                "properties":{
                    "repo_dir":repo,
                    "task":{"type":"string","minLength":1,"description":"Nonblank task description."},
                    "target":{"type":"string","description":"Restrict to one active target and applicable cross-target rules."},
                    "files":{"type":"array","items":{"type":"string","minLength":1},"description":"Relative repository paths touched by the task."},
                    "category":{"type":"string","description":"Filter rules and checklist rows by category."},
                    "max_bytes":bytes
                },
                "required":["repo_dir","task"],
                "additionalProperties":false
            }
        },
        {
            "name":"hachi_expand_sections",
            "description":"Expand specific folded RFC-6901 section_ids returned by hachi_task_pack on demand under a byte budget and optional snapshot_id.",
            "annotations": local,
            "inputSchema":{
                "type":"object",
                "properties":{
                    "repo_dir":repo,
                    "ids":{"type":"array","minItems":1,"items":{"type":"string","minLength":1},"description":"Deterministic RFC-6901 section IDs (<target>:<rel_path>#/<seg>...)."},
                    "snapshot_id":{"type":"string","minLength":1,"description":"Optional snapshot_id from hachi_task_pack for snapshot-consistent expansion."},
                    "max_bytes":bytes
                },
                "required":["repo_dir","ids"],
                "additionalProperties":false
            }
        },
        {
            "name": "hachi_run_gates",
            "description": "Run a hachi mechanical gate against the consumer repository and return structured pass/fail diagnostics. Executes the resolved stack's gate script (and any consumer-repository checker it invokes) as a subprocess with this server's permissions. The JSON report includes gate, passed, exit_code, stdout, stderr, and timed_out only when true. A failed or timed-out gate returns the report with isError: true. Setup or precondition errors return plain text with isError: true.",
            "annotations": gate,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "repo_path": {
                        "type": "string",
                        "description": "Absolute path to the consumer repository root."
                    },
                    "gate": {
                        "type": "string",
                        "enum": ALLOWED_GATES,
                        "description": "Gate to execute: 'check', 'todo', 'boundaries', 'module-files', 'rename-check', 'contracts-verify', or 'contracts-drift'."
                    }
                },
                "required": ["repo_path", "gate"],
                "additionalProperties": false
            }
        },
        {
            "name":"hachi_check_file",
            "description":"Check a file or proposed path against local architecture ownership, rules, templates and compliance rows. Inferred findings are advisory.",
            "annotations":local,
            "inputSchema":{
                "type":"object","additionalProperties":false,"required":["repo_dir","path"],
                "properties":{"repo_dir":repo,"path":path,"max_bytes":bytes}
            }
        },
        {
            "name":"hachi_review_diff",
            "description":"Review staged, unstaged and untracked Git changes, or the branch diff from base_ref to HEAD. Returns affected targets, findings, rule pointers, checks and suggested gates.",
            "annotations":local,
            "inputSchema":{
                "type":"object","additionalProperties":false,"required":["repo_dir"],
                "properties":{"repo_dir":repo,"max_bytes":bytes,
                    "base_ref":{"type":"string","minLength":1,"description":"Single Git ref or commit without a leading dash or control characters."},
                    "include_untracked":{"type":"boolean","default":true,"description":"Include non-ignored untracked files in working-tree mode."}
                }
            }
        },
        {
            "name":"hachi_impact",
            "description":"Trace local architecture dependencies for paths, a contract, a rule or a target. Separates declared and derived impacts from advisory inferences.",
            "annotations":local,
            "inputSchema":{
                "type":"object","additionalProperties":false,"required":["repo_dir"],
                "anyOf":[{"required":["paths"],"properties":{"paths":{"minItems":1}}},{"required":["contract"]},{"required":["rule"]},{"required":["target"]}],
                "properties":{"repo_dir":repo,"max_bytes":bytes,
                    "paths":{"type":"array","items":path},
                    "contract":{"type":"string","minLength":1,"description":"Contract ID or product/contracts path."},
                    "rule":{"type":"string","minLength":1,"description":"Active rule path including the target directory."},
                    "target":{"type":"string","minLength":1,"description":"Active target name."},
                    "max_depth":{"type":"integer","minimum":1,"maximum":4,"default":2}
                }
            }
        }
    ]);
    let tools = definitions.as_array_mut().unwrap();
    tools.extend(compiler::definitions(&local, &repo, &path));
    for tool in tools.iter_mut() {
        let properties = &mut tool["inputSchema"]["properties"];
        properties["token"] = json!({"type":"string","minLength":1,"description":"Workflow token for this repository."});
        properties["guide"] =
            json!({"type":"boolean","description":"Include a suggested workflow start."});
    }
    tools.extend(workflow::definitions(&repo, &bytes, &path));
    // Keep the 1.0 inventory in its original order, including the two workflow tools.
    tools.sort_by_key(|tool| match tool["name"].as_str() {
        Some("hachi_export_clean") => 1,
        Some("hachi_check_commits") => 2,
        _ => 0,
    });
    definitions
}
