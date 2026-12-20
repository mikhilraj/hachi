//! JSON-RPC request and response envelopes, including notification handling.
use shared_serialization_infrastructure::serde_json::{self, Map, Value, json};

/// Validate the envelope before deciding whether to answer, run a tool, or report saturation.
pub(crate) fn request_parts(
    msg: &Value,
    in_batch: bool,
) -> std::result::Result<(&str, Option<&Value>), Value> {
    let Some(obj) = msg.as_object() else {
        return Err(jsonrpc_error(
            Value::Null,
            -32600,
            "invalid request: JSON-RPC message must be a JSON object",
        ));
    };

    let raw_id = obj.get("id");
    if let Some(id_val) = raw_id
        && !is_valid_request_id(id_val)
    {
        return Err(jsonrpc_error(
            Value::Null,
            -32600,
            "invalid request: 'id' must be a string or integer",
        ));
    }

    let err_id = || raw_id.cloned().unwrap_or(Value::Null);

    if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return Err(jsonrpc_error(
            err_id(),
            -32600,
            "invalid request: 'jsonrpc' must be \"2.0\"",
        ));
    }

    let Some(method) = obj.get("method").and_then(|v| v.as_str()) else {
        return Err(jsonrpc_error(
            err_id(),
            -32600,
            "invalid request: 'method' must be a string",
        ));
    };

    if in_batch && method == "initialize" && raw_id.is_some() {
        return Err(jsonrpc_error(
            err_id(),
            -32600,
            "invalid request: 'initialize' must not be part of a JSON-RPC batch",
        ));
    }
    Ok((method, raw_id))
}

pub(crate) fn is_valid_request_id(id: &Value) -> bool {
    match id {
        Value::String(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

pub fn validate_request_meta(
    id: &Value,
    params: &Map<String, Value>,
) -> std::result::Result<(), Value> {
    let meta = extract_object_params(params.get("_meta"))
        .map_err(|_| jsonrpc_error(id.clone(), -32602, "request _meta must be an object"))?;
    if meta
        .get("progressToken")
        .is_some_and(|token| !is_valid_request_id(token))
    {
        return Err(jsonrpc_error(
            id.clone(),
            -32602,
            "progressToken must be a string or integer",
        ));
    }
    Ok(())
}

/// A request's `params`: omitted, or a JSON object.
///
/// JSON-RPC 2.0 requires a present `params` to be structured, and MCP's are objects, so an
/// explicit `null` (like any other non-object) is invalid params.
pub fn extract_object_params(
    raw: Option<&Value>,
) -> std::result::Result<&Map<String, Value>, &'static str> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    match raw {
        None => Ok(EMPTY.get_or_init(Map::new)),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err("invalid params: 'params' must be a JSON object when present"),
    }
}

pub fn jsonrpc_ok(id: Value, result: Value) -> Value {
    // Move potentially large resource and structured tool payloads into the envelope.
    let mut response = json!({"jsonrpc": "2.0"});
    response["id"] = id;
    response["result"] = result;
    response
}

pub fn jsonrpc_error(id: Value, err_num: i64, message: &str) -> Value {
    let mut err_obj = serde_json::Map::new();
    err_obj.insert("code".to_string(), json!(err_num));
    err_obj.insert("message".to_string(), json!(message));
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": Value::Object(err_obj)
    })
}
