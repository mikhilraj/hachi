use std::io::{self, BufRead, BufWriter, Write};
use std::path::Path;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::error::{HachiError, Result};
use crate::query;

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] =
    &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2025-11-25";

/// The one supported revision whose base protocol requires a server to accept JSON-RPC batches.
/// Earlier revisions never defined batching and later ones removed it.
const BATCH_PROTOCOL_VERSION: &str = "2025-03-26";

/// Maximum number of messages accepted in one JSON-RPC batch.
const MAX_BATCH_MESSAGES: usize = 100;

const ALLOWED_GATES: &[&str] = &[
    "check",
    "todo",
    "boundaries",
    "module-files",
    "rename-check",
];

/// Maximum permitted size (4 MiB) of a single JSON-RPC line read from stdin.
pub const MAX_RPC_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Largest text (16 MiB) one tool result carries once serialized: twice the text a query gathers
/// (`query::MAX_QUERY_RESPONSE_BYTES`), which leaves room for JSON escaping and indentation while
/// bounding every response line. A larger result, or error message, is refused or cut short.
pub const MAX_TOOL_RESULT_BYTES: usize = 16 * 1024 * 1024;

/// JSON-RPC error code for a request that needs an initialized session (as in LSP).
const SERVER_NOT_INITIALIZED: i64 = -32002;

/// Stateful stdio MCP JSON-RPC 2.0 server for one client session.
///
/// A session starts with `initialize`, which is accepted once: before it only `ping` is answered,
/// and the protocol revision it negotiates (which decides, among other things, whether batches
/// are accepted) holds for the rest of the session.
#[derive(Debug, Default)]
pub struct McpServer {
    offline: bool,
    /// Protocol revision agreed by this session's `initialize`; `None` until the session is
    /// initialized.
    protocol_version: Option<&'static str>,
}

impl McpServer {
    pub fn new(offline: bool) -> Self {
        Self {
            offline,
            protocol_version: None,
        }
    }

    /// Serve JSON-RPC 2.0 lines over any `BufRead` / `Write` pair until end of input.
    ///
    /// Returns `Ok(())` on a clean end of input and an error when the transport fails.
    pub fn serve_io<R: BufRead, W: Write>(&mut self, mut reader: R, mut writer: W) -> Result<()> {
        loop {
            let line = read_bounded_line(&mut reader, MAX_RPC_FRAME_BYTES)
                .map_err(|err| HachiError::io("stdin", err))?;
            match line {
                BoundedLine::Eof => return Ok(()),
                BoundedLine::TooLarge => {
                    let resp = jsonrpc_error(
                        Value::Null,
                        -32600,
                        &format!(
                            "invalid request: JSON-RPC message exceeds {MAX_RPC_FRAME_BYTES} byte limit"
                        ),
                    );
                    write_response(&mut writer, &resp)?;
                }
                BoundedLine::InvalidUtf8 => {
                    let resp =
                        jsonrpc_error(Value::Null, -32700, "parse error: input is not valid UTF-8");
                    write_response(&mut writer, &resp)?;
                }
                BoundedLine::Line(line) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let parsed: Value = match serde_json::from_str(trimmed) {
                        Ok(v) => v,
                        Err(err) => {
                            let resp =
                                jsonrpc_error(Value::Null, -32700, &format!("parse error: {err}"));
                            write_response(&mut writer, &resp)?;
                            continue;
                        }
                    };
                    self.respond(&parsed, &mut writer)?;
                }
            }
        }
    }

    /// Handle one decoded frame and write its response line, if one is due.
    ///
    /// A batch's responses are written into the one JSON array line as each message completes,
    /// so only one response is held in memory at a time however large the batch's results are.
    fn respond<W: Write>(&mut self, msg: &Value, writer: &mut W) -> Result<()> {
        let Value::Array(messages) = msg else {
            return match self.handle_single(msg, false) {
                Some(resp) => write_response(writer, &resp),
                None => Ok(()),
            };
        };
        if let Some(rejection) = self.batch_rejection(messages) {
            return write_response(writer, &rejection);
        }
        let mut opened = false;
        for message in messages {
            let Some(resp) = self.handle_single(message, true) else {
                continue;
            };
            write_bytes(writer, if opened { b"," } else { b"[" })?;
            opened = true;
            serde_json::to_writer(&mut *writer, &resp).map_err(transport_error)?;
        }
        // A batch of notifications alone gets no response at all.
        if opened {
            write_bytes(writer, b"]\n")?;
            writer.flush().map_err(|e| HachiError::io("stdout", e))?;
        }
        Ok(())
    }

    /// Handle one decoded JSON-RPC 2.0 frame; returns `None` when no response is due.
    ///
    /// A frame is a single message, or a batch (JSON array) on a session that negotiated
    /// protocol revision `2025-03-26`; a batch yields one array of responses.
    pub fn handle_message(&mut self, msg: &Value) -> Option<Value> {
        let Value::Array(messages) = msg else {
            return self.handle_single(msg, false);
        };
        if let Some(rejection) = self.batch_rejection(messages) {
            return Some(rejection);
        }
        let responses: Vec<Value> = messages
            .iter()
            .filter_map(|message| self.handle_single(message, true))
            .collect();
        // A batch of notifications alone gets no response at all.
        (!responses.is_empty()).then_some(Value::Array(responses))
    }

    /// The single error that answers a whole batch this session must not run, if any.
    fn batch_rejection(&self, messages: &[Value]) -> Option<Value> {
        if self.protocol_version != Some(BATCH_PROTOCOL_VERSION) {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                &format!(
                    "invalid request: JSON-RPC batches are accepted only on a session that negotiated protocol revision {BATCH_PROTOCOL_VERSION}"
                ),
            ));
        }
        if messages.is_empty() {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                "invalid request: JSON-RPC batch is empty",
            ));
        }
        if messages.len() > MAX_BATCH_MESSAGES {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                &format!(
                    "invalid request: JSON-RPC batch exceeds {MAX_BATCH_MESSAGES} message limit"
                ),
            ));
        }
        None
    }

    fn handle_single(&mut self, msg: &Value, in_batch: bool) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                "invalid request: JSON-RPC message must be a JSON object",
            ));
        };

        let raw_id = obj.get("id");
        if let Some(id_val) = raw_id
            && !is_valid_request_id(id_val)
        {
            return Some(jsonrpc_error(
                Value::Null,
                -32600,
                "invalid request: 'id' must be a string or integer",
            ));
        }

        let err_id = raw_id.cloned().unwrap_or(Value::Null);

        if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
            return Some(jsonrpc_error(
                err_id,
                -32600,
                "invalid request: 'jsonrpc' must be \"2.0\"",
            ));
        }

        let Some(method) = obj.get("method").and_then(|v| v.as_str()) else {
            return Some(jsonrpc_error(
                err_id,
                -32600,
                "invalid request: 'method' must be a string",
            ));
        };

        // Per JSON-RPC 2.0, notifications omit `id` and never receive a response.
        let id = raw_id.cloned()?;

        // Before `initialize` only `ping` is answered (MCP lifecycle); an unknown method is still
        // reported as unknown.
        if self.protocol_version.is_none() && matches!(method, "tools/list" | "tools/call") {
            return Some(jsonrpc_error(
                id,
                SERVER_NOT_INITIALIZED,
                &format!("server not initialized: send 'initialize' before '{method}'"),
            ));
        }

        match method {
            "initialize" => {
                if in_batch {
                    return Some(jsonrpc_error(
                        id,
                        -32600,
                        "invalid request: 'initialize' must not be part of a JSON-RPC batch",
                    ));
                }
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
                let requested_version = match extract_object_params(obj.get("params"))
                    .and_then(validate_initialize_params)
                {
                    Ok(version) => version,
                    Err(msg) => return Some(jsonrpc_error(id, -32602, msg)),
                };
                let negotiated = SUPPORTED_PROTOCOL_VERSIONS
                    .iter()
                    .copied()
                    .find(|supported| *supported == requested_version)
                    .unwrap_or(DEFAULT_PROTOCOL_VERSION);
                self.protocol_version = Some(negotiated);
                Some(jsonrpc_ok(
                    id,
                    json!({
                        "protocolVersion": negotiated,
                        "capabilities": {
                            "tools": {
                                "listChanged": false
                            }
                        },
                        "serverInfo": {
                            "name": "hachi",
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "instructions": "Scoped query and gate-runner MCP server for the hachi stack. Start with hachi_project_context(repo_path) to discover the pinned stack version and active targets; all queries are strictly scoped to the repository's active targets. The six query tools only read; hachi_run_gates executes the pinned stack's gate scripts as subprocesses."
                    }),
                ))
            }
            "ping" => {
                if let Err(msg) = extract_object_params(obj.get("params")) {
                    return Some(jsonrpc_error(id, -32602, msg));
                }
                Some(jsonrpc_ok(id, json!({})))
            }
            "tools/list" => {
                let params = match extract_object_params(obj.get("params")) {
                    Ok(params) => params,
                    Err(msg) => return Some(jsonrpc_error(id, -32602, msg)),
                };
                // Every tool fits in one page and no continuation cursor is ever issued, so any
                // cursor a client sends is one this server did not issue.
                if params.contains_key("cursor") {
                    return Some(jsonrpc_error(
                        id,
                        -32602,
                        "invalid params: unknown cursor (tools/list returns every tool in one page and issues no cursor)",
                    ));
                }
                Some(jsonrpc_ok(
                    id,
                    json!({ "tools": tool_definitions(self.offline) }),
                ))
            }
            "tools/call" => {
                let params_obj = match extract_object_params(obj.get("params")) {
                    Ok(m) => m,
                    Err(msg) => return Some(jsonrpc_error(id, -32602, msg)),
                };
                Some(self.handle_tool_call(id, params_obj))
            }
            _ => Some(jsonrpc_error(
                id,
                -32601,
                &format!("method not found: {method}"),
            )),
        }
    }

    fn handle_tool_call(&mut self, id: Value, params_obj: &Map<String, Value>) -> Value {
        let Some(name) = params_obj.get("name").and_then(|v| v.as_str()) else {
            return jsonrpc_error(id, -32602, "tools/call requires string 'name'");
        };
        let Some(allowed_keys) = allowed_keys_for_tool(name) else {
            return jsonrpc_error(id, -32602, &format!("unknown tool '{name}'"));
        };

        let empty_args = Map::new();
        let args_obj = match params_obj.get("arguments") {
            None | Some(Value::Null) => &empty_args,
            Some(Value::Object(map)) => map,
            Some(_) => {
                return jsonrpc_error(id, -32602, "tools/call 'arguments' must be a JSON object");
            }
        };

        // Enforce `additionalProperties: false` advertised in tool schemas.
        for key in args_obj.keys() {
            if !allowed_keys.contains(&key.as_str()) {
                return jsonrpc_error(
                    id,
                    -32602,
                    &format!("tool '{name}' does not accept argument '{key}'"),
                );
            }
        }

        match self.dispatch_tool(name, args_obj) {
            Ok(text) => jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": false
                }),
            ),
            Err(ToolCallError::InvalidParams(msg)) => jsonrpc_error(id, -32602, &msg),
            Err(ToolCallError::Internal(msg)) => jsonrpc_error(id, -32603, &msg),
            Err(ToolCallError::ToolError(err)) => jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": bounded_text(err.to_string()) }],
                    "isError": true
                }),
            ),
        }
    }

    /// Run tool `name` and return its result as pretty-printed JSON text.
    fn dispatch_tool(
        &mut self,
        name: &str,
        args: &Map<String, Value>,
    ) -> std::result::Result<String, ToolCallError> {
        // `repo_path` selects the repository, so it is used byte-for-byte as given: trimming
        // would silently redirect `consumer ` to its sibling `consumer`. It must be absolute, as
        // advertised: a relative path would resolve against this server's working directory.
        let repo_path = || -> std::result::Result<&Path, ToolCallError> {
            match args.get("repo_path") {
                Some(Value::String(s))
                    if !s.contains('\0') && Path::new(s.as_str()).is_absolute() =>
                {
                    Ok(Path::new(s))
                }
                _ => Err(ToolCallError::InvalidParams(format!(
                    "tool '{name}' requires string argument 'repo_path' holding an absolute path without NUL bytes"
                ))),
            }
        };
        // Identifier arguments (target, rule, gate) are normalized by trimming.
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

        let offline = self.offline;

        match name {
            "hachi_project_context" => {
                let res = query::project_context(repo_path()?, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res)
            }
            "hachi_list_rules" => {
                let target = opt_str("target")?;
                let category = opt_str("category")?;
                let res = query::list_rules(repo_path()?, target, category, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res)
            }
            "hachi_get_rule" => {
                let target = req_str("target")?;
                let rule_id = req_str("rule_id")?;
                let res = query::get_rule(repo_path()?, target, rule_id, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res)
            }
            "hachi_get_folder_structure" => {
                let target = req_str("target")?;
                let category = opt_str("category")?;
                let res = query::get_folder_structure(repo_path()?, target, category, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res)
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
                to_pretty_json(&res)
            }
            "hachi_get_compliance_checklist" => {
                let target = req_str("target")?;
                let res = query::get_compliance_checklist(repo_path()?, target, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res)
            }
            "hachi_run_gates" => {
                let gate = req_str("gate")?;
                if !ALLOWED_GATES.contains(&gate) {
                    return Err(ToolCallError::InvalidParams(format!(
                        "invalid gate '{gate}'; expected one of: {}",
                        ALLOWED_GATES.join(", ")
                    )));
                }
                let res = query::run_gates(repo_path()?, gate, offline)
                    .map_err(ToolCallError::ToolError)?;
                to_pretty_json(&res)
            }
            other => Err(ToolCallError::InvalidParams(format!(
                "unknown tool '{other}'"
            ))),
        }
    }
}

enum ToolCallError {
    InvalidParams(String),
    Internal(String),
    ToolError(HachiError),
}

/// A tool result as the pretty-printed JSON text of its `content` item, serialized straight
/// from the result (no intermediate `Value` copy) into a buffer that refuses to grow past
/// [`MAX_TOOL_RESULT_BYTES`].
fn to_pretty_json<T: Serialize>(value: &T) -> std::result::Result<String, ToolCallError> {
    let mut out = BoundedBuffer {
        bytes: Vec::new(),
        exceeded: false,
    };
    match serde_json::to_writer_pretty(&mut out, value) {
        Ok(()) => String::from_utf8(out.bytes)
            .map_err(|err| ToolCallError::Internal(format!("internal serialization error: {err}"))),
        Err(_) if out.exceeded => Err(ToolCallError::ToolError(HachiError::InvalidArgument(
            format!(
                "the serialized result would exceed the {MAX_TOOL_RESULT_BYTES}-byte limit for one tool call; narrow the request (for example with `category`, one `rule_id` or one template `path`)"
            ),
        ))),
        Err(err) => Err(ToolCallError::Internal(format!(
            "internal serialization error: {err}"
        ))),
    }
}

/// An in-memory writer that fails once it would hold more than [`MAX_TOOL_RESULT_BYTES`].
struct BoundedBuffer {
    bytes: Vec<u8>,
    exceeded: bool,
}

impl Write for BoundedBuffer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.bytes.len().saturating_add(data.len()) > MAX_TOOL_RESULT_BYTES {
            self.exceeded = true;
            return Err(io::Error::other("tool result too large"));
        }
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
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

fn is_valid_request_id(id: &Value) -> bool {
    match id {
        Value::String(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

/// A request's `params`: omitted, or a JSON object.
///
/// JSON-RPC 2.0 requires a present `params` to be structured, and MCP's are objects, so an
/// explicit `null` (like any other non-object) is invalid params.
fn extract_object_params(
    raw: Option<&Value>,
) -> std::result::Result<&Map<String, Value>, &'static str> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    match raw {
        None => Ok(EMPTY.get_or_init(Map::new)),
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err("invalid params: 'params' must be a JSON object when present"),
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

enum BoundedLine {
    Eof,
    Line(String),
    TooLarge,
    InvalidUtf8,
}

fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> io::Result<BoundedLine> {
    let mut acc: Vec<u8> = Vec::new();
    let mut too_large = false;
    let mut saw_any = false;

    loop {
        let buf = loop {
            match reader.fill_buf() {
                Ok(b) => break b,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            }
        };
        if buf.is_empty() {
            if !saw_any {
                return Ok(BoundedLine::Eof);
            }
            if too_large {
                return Ok(BoundedLine::TooLarge);
            }
            return Ok(match String::from_utf8(acc) {
                Ok(s) => BoundedLine::Line(s),
                Err(_) => BoundedLine::InvalidUtf8,
            });
        }
        saw_any = true;

        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let chunk = &buf[..=pos];
            if !too_large {
                if acc.len() + chunk.len() > max_bytes {
                    too_large = true;
                    acc.clear();
                    acc.shrink_to_fit();
                } else {
                    acc.extend_from_slice(chunk);
                }
            }
            reader.consume(pos + 1);
            if too_large {
                return Ok(BoundedLine::TooLarge);
            }
            return Ok(match String::from_utf8(acc) {
                Ok(s) => BoundedLine::Line(s),
                Err(_) => BoundedLine::InvalidUtf8,
            });
        } else {
            let len = buf.len();
            if !too_large {
                if acc.len() + len > max_bytes {
                    too_large = true;
                    acc.clear();
                    acc.shrink_to_fit();
                } else {
                    acc.extend_from_slice(buf);
                }
            }
            reader.consume(len);
        }
    }
}

/// Serve the MCP JSON-RPC 2.0 protocol over process `stdin` / `stdout`.
pub fn serve_stdio(offline: bool) -> Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let reader = stdin.lock();
    let writer = BufWriter::new(stdout.lock());
    serve_io(reader, writer, offline)
}

/// Serve the MCP JSON-RPC 2.0 protocol over any `BufRead` / `Write` pair (for tests & stdio).
pub fn serve_io<R: BufRead, W: Write>(reader: R, writer: W, offline: bool) -> Result<()> {
    let mut server = McpServer::new(offline);
    server.serve_io(reader, writer)
}

/// Write one response line, serialized straight into `writer`.
fn write_response<W: Write>(writer: &mut W, resp: &Value) -> Result<()> {
    serde_json::to_writer(&mut *writer, resp).map_err(transport_error)?;
    write_bytes(writer, b"\n")?;
    writer.flush().map_err(|e| HachiError::io("stdout", e))
}

fn write_bytes<W: Write>(writer: &mut W, bytes: &[u8]) -> Result<()> {
    writer
        .write_all(bytes)
        .map_err(|e| HachiError::io("stdout", e))
}

fn transport_error(err: serde_json::Error) -> HachiError {
    HachiError::io("stdout", io::Error::other(err))
}

/// Handle one decoded JSON-RPC 2.0 frame on a fresh session; returns `None` for notifications.
pub fn handle_message(msg: &Value, offline: bool) -> Option<Value> {
    let mut server = McpServer::new(offline);
    server.handle_message(msg)
}

fn allowed_keys_for_tool(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "hachi_project_context" => Some(&["repo_path"]),
        "hachi_list_rules" => Some(&["repo_path", "target", "category"]),
        "hachi_get_rule" => Some(&["repo_path", "target", "rule_id"]),
        "hachi_get_folder_structure" => Some(&["repo_path", "target", "category"]),
        "hachi_get_template" => Some(&["repo_path", "target", "path"]),
        "hachi_get_compliance_checklist" => Some(&["repo_path", "target"]),
        "hachi_run_gates" => Some(&["repo_path", "gate"]),
        _ => None,
    }
}

/// JSON Schema definitions for all seven MCP tools exposed by `hachi mcp`.
///
/// `offline` is the server's cache mode: an offline server never contacts a git remote.
pub fn tool_definitions(offline: bool) -> Value {
    // The six query tools only read stack and product files. With a cold cache an online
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

    json!([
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
            "description": "List design rules (including product/overrides/<target>/ rules) scoped strictly to the repository's active targets (plus _cross_target), optionally filtered by target and/or category.",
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
            "description": "Return the LLM compliance prompt checklists for an active target plus any product/compliance/<target>.md rows.",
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
                    }
                },
                "required": ["repo_path", "target"],
                "additionalProperties": false
            }
        },
        {
            "name": "hachi_run_gates",
            "description": "Run a hachi mechanical gate against the consumer repository and return structured pass/fail diagnostics. Executes the resolved stack's gate script (and any consumer-repository checker it invokes) as a subprocess with this server's permissions.",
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
                        "enum": ["check", "todo", "boundaries", "module-files", "rename-check"],
                        "description": "Gate to execute: 'check', 'todo', 'boundaries', 'module-files', or 'rename-check'."
                    }
                },
                "required": ["repo_path", "gate"],
                "additionalProperties": false
            }
        }
    ])
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
}

fn jsonrpc_error(id: Value, err_num: i64, message: &str) -> Value {
    let mut err_obj = serde_json::Map::new();
    err_obj.insert("code".to_string(), json!(err_num));
    err_obj.insert("message".to_string(), json!(message));
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": Value::Object(err_obj)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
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
