//! Resolve validated arguments and call the host's existing feature handlers.
use super::*;
use crate::graph::{DEFAULT_BYTES, ImpactFilter, MAX_BYTES, MIN_BYTES};
use crate::query;
use mcp_presentation::tools::{ALLOWED_GATES, graph_fields};
use shared_serialization_infrastructure::serde_json;

impl McpServer {
    /// Run tool `name` and return its result as JSON text.
    pub(super) fn dispatch_tool(
        &mut self,
        name: &str,
        args: &Map<String, Value>,
    ) -> std::result::Result<ToolBody, ToolCallError> {
        if compiler::keys(name).is_some() {
            let repo = Path::new(args.get("repo_dir").and_then(Value::as_str).unwrap_or("."));
            let mut result = if name == "hachi_export_clean" {
                serde_json::from_value::<crate::export::Export>(Value::Object(args.clone()))
                    .map_err(|e| HachiError::InvalidArgument(e.to_string()))
                    .and_then(|export| export.run())
            } else if name == "hachi_check_commits" {
                crate::commits::check(
                    repo,
                    args.get("action").and_then(Value::as_str) == Some("guidelines"),
                    args.get("message").and_then(Value::as_str),
                    args.get("base_ref").and_then(Value::as_str),
                    args.get("count").and_then(Value::as_u64).unwrap_or(10),
                )
            } else if name == "hachi_apply_plan" {
                self.graphs
                    .apply_plan(repo, args, &self.input_closed)
                    .map(catalog_presentation::apply::Reply::from)
                    .map(compiler::apply_response)
            } else {
                self.graphs.compile_tool(
                    repo,
                    catalog_presentation::compiler::command(name)
                        .expect("validated catalog command"),
                    args,
                )
            }
            .map_err(ToolCallError::ToolError)?;
            compiler::elicitation(&mut result, self.elicitation);
            let mut body = compiler::body(&mut result)?;
            body.is_error = name == "hachi_apply_plan" && result["status"] == "error";
            return Ok(body);
        }
        // `repo_path` selects the repository, so it is used byte-for-byte as given: trimming
        // would silently redirect `consumer ` to its sibling `consumer`. It must be absolute, as
        // advertised: a relative path would resolve against this server's working directory.
        let repo_key = if graph_fields(name).is_some()
            || name == "hachi_workflow_start"
            || name.starts_with("hachi_blocks_")
        {
            "repo_dir"
        } else {
            "repo_path"
        };
        let repo_path = || -> std::result::Result<&Path, ToolCallError> {
            match args.get(repo_key) {
                Some(Value::String(s))
                    if !s.contains('\0') && Path::new(s.as_str()).is_absolute() =>
                {
                    Ok(Path::new(s))
                }
                _ => Err(ToolCallError::InvalidParams(format!(
                    "tool '{name}' requires string argument '{repo_key}' holding an absolute path without NUL bytes"
                ))),
            }
        };
        // Identifier arguments (target, rule) are normalized by trimming; a gate is not (see
        // `hachi_run_gates`).
        let req_str = |key: &str| -> std::result::Result<&str, ToolCallError> {
            match args.get(key) {
                Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim()),
                _ => Err(ToolCallError::InvalidParams(format!(
                    "tool '{name}' requires non-empty string argument '{key}'"
                ))),
            }
        };
        // An optional argument is either omitted or a string; the schemas advertise no `null`.
        let opt_str = |key: &str| -> std::result::Result<Option<&str>, ToolCallError> {
            match args.get(key) {
                None => Ok(None),
                Some(Value::String(s)) => {
                    let t = s.trim();
                    Ok(if t.is_empty() { None } else { Some(t) })
                }
                Some(_) => Err(ToolCallError::InvalidParams(format!(
                    "argument '{key}' for tool '{name}' must be a string when present"
                ))),
            }
        };
        // An optional whole-number argument at least `min`; the schemas advertise no `null`.
        let opt_uint = |key: &str, min: u64| -> std::result::Result<Option<usize>, ToolCallError> {
            match args.get(key) {
                None => Ok(None),
                Some(Value::Number(n)) => match n.as_u64().or_else(|| {
                    // JSON Schema also accepts integral decimal and exponent forms.
                    let value = n.as_f64()?;
                    (value.fract() == 0.0 && (0.0..u64::MAX as f64).contains(&value))
                        .then_some(value as u64)
                }) {
                    Some(value) if value >= min => {
                        Ok(Some(usize::try_from(value).map_err(|_| {
                            ToolCallError::InvalidParams(format!(
                                "argument '{key}' for tool '{name}' is too large"
                            ))
                        })?))
                    }
                    _ => Err(ToolCallError::InvalidParams(format!(
                        "argument '{key}' for tool '{name}' must be an integer at least {min} when present"
                    ))),
                },
                Some(_) => Err(ToolCallError::InvalidParams(format!(
                    "argument '{key}' for tool '{name}' must be an integer when present"
                ))),
            }
        };

        let paths = |key: &str| -> std::result::Result<Vec<&str>, ToolCallError> {
            match args.get(key) {
                None => Ok(Vec::new()),
                Some(Value::Array(items)) => items
                    .iter()
                    .map(|v| {
                        v.as_str().ok_or_else(|| {
                            ToolCallError::InvalidParams(format!("{key} must contain only strings"))
                        })
                    })
                    .collect(),
                _ => Err(ToolCallError::InvalidParams(format!(
                    "{key} must be an array of relative paths"
                ))),
            }
        };
        // Validate without trimming: a path's spaces are significant and control
        // characters in a ref must be rejected before invoking Git.
        let exact = |key: &str| -> std::result::Result<&str, ToolCallError> {
            req_str(key)?;
            Ok(args[key].as_str().unwrap())
        };
        let optional = |key: &str| args.contains_key(key).then(|| exact(key)).transpose();
        let max_bytes = || {
            let max = opt_uint("max_bytes", MIN_BYTES as u64)?.unwrap_or(DEFAULT_BYTES);
            if max > MAX_BYTES {
                return Err(ToolCallError::InvalidParams(format!(
                    "max_bytes must be at most {MAX_BYTES}"
                )));
            }
            Ok(max)
        };
        // Only argument validation is a protocol error. Failures depending on
        // the repository (including inactive targets) are tool errors.
        let invalid = |e: HachiError| ToolCallError::InvalidParams(e.to_string());
        let graph_result =
            |result: Result<String>| result.map(ToolBody::ok).map_err(ToolCallError::ToolError);
        let offline = self.offline
            || args.contains_key("token")
            || args.get("guide") == Some(&Value::Bool(true));

        match name {
            "hachi_workflow_start" => {
                let cwd;
                let repo = if args.contains_key(repo_key) {
                    repo_path()?
                } else {
                    cwd = std::env::current_dir()
                        .map_err(|e| ToolCallError::Internal(e.to_string()))?;
                    &cwd
                };
                self.workflows.start(&self.graphs, args, repo, max_bytes()?)
            }
            "hachi_workflow_step" => self.workflows.step(&self.graphs, args, max_bytes()?),
            "hachi_project_context" => {
                let res = query::project_context(repo_path()?, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res).map(ToolBody::ok)
            }
            "hachi_list_rules" => {
                let target = if args.contains_key("target") {
                    Some(req_str("target")?)
                } else {
                    None
                };
                let filter = query::RuleListFilter {
                    category: opt_str("category")?,
                    query: opt_str("query")?,
                    offset: opt_uint("offset", 0)?,
                    limit: opt_uint("limit", 1)?,
                };
                let res = query::list_rules(repo_path()?, target, &filter, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res).map(ToolBody::ok)
            }
            "hachi_task_pack" => {
                let repo = repo_path()?;
                let files = paths("files")?;
                let filter = query::TaskPackFilter {
                    task: req_str("task")?,
                    target: args
                        .contains_key("target")
                        .then(|| req_str("target"))
                        .transpose()?,
                    files: &files,
                    category: opt_str("category")?,
                    max_bytes: opt_uint("max_bytes", MIN_BYTES as u64)?,
                };
                filter.validate().map_err(invalid)?;
                graph_result(self.graphs.pack(repo, &filter))
            }
            "hachi_expand_sections" => {
                let repo = repo_path()?;
                let ids: Vec<String> = match args.get("ids") {
                    Some(Value::Array(items)) if !items.is_empty() => items
                        .iter()
                        .map(|v| {
                            v.as_str()
                                .filter(|s| !s.trim().is_empty())
                                .map(str::to_owned)
                                .ok_or_else(|| {
                                    ToolCallError::InvalidParams(
                                        "ids must be non-empty strings".into(),
                                    )
                                })
                        })
                        .collect::<std::result::Result<Vec<_>, _>>()?,
                    _ => {
                        return Err(ToolCallError::InvalidParams(
                            "ids must be a non-empty array of section_id strings".into(),
                        ));
                    }
                };
                let snapshot = opt_str("snapshot_id")?;
                let max = opt_uint("max_bytes", MIN_BYTES as u64)?;
                graph_result(self.graphs.expand_sections(repo, &ids, snapshot, max))
            }
            "hachi_check_file" => {
                let path = exact("path")?;
                crate::graph::relative(path).map_err(invalid)?;
                graph_result(self.graphs.check_file(repo_path()?, path, max_bytes()?))
            }
            "hachi_review_diff" => {
                let untracked = match args.get("include_untracked") {
                    None => true,
                    Some(Value::Bool(b)) => *b,
                    _ => {
                        return Err(ToolCallError::InvalidParams(
                            "include_untracked must be a boolean".into(),
                        ));
                    }
                };
                let base = optional("base_ref")?;
                crate::graph::validate_base(base).map_err(invalid)?;
                graph_result(
                    self.graphs
                        .review_diff(repo_path()?, base, untracked, max_bytes()?),
                )
            }
            "hachi_impact" => {
                let files = paths("paths")?;
                let filter = ImpactFilter {
                    paths: &files,
                    contract: optional("contract")?,
                    rule: optional("rule")?,
                    target: args
                        .contains_key("target")
                        .then(|| req_str("target"))
                        .transpose()?,
                };
                let depth = opt_uint("max_depth", 1)?.unwrap_or(2);
                filter.validate(depth).map_err(invalid)?;
                graph_result(
                    self.graphs
                        .impact(repo_path()?, &filter, depth, max_bytes()?),
                )
            }
            "hachi_get_rule" => {
                let target = req_str("target")?;
                let rule_id = req_str("rule_id")?;
                let res = query::get_rule(repo_path()?, target, rule_id, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res).map(ToolBody::ok)
            }
            "hachi_get_folder_structure" => {
                let target = req_str("target")?;
                let category = opt_str("category")?;
                let res = query::get_folder_structure(repo_path()?, target, category, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res).map(ToolBody::ok)
            }
            "hachi_get_template" => {
                let target = req_str("target")?;
                // The template path keeps its exact spelling (it is validated as a path later).
                let path = match args.get("path") {
                    None => "",
                    Some(Value::String(s)) => s.as_str(),
                    Some(_) => {
                        return Err(ToolCallError::InvalidParams(
                            "argument 'path' for tool 'hachi_get_template' must be a string when present"
                                .to_string(),
                        ));
                    }
                };
                let res = query::get_template(repo_path()?, target, path, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res).map(ToolBody::ok)
            }
            "hachi_get_compliance_checklist" => {
                let target = req_str("target")?;
                let filter = query::ComplianceFilter {
                    category: opt_str("category")?,
                    query: opt_str("query")?,
                };
                let res = query::get_compliance_checklist(repo_path()?, target, &filter, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res).map(ToolBody::ok)
            }
            "hachi_run_gates" => {
                // A gate is one of the advertised enum values exactly, as a client validating
                // the schema checks it: ` check ` is no gate.
                let gate = match args.get("gate") {
                    Some(Value::String(gate)) if ALLOWED_GATES.contains(&gate.as_str()) => gate,
                    _ => {
                        return Err(ToolCallError::InvalidParams(format!(
                            "tool '{name}' requires string argument 'gate' holding exactly one of: {}",
                            ALLOWED_GATES.join(", ")
                        )));
                    }
                };
                let res = query::run_gates(repo_path()?, gate, offline)
                    .map_err(ToolCallError::ToolError)?;
                // A failed or timed-out gate is an MCP tool error, and the JSON body still
                // carries the full report (`passed`, `exit_code`, `timed_out`, `stdout`, `stderr`).
                let is_error = !res.passed || res.timed_out;
                to_pretty_json(&res).map(|text| ToolBody { text, is_error })
            }
            "hachi_blocks_search" => {
                let repo = repo_path()?;
                let str_vec = |key: &str| -> std::result::Result<Vec<String>, ToolCallError> {
                    Ok(paths(key)?.into_iter().map(str::to_owned).collect())
                };
                let path_vec =
                    |key: &str| -> std::result::Result<Vec<std::path::PathBuf>, ToolCallError> {
                        Ok(paths(key)?
                            .into_iter()
                            .map(std::path::PathBuf::from)
                            .collect())
                    };
                let installable_only = match args.get("installable_only") {
                    None => false,
                    Some(Value::Bool(b)) => *b,
                    Some(_) => {
                        return Err(ToolCallError::InvalidParams(
                            "installable_only must be a boolean".into(),
                        ));
                    }
                };
                let limit = opt_uint("limit", 1)?.unwrap_or(10);
                if limit > blocks_application::domain::search::SearchQuery::MAX_LIMIT {
                    return Err(ToolCallError::InvalidParams(format!(
                        "limit must be in 1..={} (got {limit})",
                        blocks_application::domain::search::SearchQuery::MAX_LIMIT
                    )));
                }
                let query = blocks_application::domain::search::SearchQuery {
                    query: opt_str("query")?.unwrap_or_default().to_owned(),
                    target: opt_str("target")?.map(str::to_owned),
                    language: opt_str("language")?.map(str::to_owned),
                    layer: opt_str("layer")?.map(str::to_owned),
                    role: crate::blocks::parse_opt_role(opt_str("role")?).map_err(invalid)?,
                    provider: opt_str("provider")?.map(str::to_owned),
                    msrv: opt_str("msrv")?.map(str::to_owned),
                    license_allowlist: str_vec("licenses")?,
                    mode: crate::blocks::parse_opt_mode(opt_str("mode")?).map_err(invalid)?,
                    installable_only,
                    required_features: str_vec("features")?,
                    cursor: opt_str("cursor")?.map(str::to_owned),
                    limit,
                    max_bytes: max_bytes()?,
                };
                let text = crate::blocks::mcp_search(
                    repo,
                    query,
                    path_vec("extra_catalogs")?,
                    path_vec("cache_dirs")?,
                )
                .map_err(ToolCallError::ToolError)?;
                Ok(ToolBody::ok(text))
            }
            "hachi_blocks_show" => {
                let repo = repo_path()?;
                let id = req_str("id")?;
                let path_vec =
                    |key: &str| -> std::result::Result<Vec<std::path::PathBuf>, ToolCallError> {
                        Ok(paths(key)?
                            .into_iter()
                            .map(std::path::PathBuf::from)
                            .collect())
                    };
                let val = crate::blocks::mcp_show(
                    repo,
                    id,
                    path_vec("extra_catalogs")?,
                    path_vec("cache_dirs")?,
                )
                .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&val).map(ToolBody::ok)
            }
            "hachi_blocks_install" => {
                let repo = repo_path()?;
                let str_vec = |key: &str| -> std::result::Result<Vec<String>, ToolCallError> {
                    Ok(paths(key)?.into_iter().map(str::to_owned).collect())
                };
                let path_vec =
                    |key: &str| -> std::result::Result<Vec<std::path::PathBuf>, ToolCallError> {
                        Ok(paths(key)?
                            .into_iter()
                            .map(std::path::PathBuf::from)
                            .collect())
                    };
                let coordinate_upgrades = match args.get("coordinate_upgrades") {
                    None => false,
                    Some(Value::Bool(b)) => *b,
                    Some(_) => {
                        return Err(ToolCallError::InvalidParams(
                            "coordinate_upgrades must be a boolean".into(),
                        ));
                    }
                };
                let ref_source = opt_str("reference_source")?
                    .map(crate::blocks::parse_ref_source)
                    .transpose()
                    .map_err(invalid)?;
                let req = blocks_application::install::InstallRequest {
                    block_id: req_str("id")?.to_owned(),
                    target: req_str("target")?.to_owned(),
                    workspace_root: opt_str("workspace_root")?.map(str::to_owned),
                    mode: crate::blocks::parse_opt_mode(opt_str("mode")?).map_err(invalid)?,
                    reference_source: ref_source,
                    reference_git_override: opt_str("reference_git_url")?.map(str::to_owned),
                    requested_features: str_vec("features")?,
                    msrv: opt_str("msrv")?.map(str::to_owned),
                    license_allowlist: str_vec("licenses")?,
                    coordinate_upgrades,
                    expected_plan_sha256: opt_str("plan_sha256")?.map(str::to_owned),
                };
                let (val, ok) = crate::blocks::mcp_install_preview(
                    &self.graphs,
                    repo,
                    req,
                    path_vec("extra_catalogs")?,
                    path_vec("cache_dirs")?,
                )
                .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&val).map(|text| ToolBody {
                    text,
                    is_error: !ok,
                })
            }
            "hachi_blocks_verify" => {
                let repo = repo_path()?;
                let path_vec =
                    |key: &str| -> std::result::Result<Vec<std::path::PathBuf>, ToolCallError> {
                        Ok(paths(key)?
                            .into_iter()
                            .map(std::path::PathBuf::from)
                            .collect())
                    };
                let (val, ok) = crate::blocks::mcp_verify(
                    repo,
                    path_vec("extra_catalogs")?,
                    path_vec("cache_dirs")?,
                )
                .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&val).map(|text| ToolBody {
                    text,
                    is_error: !ok,
                })
            }
            other => Err(ToolCallError::InvalidParams(format!(
                "unknown tool '{other}'"
            ))),
        }
    }
}
