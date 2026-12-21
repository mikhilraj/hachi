//! One inventory drives discovery, argument checks and protocol negotiation.
use super::*;
use crate::graph::compile::path;
use catalog_presentation::scaffold;
use mcp_infrastructure::encoding::{BoundedBuffer, encode_within};
use shared_serialization_infrastructure::serde_json;

use catalog_presentation::compiler::{self as catalog, Tool};

const HOST_TOOLS: &[Tool] = &[
    Tool {
        name: "hachi_export_clean",
        description: "Preview a standalone export outside the source repository. Only approve=true writes files. Optionally initialize main and create an annotated tag. Review remaining_traces before publishing.",
        keys: &[
            "repo_dir",
            "output_dir",
            "git_init",
            "tag",
            "author_name",
            "author_email",
            "approve",
        ],
        required: &["repo_dir", "output_dir"],
    },
    Tool {
        name: "hachi_check_commits",
        description: "Show local commit guidelines or validate a message or the latest commits in base_ref..HEAD. No stack fetch required.",
        keys: &["repo_dir", "action", "message", "base_ref", "count"],
        required: &["repo_dir"],
    },
];
pub(super) fn apply_response(reply: catalog_presentation::apply::Reply) -> Value {
    use catalog_presentation::apply::Reply;
    match reply {
        Reply::Error {
            code,
            message,
            rollback,
        } => json!({
            "status":"error","code":code,"message":message,"rollback":rollback,
        }),
        Reply::Success {
            status,
            snapshot_id,
            contract_fingerprint,
            summary,
        } => json!({
            "status":status,
            "dry_run":!summary.applied,
            "snapshot_id":snapshot_id,
            "contract_fingerprint":contract_fingerprint,
            "summary":{"create":summary.create,"update":summary.update,"delete":summary.delete,"noop":summary.noop},
            "warnings":summary.warnings,
        }),
    }
}

fn choices(name: &str, key: &str) -> Option<&'static [&'static str]> {
    match (name, key) {
        ("hachi_check_commits", "action") => Some(&["validate", "guidelines"]),
        _ => catalog::choices(key),
    }
}

fn tools() -> impl Iterator<Item = &'static Tool> {
    catalog::TOOLS.iter().chain(HOST_TOOLS)
}

pub(super) fn keys(name: &str) -> Option<&'static [&'static str]> {
    tools().find(|t| t.name == name).map(|t| t.keys)
}

pub(super) fn validate(name: &str, args: &Map<String, Value>) -> std::result::Result<(), String> {
    let tool = tools().find(|t| t.name == name).unwrap();
    catalog::validate_selectors(
        tool,
        |key| args.contains_key(key),
        args.get("kind").and_then(Value::as_str),
    )?;
    let string = |v: &Value| {
        v.as_str()
            .is_some_and(|s| !s.trim().is_empty() && !s.contains('\0') && s.len() <= 4096)
    };
    let relative = |v: &Value| string(v) && path(v.as_str().unwrap()).is_ok();
    for (key, v) in args {
        let valid = match key.as_str() {
            "count" => v
                .as_u64()
                .is_some_and(|n| (1..=i32::MAX as u64).contains(&n)),
            "message" => v.as_str().is_some_and(|s| !s.contains('\0')),
            "plan" => v.get("operations").is_some_and(Value::is_array),
            "approve" | "git_init" => v.is_boolean(),
            "output_dir" if name == "hachi_export_clean" => {
                string(v) && Path::new(v.as_str().unwrap()).is_absolute()
            }
            "path" => relative(v),
            "guide" | "include_symbols" | "include_comments" => v.is_boolean(),
            "repo_dir" => string(v) && Path::new(v.as_str().unwrap()).is_absolute(),
            "output_path" | "output_dir" | "template_path" | "scope" => relative(v),
            "paths" => v
                .as_array()
                .is_some_and(|a| !a.is_empty() && a.len() <= 512 && a.iter().all(relative)),
            "substitutions" => v.as_object().is_some_and(|map| {
                map.iter()
                    .all(|(k, v)| !k.is_empty() && v.as_str().is_some_and(|s| !s.contains('\0')))
            }),
            "name" => {
                let target = args.get("target").and_then(Value::as_str).unwrap_or("");
                string(v)
                    && scaffold::valid_name(
                        v.as_str().unwrap(),
                        target,
                        args.get("kind").and_then(Value::as_str) == Some("module"),
                    )
            }
            "target" => string(v) && v.as_str().is_some_and(|t| t == t.trim()),
            _ => {
                string(v)
                    && choices(name, key).is_none_or(|list| list.contains(&v.as_str().unwrap()))
            }
        };
        if !valid {
            return Err(format!("invalid argument '{key}'"));
        }
    }
    Ok(())
}

pub(super) fn definitions(local: &Value, repo: &Value, relative: &Value) -> Vec<Value> {
    tools().map(|t| {
        let mut props=json!({});
        for &key in t.keys {
            props[key]=match key {
                "repo_dir" => repo.clone(),
                "scope" if t.name=="hachi_audit"=>json!({"type":"string","enum":["repo","target","module","feature","path","stack-upgrade"],"default":"repo"}),
                "path"=>relative.clone(),
                "output_dir" if t.name=="hachi_export_clean"=>json!({"type":"string","description":"Absolute path outside repo_dir, absent or empty."}),
                "approve"|"git_init"=>json!({"type":"boolean","default":false}),
                "count"=>json!({"type":"integer","minimum":1,"maximum":i32::MAX,"default":10}),
                "message"=>json!({"type":"string"}),
                "action" if t.name=="hachi_check_commits"=>json!({"type":"string","enum":choices(t.name,key),"default":"validate"}),
                "license"=>json!({"type":"string","enum":choices(t.name,key),"default":"Apache-2.0"}),
                "plan"=>plan_input(),
                "paths" => json!({"type":"array","items":relative,"minItems":1,"maxItems":512}),
                "substitutions"=>json!({"type":"object","additionalProperties":{"type":"string"}}),
                "include_symbols"|"include_comments"=>json!({"type":"boolean","default":true}),
                "template_path"|"output_dir"|"output_path"=>relative.clone(),
                "name"=>json!({"type":"string","pattern":scaffold::NAME_PATTERN,"maxLength":4096}),
                _ if choices(t.name,key).is_some()=>json!({"type":"string","enum":choices(t.name,key)}),
                _=>json!({"type":"string","minLength":1,"maxLength":4096}),
            };
        }
        let mut schema=json!({"type":"object","properties":props,"required":t.required,"additionalProperties":false});
        if t.name=="hachi_trace" {
            schema["anyOf"]=json!(["target","module","feature","path","contract","rule"].iter().map(|k|json!({"required":[k]})).collect::<Vec<_>>());
            schema["if"]=json!({"required":["symbol"]});
            schema["then"]=json!({"required":["path"]});
        }
        let annotations=if matches!(t.name,"hachi_apply_plan"|"hachi_export_clean") {
            json!({"readOnlyHint":false,"destructiveHint":t.name=="hachi_apply_plan","idempotentHint":false,"openWorldHint":false})
        } else {local.clone()};
        if t.name=="hachi_scaffold" {
            schema["oneOf"]=json!([
                {"properties":{"kind":{"const":"oss"},"output_dir":false,"feature":false}},
                {"required":["target","name"],"properties":{"kind":{"not":{"const":"oss"}},"license":false}}
            ]);
            schema["if"]=json!({"required":["target"],"properties":{"target":{"pattern":scaffold::target_pattern(true)}}});
            schema["then"]=json!({"properties":{"name":{"not":{"pattern":scaffold::reserved_names(true)}}}});
            schema["then"]["if"]=json!({"properties":{"kind":{"const":"module"}}});
            schema["then"]["then"]=json!({"properties":{"name":{"not":{"pattern":"-"}}}});
            schema["else"]=json!({
                "if":{"required":["target"],"properties":{"target":{"pattern":scaffold::target_pattern(false)}}},
                "then":{"properties":{"name":{"not":{"pattern":scaffold::reserved_names(false)}}}}
            });
        }
        json!({"name":t.name,"description":t.description,"annotations":annotations,"inputSchema":schema})
    }).collect()
}

fn plan_input() -> Value {
    let s = json!({"type":"string"});
    let digest = json!({"type":"string","pattern":"^[0-9a-f]{64}$"});
    json!({"type":"object","required":["operations"],"properties":{
        "idempotent":{"type":"boolean"},"replayable":{"type":"boolean"},"expected_snapshot_id":s,"expected_contract_fingerprint":s,"snapshot_id":s,"contract_fingerprint":s,"plan_sha256":digest,
        "read_preconditions":{"type":"array","items":{"type":"object","required":["path","kind"],
            "properties":{"path":s,"kind":{"enum":["exact_sha256","exists_regular_file"]},"sha256":digest},
            "if":{"properties":{"kind":{"const":"exact_sha256"}}},"then":{"required":["sha256"]}}},
        "operations":{"type":"array","items":{"type":"object","required":["path","action"],
            "properties":{"path":s,"action":{"enum":["create","update","delete","noop"]},"content":s,"diff":s,
            "base_sha256":{"type":["string","null"]},"pre_sha256":{"type":["string","null"]},
            "expected_sha256":digest,"post_sha256":digest},
            "if":{"properties":{"action":{"enum":["create","update"]}}},"then":{"required":["content"]}}}}})
}

// Supply a flat form alongside the deterministic questions. The client can
// present it when ready without a server request or a blocked reader.
pub(super) fn elicitation(result: &mut Value, supported: bool) {
    let result = if result.get("change_plan").is_some_and(Value::is_object) {
        &mut result["change_plan"]
    } else {
        result
    };
    let Some(questions) = result.get("next_questions").and_then(Value::as_array) else {
        return;
    };
    if supported && !questions.is_empty() {
        let properties: Map<_, _> = questions
            .iter()
            .enumerate()
            .map(|(i, q)| {
                (
                    format!("answer_{}", i + 1),
                    json!({"type":"string","title":q["kind"],"description":q["prompt"]}),
                )
            })
            .collect();
        result["elicitation_schema"] = record(Value::Object(properties));
    }
    result["elicitation_supported"] = json!(supported);
}

fn record(properties: Value) -> Value {
    let required: Vec<_> = properties.as_object().unwrap().keys().collect();
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}

pub(super) fn schema(name: &str) -> Value {
    let s = json!({"type":"string"});
    let n = json!({"type":"integer","minimum":0});
    let strings = json!({"type":"array","items":s});
    let list = |item: Value| json!({"type":"array","items":item});
    if name == "hachi_check_commits" {
        return json!({"type":"object","additionalProperties":false,"required":["action"],
            "properties":{"action":{"enum":["guidelines","validate"]},"guidelines":{"type":"object"},
                "valid":{"type":"boolean"},"checked":n,"violations":list(record(json!({
                    "commit":{"type":["string","null"]},"code":s,"message":s
                }))),"guidance":workflow::guidance_schema()},
            "oneOf":[{"required":["guidelines"]},{"required":["valid","checked","violations"]}]});
    }
    if name == "hachi_export_clean" {
        let mut out = record(json!({
            "dry_run":{"type":"boolean"},"output_dir":s,"git_init":{"type":"boolean"},"tag":{"type":["string","null"]},
            "files_to_export":strings,"files_stripped":strings,"markers_stripped":list(record(json!({"path":s,"line":n}))),
            "clean_export":{"type":"boolean"},"remaining_traces":list(json!({"type":"object"})),
            "oss_hygiene":record(json!({"clean":{"type":"boolean"},"warnings":list(json!({"type":"object"}))})),
            "audit_summary":record(json!({"available":{"type":"boolean"},"clean":{"type":"boolean"},"total":n,"structural":n,"documentation":n,"contract":n,"override":n}))
        }));
        out["properties"]["guidance"] = workflow::guidance_schema();
        return out;
    }
    if matches!(name, "hachi_audit" | "hachi_trace" | "hachi_apply_plan") {
        let obj = json!({"type":"object"});
        let rows = list(obj.clone());
        let mut properties = json!({"snapshot_id":s,"contract_fingerprint":s,"guidance":workflow::guidance_schema()});
        let mut schema = json!({"type":"object"});
        match name {
            "hachi_trace" => {
                for key in ["targets", "features", "consumers", "docs", "tests"] {
                    properties[key] = strings.clone();
                }
                for key in [
                    "modules",
                    "contracts",
                    "rules",
                    "files",
                    "symbols",
                    "warnings",
                ] {
                    properties[key] = rows.clone();
                }
                properties["code_intelligence"] = obj;
                schema["required"] = json!([
                    "snapshot_id",
                    "contract_fingerprint",
                    "targets",
                    "modules",
                    "contracts",
                    "rules",
                    "files",
                    "symbols",
                    "features",
                    "consumers",
                    "docs",
                    "tests",
                    "warnings"
                ]);
            }
            "hachi_apply_plan" => {
                properties["status"] = json!({"enum":["dry_run","applied","error"]});
                properties["dry_run"] = json!({"type":"boolean"});
                properties["summary"] = record(json!({"create":n,"update":n,"delete":n,"noop":n}));
                properties["warnings"] = strings;
                for key in ["code", "message", "rollback"] {
                    properties[key] = s.clone();
                }
                schema["oneOf"] = json!([{"required":["status","dry_run","summary","snapshot_id","contract_fingerprint"]},{"required":["status","code","message","rollback"]}]);
            }
            _ => {
                properties["version"] = json!({"const":"2.1.0"});
                for key in ["status", "text", "scope", "$schema"] {
                    properties[key] = s.clone();
                }
                for key in ["findings", "migration_tasks", "runs"] {
                    properties[key] = rows.clone();
                }
                properties["change_plan"] = json!({"type":["object","null"]});
                properties["summary"] =
                    record(json!({"total":n,"by_severity":obj,"by_category":obj}));
                schema["oneOf"] = json!([{"required":["status","summary","snapshot_id","contract_fingerprint","findings","migration_tasks"]},{"required":["version","runs"]},{"required":["text","snapshot_id"]}]);
            }
        }
        schema["properties"] = properties;
        return schema;
    }
    let mut binding = record(
        json!({"target":s,"role":s,"source":s,"provenance":{"type":"string","enum":["Declared","Derived","Inferred","Unresolved"]}}),
    );
    binding["properties"]["module"] = s.clone();
    let mut props =
        json!({"snapshot_id":s,"warnings":list(record(json!({"code":s,"message":s,"source":s})))});
    if !matches!(name, "hachi_resolve_contract" | "hachi_inspect_artifacts") {
        props["contract_fingerprint"] = s.clone();
        props["schema_version"] = json!({"type":"string","const":"hachi.change_plan/v1"});
        let nullable = json!({"type":["string","null"]});
        props["scope"] = json!({"type":"object","required":["kind"],"additionalProperties":false,"properties":{
            "kind":{"type":"string","enum":["repository","target","feature","module","artifact"]},
            "target":nullable,"feature":nullable,"contract":nullable,"name":s,"path":s}});
        props["idempotent"] = json!({"type":"boolean"});
        props["summary"] =
            record(json!({"create":n,"update":n,"noop":n,"warnings":n,"unresolved_questions":n}));
        props["next_questions"] = list(record(
            json!({"kind":s,"source":s,"prompt":s,"value_type":s}),
        ));
        props["operations"] = list(record(
            json!({"path":s,"action":{"type":"string","enum":["create","update","noop"]},"owner_target":s,
            "pre_sha256":{"type":["string","null"]},"base_sha256":{"type":["string","null"]},"post_sha256":s,"content":s,"provenance":strings}),
        ));
        props["operations"]["items"]["properties"]["diff"] = s.clone();
    }
    if name == "hachi_resolve_contract" {
        props["contracts"] = list(record(
            json!({"id":s,"path":s,"owners":strings,"producers":strings,"consumers":strings,"bindings":list(binding.clone())}),
        ));
        props["bindings"] = list(binding);
        for field in ["producers", "consumers", "owners"] {
            props[field] = strings.clone();
        }
        props["conflicts"] = props["warnings"].clone();
    }
    if matches!(name, "hachi_docs" | "hachi_inspect_artifacts") {
        let coverage = record(json!({"files":n,"symbols":n,"documented":n,"matched":n,"drift":n}));
        let section =
            record(json!({"name":s,"required":{"type":"boolean"},"type":s,"validation":s}));
        props["schemas"] = list(record(
            json!({"path":s,"kind":s,"format":s,"sections":list(section),"required":strings,"sources":strings}),
        ));
        let fields = &mut props["schemas"]["items"]["properties"];
        fields["section_min_words"] = json!({"type":"object","additionalProperties":n});
        fields["date_format"] = json!({"type":["string","null"]});
        fields["date_example"] = s.clone();
        let nullable = json!({"type":["string","null"]});
        let mut symbol = record(
            json!({"kind":s,"name":s,"parameters":strings,"return_type":nullable,"throws":{"type":"boolean"},"line":n,"schema":nullable}),
        );
        symbol["properties"]["comment"] = s.clone();
        symbol["properties"]["annotations"] = strings.clone();
        let comment = record(json!({"line":n,"text":s}));
        props["files"] = list(record(
            json!({"path":s,"owner_target":s,"language":s,"symbols":list(symbol),"comments":list(comment),"coverage":coverage}),
        ));
        props["findings"] = list(record(
            json!({"path":s,"line":n,"symbol":s,"code":s,"detail":s}),
        ));
        props["renderings"] = list(record(json!({"path":s,"line":n,"symbol":s,"comment":s})));
        props["coverage"] = coverage;
    }
    let mut out = record(props);
    if out["properties"].get("next_questions").is_some() {
        out["properties"]["elicitation_supported"] = json!({"type":"boolean"});
        out["properties"]["elicitation_schema"] = json!({"type":"object"});
    }
    out["properties"]["guidance"] = workflow::guidance_schema();
    out
}

pub(super) fn body(value: &mut Value) -> std::result::Result<ToolBody, ToolCallError> {
    // Leave room for the apply envelope and repository path. Diffs are
    // presentation only. Never trim content, operations or preconditions.
    let plan = if value["change_plan"].is_object() {
        &mut value["change_plan"]
    } else {
        &mut *value
    };
    // Read-only documentation responses also have an empty operations list.
    if plan["schema_version"] == "hachi.change_plan/v1"
        && plan["operations"]
            .as_array()
            .is_some_and(|ops| !ops.is_empty())
    {
        let limit = MAX_RPC_FRAME_BYTES - 32 * 1024;
        if encode_within(plan, limit).is_none() {
            for op in plan["operations"].as_array_mut().unwrap() {
                op.as_object_mut().unwrap().remove("diff");
            }
            if encode_within(plan, limit).is_none() {
                return Err(ToolCallError::ToolError(HachiError::InvalidArgument(
                    "plan exceeds the apply request limit, narrow the request".into(),
                )));
            }
        }
    }
    let mut output = BoundedBuffer::new((MAX_RESPONSE_BYTES - 4096) / 3);
    serde_json::to_writer(&mut output, value).map_err(|_| {
        ToolCallError::ToolError(HachiError::InvalidArgument(
            "preview exceeds response budget, narrow the request".into(),
        ))
    })?;
    Ok(ToolBody::ok(
        String::from_utf8(output.into_bytes()).unwrap(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcp_infrastructure::Endpoint;
    use shared_text_infrastructure::regex;

    #[test]
    fn only_applicable_operations_need_to_fit_an_apply_request() {
        let large = "x".repeat(MAX_RPC_FRAME_BYTES);
        let mut audit =
            json!({"schema_version":"hachi.change_plan/v1","operations":[],"findings":[large]});
        assert!(body(&mut audit).is_ok());
        let mut report = json!({"findings":[large],"change_plan":{"schema_version":"hachi.change_plan/v1","operations":[{"content":"x"}]}});
        assert!(body(&mut report).is_ok());
        let mut plan =
            json!({"schema_version":"hachi.change_plan/v1","operations":[{"content":large}]});
        assert!(body(&mut plan).is_err());
        assert!(body(&mut json!({"change_plan":plan})).is_err());
    }

    #[test]
    fn scaffold_schema_matches_identifier_checks() {
        let definitions = definitions(&Value::Null, &Value::Null, &Value::Null);
        let schema = &definitions
            .iter()
            .find(|t| t["name"] == "hachi_scaffold")
            .unwrap()["inputSchema"];
        let pattern = |v: &Value| regex::Regex::new(v["pattern"].as_str().unwrap()).unwrap();
        // JSON Schema "properties" alone is true when target is absent.
        for branch in [&schema["if"], &schema["else"]["if"]] {
            assert_eq!(branch["required"], json!(["target"]));
        }
        let oss = json!({"kind":"oss","name":"match"});
        assert!(validate("hachi_scaffold", oss.as_object().unwrap()).is_ok());
        let name = pattern(&schema["properties"]["name"]);
        let kotlin = pattern(&schema["if"]["properties"]["target"]);
        let rust = pattern(&schema["else"]["if"]["properties"]["target"]);
        let dash = pattern(&schema["then"]["then"]["properties"]["name"]["not"]);
        for target in [
            "rust-backend",
            "wasm-runtime",
            "kotlin-app",
            "wear-app",
            "swift-app",
        ] {
            let reserved = if kotlin.is_match(target) {
                Some(pattern(&schema["then"]["properties"]["name"]["not"]))
            } else if rust.is_match(target) {
                Some(pattern(
                    &schema["else"]["then"]["properties"]["name"]["not"],
                ))
            } else {
                None
            };
            for candidate in [
                "_", "_8", "123", "class", "type", "Mod", "Self_", "my-loan", "Borrow", "Box",
                "match", "when",
            ] {
                for kind in ["feature", "module"] {
                    let args = json!({"kind":kind,"target":target,"name":candidate});
                    let package = kotlin.is_match(target) && kind == "module";
                    assert_eq!(
                        name.is_match(candidate)
                            && !reserved.as_ref().is_some_and(|r| r.is_match(candidate))
                            && !(package && dash.is_match(candidate)),
                        validate("hachi_scaffold", args.as_object().unwrap()).is_ok(),
                        "{target} {kind} {candidate}"
                    );
                }
            }
        }
    }

    #[test]
    fn module_keywords_and_packages_follow_the_target_language() {
        for name in ["Box", "match"] {
            assert!(scaffold::valid_name(name, "swift-app", true));
            assert!(!scaffold::valid_name(name, "rust-sdk", true));
        }
        for target in ["kotlin-app", "kotlin-sdk", "wear-app"] {
            assert!(!scaffold::valid_name("loan-ui", target, true));
            assert!(!scaffold::valid_name("when", target, true));
            assert!(scaffold::valid_name("match", target, true));
        }
    }

    #[test]
    fn cancellation_suppresses_every_compiler_reply() {
        let mut server = McpServer::new(true);
        server.protocol_version = Some(DEFAULT_PROTOCOL_VERSION);
        let mut batch_server = McpServer::new(true);
        batch_server.protocol_version = Some("2025-03-26");
        for tool in tools() {
            let mut args = json!({});
            for &key in tool.required {
                args[key] = json!(choices(tool.name, key).map_or("example", |choices| choices[0]));
            }
            if tool.required.contains(&"repo_dir") {
                args["repo_dir"] = json!(std::env::temp_dir());
            }
            if tool.name == "hachi_scaffold" {
                args["kind"] = json!("oss");
            }
            if tool.name == "hachi_export_clean" {
                args["output_dir"] = json!(std::env::temp_dir().join("example"));
            }
            if tool.name == "hachi_apply_plan" {
                args["plan"] = json!({"operations":[]});
            }
            if tool.name == "hachi_trace" {
                args["target"] = json!("rust-backend");
            }
            let msg = json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":tool.name,"arguments":args}});
            assert!(server.accepts_tool(&json!(7), msg["params"].as_object().unwrap()));
            let cancelled = Arc::new(AtomicBool::new(true));
            assert!(
                server
                    .handle_request("tools/call", json!(7), &msg, Some(&cancelled), &|_| {})
                    .is_none()
            );
            // A batch registers its IDs before applying cancellation notifications.
            let cancel = json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":7}});
            assert!(batch_server.handle_message(&json!([msg, cancel])).is_none());
        }
    }
}
