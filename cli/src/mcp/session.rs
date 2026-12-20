//! Negotiate a revision once per connection, then route validated MCP requests.
use super::*;
use mcp_presentation::protocol;

/// JSON-RPC error code for a request that needs an initialized session (as in LSP).
const SERVER_NOT_INITIALIZED: i64 = -32002;

impl mcp_infrastructure::Endpoint for McpServer {
    fn snapshot(&self) -> Self {
        Self {
            offline: self.offline,
            graphs: self.graphs.clone(),
            workflows: self.workflows.clone(),
            elicitation: self.elicitation,
            input_closed: self.input_closed.clone(),
            protocol_version: self.protocol_version,
        }
    }

    fn input_closed(&self) -> &AtomicBool {
        &self.input_closed
    }

    fn protocol_version(&self) -> Option<&str> {
        self.protocol_version
    }

    /// Check the params envelope before reserving a worker, including in a batch.
    fn accepts_tool(&self, id: &Value, params: &Map<String, Value>) -> bool {
        self.begin_tool_call(id, params).is_ok()
    }

    fn handle_request(
        &mut self,
        method: &str,
        id: Value,
        msg: &Value,
        flag: Option<&Arc<AtomicBool>>,
        notify: &dyn Fn(&Value),
    ) -> Option<Value> {
        match method {
            "initialize" => {
                // The negotiated revision holds for the whole session.
                if let Some(negotiated) = self.protocol_version {
                    return Some(jsonrpc_error(
                        id,
                        -32600,
                        &format!(
                            "invalid request: the session is already initialized (protocol revision {negotiated}); 'initialize' is accepted once per session"
                        ),
                    ));
                }
                let requested_version = match extract_object_params(msg.get("params"))
                    .and_then(validate_initialize_params)
                {
                    Ok(version) => version,
                    Err(msg) => return Some(jsonrpc_error(id, -32602, msg)),
                };
                let negotiated = protocol::negotiate(requested_version);
                self.protocol_version = Some(negotiated);
                self.elicitation = self.structured_output()
                    && msg["params"]["capabilities"]["elicitation"]
                        .as_object()
                        .is_some_and(|caps| {
                            caps.is_empty() || caps.get("form").is_some_and(Value::is_object)
                        });
                Some(jsonrpc_ok(
                    id,
                    json!({
                        "protocolVersion": negotiated,
                        "capabilities": {
                            "resources": {},
                            "prompts": {"listChanged": false},
                            "tools": {
                                "listChanged": false
                            }
                        },
                        "serverInfo": {
                            "name": "hachi",
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "instructions": "Scoped query and gate-runner MCP server for the hachi stack. Start with hachi_project_context(repo_path) to discover the pinned stack version and active targets; all queries are strictly scoped to the repository's active targets. Queries and preview tools are read-only. hachi_apply_plan and hachi_export_clean write only with explicit approval. Workflow tools keep session state in memory. hachi_run_gates executes the pinned stack's gate scripts as subprocesses."
                    }),
                ))
            }
            "ping" => {
                if let Err(msg) = extract_object_params(msg.get("params")) {
                    return Some(jsonrpc_error(id, -32602, msg));
                }
                Some(jsonrpc_ok(id, json!({})))
            }
            "tools/list"
            | "tools/call"
            | "prompts/list"
            | "prompts/get"
            | "resources/templates/list"
            | "resources/list"
            | "resources/read" => {
                if self.protocol_version.is_none() {
                    return Some(jsonrpc_error(
                        id,
                        SERVER_NOT_INITIALIZED,
                        &format!("server not initialized: send 'initialize' before '{method}'"),
                    ));
                }
                let params = match extract_object_params(msg.get("params")) {
                    Ok(params) => params,
                    Err(msg) => return Some(jsonrpc_error(id, -32602, msg)),
                };
                match method {
                    "tools/call" => self.answer_tool_call(id, params, flag, notify),
                    "prompts/list" | "prompts/get" => Some(prompts::answer(id, method, params)),
                    "resources/read" => Some(self.read_resource(id, params)),
                    "resources/list" => Some(self.list_resources(id, params)),
                    _ if params.contains_key("cursor") => Some(jsonrpc_error(
                        id,
                        -32602,
                        &format!(
                            "invalid params: unknown cursor ({method} returns one page and issues no cursor)"
                        ),
                    )),
                    "resources/templates/list" => Some(jsonrpc_ok(id, resources::templates())),
                    _ => Some(jsonrpc_ok(id, json!({"tools": self.list_tools()}))),
                }
            }
            _ => Some(jsonrpc_error(
                id,
                -32601,
                &format!("method not found: {method}"),
            )),
        }
    }
}

impl McpServer {
    pub(super) fn structured_output(&self) -> bool {
        protocol::structured_output(self.protocol_version)
    }
}

/// Check the fields every MCP revision requires in `initialize` params and return the client's
/// requested protocol revision.
fn validate_initialize_params(
    params: &Map<String, Value>,
) -> std::result::Result<&str, &'static str> {
    let Some(Value::String(version)) = params.get("protocolVersion") else {
        return Err("invalid params: initialize requires string 'protocolVersion'");
    };
    if !params.get("capabilities").is_some_and(Value::is_object) {
        return Err("invalid params: initialize requires object 'capabilities'");
    }
    let Some(Value::Object(client_info)) = params.get("clientInfo") else {
        return Err("invalid params: initialize requires object 'clientInfo'");
    };
    if !["name", "version"]
        .iter()
        .all(|key| client_info.get(*key).is_some_and(Value::is_string))
    {
        return Err("invalid params: initialize 'clientInfo' requires string 'name' and 'version'");
    }
    Ok(version)
}
