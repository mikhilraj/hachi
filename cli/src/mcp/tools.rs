//! Validate tool calls and map handler results to the negotiated MCP reply format.
use super::*;
use crate::proc::CancelScope;
use mcp_infrastructure::encoding::BoundedBuffer;
use mcp_presentation::{
    protocol::TOOL_VALIDATION_IS_ERROR_VERSION,
    tools::{allowed_keys_for_tool, graph_fields},
};
use shared_serialization_infrastructure::serde::Serialize;
use shared_serialization_infrastructure::serde_json;
use std::sync::atomic::Ordering;

impl McpServer {
    /// Validate `tools/call` params. `Err` is the JSON-RPC response for a request that must not
    /// run; `Ok` is the tool name and its argument object.
    pub(super) fn begin_tool_call<'a>(
        &self,
        id: &Value,
        params_obj: &'a Map<String, Value>,
    ) -> std::result::Result<(&'a str, &'a Map<String, Value>), Value> {
        validate_request_meta(id, params_obj)?;
        let Some(name) = params_obj.get("name").and_then(|v| v.as_str()) else {
            return Err(jsonrpc_error(
                id.clone(),
                -32602,
                "tools/call requires string 'name'",
            ));
        };
        let Some(allowed_keys) = allowed_keys_for_tool(name).or_else(|| compiler::keys(name))
        else {
            return Err(jsonrpc_error(
                id.clone(),
                -32602,
                &format!("unknown tool '{name}'"),
            ));
        };

        // `arguments` is optional, but a present one is the argument container and must be an
        // object: an explicit `null`, like any other non-object, is invalid params on every
        // revision, never a tool's own argument validation failure.
        let args_obj = match params_obj.get("arguments") {
            None => empty_tool_args(),
            Some(Value::Object(map)) => map,
            Some(_) => {
                return Err(jsonrpc_error(
                    id.clone(),
                    -32602,
                    "invalid params: tools/call 'arguments' must be a JSON object when present",
                ));
            }
        };

        // Enforce `additionalProperties: false` advertised in tool schemas.
        for key in args_obj.keys() {
            if !name.starts_with("hachi_workflow_") && matches!(key.as_str(), "token" | "guide") {
                continue;
            }
            if !allowed_keys.contains(&key.as_str()) {
                if compiler::keys(name).is_some() {
                    return Err(jsonrpc_error(
                        id.clone(),
                        -32602,
                        "unknown compiler argument",
                    ));
                }
                if name.starts_with("hachi_workflow_") {
                    return Err(jsonrpc_error(
                        id.clone(),
                        -32602,
                        "unknown workflow argument",
                    ));
                }
                return Err(self.known_tool_validation_error(
                    id.clone(),
                    format!("tool '{name}' does not accept argument '{key}'"),
                ));
            }
        }
        if compiler::keys(name).is_some() {
            compiler::validate(name, args_obj)
                .map_err(|msg| jsonrpc_error(id.clone(), -32602, &msg))?;
        }
        Ok((name, args_obj))
    }

    /// Run a validated tool call. `None` when the request was cancelled and must not be answered.
    pub(super) fn answer_tool_call(
        &mut self,
        id: Value,
        params_obj: &Map<String, Value>,
        flag: Option<&Arc<AtomicBool>>,
        notify: &dyn Fn(&Value),
    ) -> Option<Value> {
        let (name, args) = match self.begin_tool_call(&id, params_obj) {
            Ok(ready) => ready,
            Err(resp) => return Some(resp),
        };
        if flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
            return None;
        }
        let _scope = flag.cloned().map(CancelScope::enter);
        let token = params_obj
            .get("_meta")
            .and_then(|meta| meta.get("progressToken"))
            .filter(|_| {
                matches!(
                    name,
                    "hachi_run_gates"
                        | "hachi_audit"
                        | "hachi_scaffold"
                        | "hachi_docs"
                        | "hachi_apply_plan"
                )
            });
        let progress = |step, message: &str| {
            if let Some(token) = token {
                notify(&json!({"jsonrpc":"2.0","method":"notifications/progress",
                    "params":{"progressToken":token,"progress":step,"total":2,"message":format!("{name} {message}")}}));
            }
        };
        progress(0, "started");
        if flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
            return None;
        }
        let outcome = self.dispatch_guided(name, args);
        if flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
            return None;
        }
        progress(
            2,
            if outcome.as_ref().is_ok_and(|b| !b.is_error) {
                "finished"
            } else {
                "failed"
            },
        );
        self.tool_response(id, name, outcome)
    }

    pub(super) fn tool_response(
        &self,
        id: Value,
        name: &str,
        outcome: std::result::Result<ToolBody, ToolCallError>,
    ) -> Option<Value> {
        Some(match outcome {
            Ok(body) => {
                let mut result = json!({
                    "content": [{ "type": "text", "text": body.text }],
                    "isError": body.is_error
                });
                if self.structured_output()
                    && (!body.is_error
                        || name == "hachi_apply_plan"
                        || name.starts_with("hachi_blocks_"))
                    && (graph_fields(name).is_some()
                        || compiler::keys(name).is_some()
                        || name.starts_with("hachi_workflow_")
                        || name.starts_with("hachi_blocks_"))
                {
                    // Parse the exact budgeted text so truncation and counters agree.
                    let Ok(value @ Value::Object(_)) = serde_json::from_str(&body.text) else {
                        return Some(jsonrpc_error(id, -32603, "invalid graph result"));
                    };
                    result["structuredContent"] = value;
                }
                jsonrpc_ok(id, result)
            }
            Err(ToolCallError::Protocol(msg)) => jsonrpc_error(id, -32602, &msg),
            Err(ToolCallError::InvalidParams(msg)) if name.starts_with("hachi_workflow_") => {
                jsonrpc_error(id, -32602, &msg)
            }
            Err(ToolCallError::InvalidParams(msg)) => self.known_tool_validation_error(id, msg),
            Err(ToolCallError::Internal(msg)) => jsonrpc_error(id, -32603, &msg),
            Err(ToolCallError::ToolError(HachiError::Cancelled)) => return None,
            Err(ToolCallError::ToolError(err)) => jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": bounded_text(err.to_string()) }],
                    "isError": true
                }),
            ),
        })
    }

    fn known_tool_validation_error(&self, id: Value, msg: String) -> Value {
        if self.protocol_version == Some(TOOL_VALIDATION_IS_ERROR_VERSION) {
            jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": bounded_text(msg) }],
                    "isError": true
                }),
            )
        } else {
            jsonrpc_error(id, -32602, &msg)
        }
    }
}

/// A tool result as the pretty-printed JSON text of its `content` item, serialized straight
/// from the result (no intermediate `Value` copy) into a buffer that refuses to grow past
/// [`MAX_TOOL_RESULT_BYTES`].
pub(super) fn to_pretty_json<T: Serialize>(
    value: &T,
) -> std::result::Result<String, ToolCallError> {
    let mut out = BoundedBuffer::new(MAX_TOOL_RESULT_BYTES);
    match serde_json::to_writer_pretty(&mut out, value) {
        Ok(()) => String::from_utf8(out.into_bytes())
            .map_err(|err| ToolCallError::Internal(format!("internal serialization error: {err}"))),
        Err(_) if out.exceeded() => Err(ToolCallError::ToolError(HachiError::InvalidArgument(
            format!(
                "the serialized result would exceed the {MAX_TOOL_RESULT_BYTES}-byte limit for one tool call; narrow the request (for example with `category`, one `rule_id` or one template `path`)"
            ),
        ))),
        Err(err) => Err(ToolCallError::Internal(format!(
            "internal serialization error: {err}"
        ))),
    }
}

/// `text` cut to at most [`MAX_TOOL_RESULT_BYTES`] (at a character boundary), marked when cut.
fn bounded_text(mut text: String) -> String {
    const MARK: &str = " ... (message cut short)";
    if text.len() > MAX_TOOL_RESULT_BYTES {
        let mut end = MAX_TOOL_RESULT_BYTES - MARK.len();
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str(MARK);
    }
    text
}

fn empty_tool_args() -> &'static Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(Map::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Serialize)]
    #[serde(crate = "shared_serialization_infrastructure::serde")]
    struct Text {
        text: String,
    }

    #[test]
    fn a_serialized_tool_result_is_bounded() {
        // A control character serializes as a six-byte escape, so 3 MiB of them is over 16 MiB.
        let escaped = Text {
            text: "\u{1}".repeat(3 * 1024 * 1024),
        };
        match to_pretty_json(&escaped) {
            Err(ToolCallError::ToolError(err)) => {
                assert!(err.to_string().contains("byte limit"), "{err}");
            }
            _ => panic!("an over-limit result was serialized"),
        }
        let small = Text {
            text: "ok".to_string(),
        };
        assert!(to_pretty_json(&small).is_ok());
    }

    #[test]
    fn an_over_long_error_message_is_cut_at_a_character_boundary() {
        let cut = bounded_text("é".repeat(MAX_TOOL_RESULT_BYTES));
        assert!(cut.len() <= MAX_TOOL_RESULT_BYTES, "{}", cut.len());
        assert!(cut.ends_with("(message cut short)"));
        assert_eq!(bounded_text("short".to_string()), "short");
    }
}
