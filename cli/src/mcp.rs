use std::cell::RefCell;
use std::io::{self, BufRead, BufWriter, Write};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::error::{HachiError, Result};
use crate::gates::CancelScope;
use crate::query;

/// Most tool calls that may run at once. One more is refused with a JSON-RPC error instead of
/// starting another thread. A batch that runs tools counts as one slot and executes its members
/// one after another.
const MAX_IN_FLIGHT: usize = 8;

/// JSON-RPC server error returned when [`MAX_IN_FLIGHT`] is already reached.
const SERVER_BUSY: i64 = -32000;

thread_local! {
    /// Cancellation flags for the requests the current worker is executing, keyed by JSON-RPC id.
    static TOOL_CANCELS: RefCell<Vec<(Value, Arc<AtomicBool>)>> = const { RefCell::new(Vec::new()) };
}

const SUPPORTED_PROTOCOL_VERSIONS: &[&str] =
    &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const DEFAULT_PROTOCOL_VERSION: &str = "2025-11-25";

/// The one supported revision whose base protocol requires a server to accept JSON-RPC batches.
/// Earlier revisions never defined batching and later ones removed it.
const BATCH_PROTOCOL_VERSION: &str = "2025-03-26";

/// Protocol revision whose `tools/call` reports known-tool argument validation failures as
/// `result.isError: true` instead of JSON-RPC `-32602`.
const TOOL_VALIDATION_IS_ERROR_VERSION: &str = "2025-11-25";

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

/// Largest text (16 MiB) one tool result's JSON may take before it is wrapped in its response:
/// twice the text a query gathers (`query::MAX_QUERY_RESPONSE_BYTES`). A larger result is refused
/// while it is built, and a longer error message cut short, so no oversized text is held.
pub const MAX_TOOL_RESULT_BYTES: usize = 16 * 1024 * 1024;

/// Largest JSON-RPC response line (16 MiB, its newline excluded) this server writes, measured on
/// the final wire bytes after all JSON escaping: the result text is escaped again when it is
/// wrapped in its response, which can double it or more. A response that would be longer is
/// replaced by a short error naming the limit, and a batch whose responses would together make a
/// longer line gets such errors for the members that no longer fit.
pub const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// The message of the shortest answer a request can get (see [`minimal_response`]).
const MINIMAL_MESSAGE: &str =
    "internal error: the response would exceed the JSON-RPC message size limit";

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
    /// `initialize`, `ping`, notifications, and protocol validation are answered on the calling
    /// thread. A `tools/call` that passes validation runs on a background thread, up to
    /// [`MAX_IN_FLIGHT`] at once, so a slow gate does not delay `ping`. Responses are written as
    /// complete frames under one lock. A clean end of input waits for those threads to finish;
    /// a failed read cancels them first so their child processes are reaped.
    ///
    /// Returns `Ok(())` on a clean end of input and an error when the transport fails.
    pub fn serve_io<R: BufRead, W: Write + Send>(
        &mut self,
        mut reader: R,
        writer: W,
    ) -> Result<()> {
        let shared = SharedWriter {
            inner: Mutex::new(writer),
        };
        let hub = InFlight::new();
        let result = thread::scope(|scope| {
            let result = self.pump(&mut reader, &shared, &hub, scope);
            if result.is_err() {
                hub.cancel_all();
            }
            result
        });
        match (result, hub.take_error()) {
            (Err(err), _) => Err(err),
            (Ok(()), Some(err)) => Err(err),
            (Ok(()), None) => Ok(()),
        }
    }

    fn snapshot(&self) -> Self {
        Self {
            offline: self.offline,
            protocol_version: self.protocol_version,
        }
    }

    fn pump<'scope, 'env, R, W>(
        &mut self,
        reader: &mut R,
        out: &'scope SharedWriter<W>,
        hub: &'scope InFlight,
        scope: &'scope thread::Scope<'scope, 'env>,
    ) -> Result<()>
    where
        R: BufRead,
        W: Write + Send,
        'env: 'scope,
    {
        loop {
            if let Some(err) = hub.take_error() {
                return Err(err);
            }
            let line = read_bounded_line(reader, MAX_RPC_FRAME_BYTES)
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
                    emit(out, &resp)?;
                }
                BoundedLine::InvalidUtf8 => {
                    let resp =
                        jsonrpc_error(Value::Null, -32700, "parse error: input is not valid UTF-8");
                    emit(out, &resp)?;
                }
                BoundedLine::Line(line) => {
                    // Only JSON's own whitespace surrounds a message: anything else (a
                    // no-break space, say) makes the line no JSON text.
                    let trimmed = line.trim_matches([' ', '\t', '\r', '\n']);
                    if trimmed.is_empty() {
                        continue;
                    }
                    let parsed: Value = match serde_json::from_str(trimmed) {
                        Ok(v) => v,
                        Err(err) => {
                            let resp =
                                jsonrpc_error(Value::Null, -32700, &format!("parse error: {err}"));
                            emit(out, &resp)?;
                            continue;
                        }
                    };
                    self.dispatch_frame(parsed, out, hub, scope)?;
                }
            }
        }
    }

    fn dispatch_frame<'scope, 'env, W>(
        &mut self,
        msg: Value,
        out: &'scope SharedWriter<W>,
        hub: &'scope InFlight,
        scope: &'scope thread::Scope<'scope, 'env>,
    ) -> Result<()>
    where
        W: Write + Send,
        'env: 'scope,
    {
        // Argument validation stays on this thread, so a bad `tools/call` is answered without
        // waiting for a worker or taking an in-flight slot.
        if let Some(resp) = self.tool_rejection(&msg) {
            note_cancellations(hub, &msg);
            return emit(out, &resp);
        }
        if self.frame_runs_a_tool(&msg) {
            let ids = request_ids(&msg);
            let Some(flags) = hub.try_acquire(&ids) else {
                note_cancellations(hub, &msg);
                return emit(out, &busy_response(&msg));
            };
            // Register the flags before applying a cancellation that names one of them, including
            // a cancellation carried in this same frame.
            note_cancellations(hub, &msg);
            let worker = self.snapshot();
            scope.spawn(move || execute_frame(worker, msg, flags, out, hub));
            return Ok(());
        }
        note_cancellations(hub, &msg);
        if lone_cancel(&msg) {
            return Ok(());
        }
        let mut buf = Vec::new();
        self.respond(&msg, &mut buf)?;
        if !buf.is_empty() {
            out.write_frame(&buf)?;
        }
        Ok(())
    }

    /// The error response for a single `tools/call` that fails validation, or `None` when the
    /// call should run (or the frame is not a single tool call).
    fn tool_rejection(&self, msg: &Value) -> Option<Value> {
        let obj = msg.as_object()?;
        if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
            return None;
        }
        if obj.get("method").and_then(|v| v.as_str()) != Some("tools/call") {
            return None;
        }
        let id = obj.get("id").filter(|id| is_valid_request_id(id))?.clone();
        self.protocol_version?;
        let params = extract_object_params(obj.get("params")).ok()?;
        self.begin_tool_call(&id, params).err()
    }

    fn frame_runs_a_tool(&self, msg: &Value) -> bool {
        if self.protocol_version.is_none() {
            return false;
        }
        let is_tool = |message: &Value| {
            let Some(obj) = message.as_object() else {
                return false;
            };
            obj.get("jsonrpc").and_then(|v| v.as_str()) == Some("2.0")
                && obj.get("method").and_then(|v| v.as_str()) == Some("tools/call")
                && obj.get("id").is_some_and(is_valid_request_id)
        };
        match msg {
            Value::Array(items) => items.iter().any(is_tool),
            other => is_tool(other),
        }
    }

    /// Handle one decoded frame and write its response line, if one is due.
    ///
    /// A batch's responses are written into the one JSON array line as each message completes,
    /// so only one response is held in memory at a time however large the batch's results are.
    /// The whole line stays within [`MAX_RESPONSE_BYTES`]: each response gets the room the line
    /// has left after keeping room for the shortest answer to every later message, which echoes
    /// that message's own ID (see [`minimal_response`]), so one that does not fit is replaced by
    /// a short error for the same request (see [`encode_response`]) and never loses its ID.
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
        // The shortest answer to each message with its separator, and the closing bracket. A
        // notification needs none, but keeping room for one only leaves later members more.
        let shortest: Vec<usize> = messages
            .iter()
            .map(|message| serialized_len(&minimal_response(reply_id(message))) + 1)
            .collect();
        let mut reserved = shortest.iter().sum::<usize>() + 1;
        let mut opened = false;
        let mut written = 0usize;
        for (message, shortest) in messages.iter().zip(shortest) {
            // From here on, kept only for the messages after this one.
            reserved -= shortest;
            let Some(resp) = self.handle_single(message, true) else {
                continue;
            };
            let room = MAX_RESPONSE_BYTES.saturating_sub(written + 1 + reserved);
            let bytes = encode_response(&resp, room);
            write_bytes(writer, if opened { b"," } else { b"[" })?;
            write_bytes(writer, &bytes)?;
            written += 1 + bytes.len();
            opened = true;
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
    ///
    /// The answer is exactly the line the stdio transport writes for the frame, so it has the
    /// same bounds: it is built by the same code into memory and decoded again, which keeps at
    /// most [`MAX_RESPONSE_BYTES`] of a batch's responses at a time, however large each result
    /// is (a response that does not fit is replaced by a short error for the same request).
    pub fn handle_message(&mut self, msg: &Value) -> Option<Value> {
        let mut line = Vec::new();
        // Writing into memory never fails, and the line is the JSON text `respond` encoded; an
        // empty line means no response is due.
        if self.respond(msg, &mut line).is_err() || line.is_empty() {
            return None;
        }
        serde_json::from_slice(&line).ok()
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
                self.answer_tool_call(id, params_obj)
            }
            _ => Some(jsonrpc_error(
                id,
                -32601,
                &format!("method not found: {method}"),
            )),
        }
    }

    /// Validate `tools/call` params. `Err` is the JSON-RPC response for a request that must not
    /// run; `Ok` is the tool name and its argument object.
    fn begin_tool_call<'a>(
        &self,
        id: &Value,
        params_obj: &'a Map<String, Value>,
    ) -> std::result::Result<(&'a str, &'a Map<String, Value>), Value> {
        let Some(name) = params_obj.get("name").and_then(|v| v.as_str()) else {
            return Err(jsonrpc_error(
                id.clone(),
                -32602,
                "tools/call requires string 'name'",
            ));
        };
        let Some(allowed_keys) = allowed_keys_for_tool(name) else {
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
            if !allowed_keys.contains(&key.as_str()) {
                return Err(self.known_tool_validation_error(
                    id.clone(),
                    format!("tool '{name}' does not accept argument '{key}'"),
                ));
            }
        }
        Ok((name, args_obj))
    }

    /// Run a validated tool call. `None` when the request was cancelled and must not be answered.
    fn answer_tool_call(&mut self, id: Value, params_obj: &Map<String, Value>) -> Option<Value> {
        let (name, args) = match self.begin_tool_call(&id, params_obj) {
            Ok(ready) => ready,
            Err(resp) => return Some(resp),
        };
        let flag = tool_cancel_flag(&id);
        if flag_is_set(&flag) {
            return None;
        }
        let _scope = flag.clone().map(CancelScope::enter);
        let outcome = self.dispatch_tool(name, args);
        if flag_is_set(&flag) {
            return None;
        }
        self.tool_response(id, outcome)
    }

    fn tool_response(
        &self,
        id: Value,
        outcome: std::result::Result<ToolBody, ToolCallError>,
    ) -> Option<Value> {
        Some(match outcome {
            Ok(body) => jsonrpc_ok(
                id,
                json!({
                    "content": [{ "type": "text", "text": body.text }],
                    "isError": body.is_error
                }),
            ),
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

    /// Run tool `name` and return its result as pretty-printed JSON text.
    fn dispatch_tool(
        &mut self,
        name: &str,
        args: &Map<String, Value>,
    ) -> std::result::Result<ToolBody, ToolCallError> {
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
                Some(Value::Number(n)) => match n.as_u64() {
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

        let offline = self.offline;

        match name {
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

struct ToolBody {
    text: String,
    is_error: bool,
}

impl ToolBody {
    fn ok(text: String) -> Self {
        Self {
            text,
            is_error: false,
        }
    }
}

/// A tool result as the pretty-printed JSON text of its `content` item, serialized straight
/// from the result (no intermediate `Value` copy) into a buffer that refuses to grow past
/// [`MAX_TOOL_RESULT_BYTES`].
fn to_pretty_json<T: Serialize>(value: &T) -> std::result::Result<String, ToolCallError> {
    let mut out = BoundedBuffer::new(MAX_TOOL_RESULT_BYTES);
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

/// An in-memory writer that fails once it would hold more than `limit` bytes.
struct BoundedBuffer {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl BoundedBuffer {
    fn new(limit: usize) -> Self {
        Self {
            bytes: Vec::new(),
            limit,
            exceeded: false,
        }
    }
}

impl Write for BoundedBuffer {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.bytes.len().saturating_add(data.len()) > self.limit {
            self.exceeded = true;
            return Err(io::Error::other("serialized JSON too large"));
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

fn empty_tool_args() -> &'static Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(Map::new)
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
    let reader = stdin.lock();
    // `Stdout` is `Send`, so worker threads can share a buffered writer. The lock guard from
    // `stdout.lock()` is not.
    let writer = BufWriter::new(io::stdout());
    serve_io(reader, writer, offline)
}

/// Serve the MCP JSON-RPC 2.0 protocol over any `BufRead` / `Write` pair (for tests & stdio).
pub fn serve_io<R: BufRead, W: Write + Send>(reader: R, writer: W, offline: bool) -> Result<()> {
    let mut server = McpServer::new(offline);
    server.serve_io(reader, writer)
}

/// Stdout shared by the reader thread and tool workers. Each write is one complete frame.
struct SharedWriter<W> {
    inner: Mutex<W>,
}

impl<W: Write> SharedWriter<W> {
    fn write_frame(&self, bytes: &[u8]) -> Result<()> {
        let mut writer = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        writer
            .write_all(bytes)
            .map_err(|err| HachiError::io("stdout", err))?;
        writer.flush().map_err(|err| HachiError::io("stdout", err))
    }
}

fn emit<W: Write>(out: &SharedWriter<W>, resp: &Value) -> Result<()> {
    let mut buf = Vec::new();
    write_response(&mut buf, resp)?;
    out.write_frame(&buf)
}

/// Tool calls accepted but not yet finished, and the cancellation flag of each request id.
struct InFlight {
    n: AtomicUsize,
    slots: Mutex<Vec<(Value, Arc<AtomicBool>)>>,
    failed: Mutex<Option<HachiError>>,
}

impl InFlight {
    fn new() -> Self {
        Self {
            n: AtomicUsize::new(0),
            slots: Mutex::new(Vec::new()),
            failed: Mutex::new(None),
        }
    }

    fn try_acquire(&self, ids: &[Value]) -> Option<Vec<(Value, Arc<AtomicBool>)>> {
        let mut slots = self.slots.lock().unwrap_or_else(|err| err.into_inner());
        if self.n.load(Ordering::SeqCst) >= MAX_IN_FLIGHT {
            return None;
        }
        self.n.fetch_add(1, Ordering::SeqCst);
        let flags = ids
            .iter()
            .map(|id| {
                let flag = Arc::new(AtomicBool::new(false));
                slots.push((id.clone(), Arc::clone(&flag)));
                (id.clone(), flag)
            })
            .collect();
        Some(flags)
    }

    fn release(&self, flags: &[(Value, Arc<AtomicBool>)]) {
        {
            let mut slots = self.slots.lock().unwrap_or_else(|err| err.into_inner());
            slots
                .retain(|(_, existing)| !flags.iter().any(|(_, flag)| Arc::ptr_eq(existing, flag)));
        }
        self.n.fetch_sub(1, Ordering::SeqCst);
    }

    fn cancel_id(&self, id: &Value) {
        let slots = self.slots.lock().unwrap_or_else(|err| err.into_inner());
        for (existing, flag) in slots.iter() {
            if existing == id {
                flag.store(true, Ordering::SeqCst);
            }
        }
    }

    fn cancel_all(&self) {
        let slots = self.slots.lock().unwrap_or_else(|err| err.into_inner());
        for (_, flag) in slots.iter() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    fn fail(&self, err: HachiError) {
        let mut failed = self
            .failed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if failed.is_none() {
            *failed = Some(err);
        }
    }

    fn take_error(&self) -> Option<HachiError> {
        self.failed
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }
}

struct FlightGuard<'a> {
    hub: &'a InFlight,
    flags: Vec<(Value, Arc<AtomicBool>)>,
}

impl Drop for FlightGuard<'_> {
    fn drop(&mut self) {
        self.hub.release(&self.flags);
    }
}

struct InstalledCancels {
    prev: Vec<(Value, Arc<AtomicBool>)>,
}

impl InstalledCancels {
    fn install(flags: &[(Value, Arc<AtomicBool>)]) -> Self {
        let prev =
            TOOL_CANCELS.with(|slot| std::mem::replace(&mut *slot.borrow_mut(), flags.to_vec()));
        Self { prev }
    }
}

impl Drop for InstalledCancels {
    fn drop(&mut self) {
        let prev = std::mem::take(&mut self.prev);
        TOOL_CANCELS.with(|slot| *slot.borrow_mut() = prev);
    }
}

fn execute_frame<W: Write + Send>(
    mut server: McpServer,
    msg: Value,
    flags: Vec<(Value, Arc<AtomicBool>)>,
    out: &SharedWriter<W>,
    hub: &InFlight,
) {
    let _installed = InstalledCancels::install(&flags);
    let guard = FlightGuard { hub, flags };
    let suppress_id =
        (!msg.is_array()).then(|| msg.get("id").filter(|id| is_valid_request_id(id)).cloned());
    let run = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let mut buf = Vec::new();
        if server.respond(&msg, &mut buf).is_err() || buf.is_empty() {
            return;
        }
        let suppressed = suppress_id.is_some()
            && guard
                .flags
                .iter()
                .any(|(_, flag)| flag.load(Ordering::SeqCst));
        if suppressed {
            return;
        }
        if let Err(err) = out.write_frame(&buf) {
            hub.fail(err);
            hub.cancel_all();
        }
    }));
    if run.is_err() {
        hub.fail(HachiError::InvalidArgument(
            "internal error while handling a tool call".to_string(),
        ));
    }
}

fn tool_cancel_flag(id: &Value) -> Option<Arc<AtomicBool>> {
    TOOL_CANCELS.with(|slot| {
        slot.borrow()
            .iter()
            .find(|(existing, _)| existing == id)
            .map(|(_, flag)| Arc::clone(flag))
    })
}

fn flag_is_set(flag: &Option<Arc<AtomicBool>>) -> bool {
    flag.as_ref()
        .is_some_and(|flag| flag.load(Ordering::SeqCst))
}

fn request_ids(msg: &Value) -> Vec<Value> {
    let mut ids = Vec::new();
    let mut collect = |message: &Value| {
        if let Some(id) = message.get("id").filter(|id| is_valid_request_id(id)) {
            ids.push(id.clone());
        }
    };
    match msg {
        Value::Array(items) => items.iter().for_each(&mut collect),
        other => collect(other),
    }
    ids
}

fn note_cancellations(hub: &InFlight, msg: &Value) {
    let apply = |message: &Value| {
        if message.get("method").and_then(|method| method.as_str())
            != Some("notifications/cancelled")
        {
            return;
        }
        let Some(params) = message.get("params").and_then(Value::as_object) else {
            return;
        };
        let Some(id) = params.get("requestId").filter(|id| is_valid_request_id(id)) else {
            return;
        };
        hub.cancel_id(id);
    };
    match msg {
        Value::Array(items) => items.iter().for_each(apply),
        other => apply(other),
    }
}

fn lone_cancel(msg: &Value) -> bool {
    let Some(obj) = msg.as_object() else {
        return false;
    };
    obj.get("method").and_then(|method| method.as_str()) == Some("notifications/cancelled")
        && !obj.contains_key("id")
}

fn busy_response(msg: &Value) -> Value {
    let id = if msg.is_array() {
        Value::Null
    } else {
        reply_id(msg)
    };
    jsonrpc_error(id, SERVER_BUSY, "too many in-flight requests")
}

/// Write one response line of at most [`MAX_RESPONSE_BYTES`] (see [`encode_response`]).
fn write_response<W: Write>(writer: &mut W, resp: &Value) -> Result<()> {
    write_bytes(writer, &encode_response(resp, MAX_RESPONSE_BYTES))?;
    write_bytes(writer, b"\n")?;
    writer.flush().map_err(|e| HachiError::io("stdout", e))
}

/// The ID the response to `message` carries: its own when it is a valid request ID, `null`
/// otherwise (as [`McpServer::handle_single`] answers it).
fn reply_id(message: &Value) -> Value {
    message
        .get("id")
        .filter(|id| is_valid_request_id(id))
        .cloned()
        .unwrap_or(Value::Null)
}

/// The shortest answer to the request `id`, which every response line keeps room for: an error
/// that echoes the ID and says the response would exceed the size limit.
fn minimal_response(id: Value) -> Value {
    jsonrpc_error(id, -32603, MINIMAL_MESSAGE)
}

/// How many bytes `value` takes serialized, counted without being stored.
fn serialized_len(value: &Value) -> usize {
    struct Count(usize);
    impl Write for Count {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0 += data.len();
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // A `Value` always serializes, and this writer never fails.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

/// The wire bytes of `resp` when they take at most `limit` bytes once serialized.
///
/// Otherwise a short replacement for the same request: a tool result becomes a tool error naming
/// the limit, an error response keeps its code but not its message, and when even that does not
/// fit, [`minimal_response`] answers with the request's ID. Every response line keeps room for
/// that answer: a single response has the whole limit, which an ID read from a frame of at most
/// [`MAX_RPC_FRAME_BYTES`] never fills, and a batch keeps room for each member's own (see
/// [`McpServer::respond`]). Only an ID too long to echo within `limit` at all, which no frame
/// can carry, is answered with a `null` ID.
fn encode_response(resp: &Value, limit: usize) -> Vec<u8> {
    if let Some(bytes) = encode_within(resp, limit) {
        return bytes;
    }
    let id = resp.get("id").cloned().unwrap_or(Value::Null);
    let replacement = if resp.pointer("/result/content").is_some() {
        jsonrpc_ok(
            id.clone(),
            json!({
                "content": [{
                    "type": "text",
                    "text": format!(
                        "the response would exceed the {MAX_RESPONSE_BYTES}-byte limit for one JSON-RPC message once serialized; narrow the request (for example with `category`, one `rule_id` or one template `path`)"
                    )
                }],
                "isError": true
            }),
        )
    } else {
        let code = resp
            .pointer("/error/code")
            .and_then(Value::as_i64)
            .unwrap_or(-32603);
        jsonrpc_error(
            id.clone(),
            code,
            &format!(
                "message omitted: the response would exceed the {MAX_RESPONSE_BYTES}-byte limit for one JSON-RPC message once serialized"
            ),
        )
    };
    encode_within(&replacement, limit)
        .or_else(|| encode_within(&minimal_response(id), limit))
        .unwrap_or_else(|| serde_json::to_vec(&minimal_response(Value::Null)).unwrap_or_default())
}

/// `value` serialized, if that takes at most `limit` bytes; the attempt stops at the limit.
fn encode_within(value: &Value, limit: usize) -> Option<Vec<u8>> {
    let mut out = BoundedBuffer::new(limit);
    serde_json::to_writer(&mut out, value)
        .ok()
        .map(|()| out.bytes)
}

fn write_bytes<W: Write>(writer: &mut W, bytes: &[u8]) -> Result<()> {
    writer
        .write_all(bytes)
        .map_err(|e| HachiError::io("stdout", e))
}

/// Handle one decoded JSON-RPC 2.0 frame on a fresh session; returns `None` for notifications.
pub fn handle_message(msg: &Value, offline: bool) -> Option<Value> {
    let mut server = McpServer::new(offline);
    server.handle_message(msg)
}

fn allowed_keys_for_tool(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "hachi_project_context" => Some(&["repo_path"]),
        "hachi_list_rules" => Some(&[
            "repo_path",
            "target",
            "category",
            "query",
            "limit",
            "offset",
        ]),
        "hachi_get_rule" => Some(&["repo_path", "target", "rule_id"]),
        "hachi_get_folder_structure" => Some(&["repo_path", "target", "category"]),
        "hachi_get_template" => Some(&["repo_path", "target", "path"]),
        "hachi_get_compliance_checklist" => Some(&["repo_path", "target", "category", "query"]),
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
            "name": "hachi_run_gates",
            "description": "Run a hachi mechanical gate against the consumer repository and return structured pass/fail diagnostics. Executes the resolved stack's gate script (and any consumer-repository checker it invokes) as a subprocess with this server's permissions. isError is true when the gate fails or times out. The JSON text in the result still carries gate, passed, exit_code, timed_out, stdout, and stderr.",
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
    fn list_rules_rejects_an_explicitly_blank_target() {
        let mut server = McpServer::new(true);
        for target in ["", " \t\n"] {
            let args = json!({ "repo_path": "/", "target": target });
            assert!(matches!(
                server.dispatch_tool("hachi_list_rules", args.as_object().expect("arguments")),
                Err(ToolCallError::InvalidParams(msg)) if msg.contains("'target'")
            ));
        }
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
    fn a_response_line_never_exceeds_the_limit_after_escaping() {
        // 6 MiB of backslashes: 12 MiB as the result text, 24 MiB once that text is escaped
        // again inside its response.
        let text = "\\".repeat(6 * 1024 * 1024);
        let inner = to_pretty_json(&Text { text }).ok().expect("the text fits");
        assert!(inner.len() <= MAX_TOOL_RESULT_BYTES);
        let resp = jsonrpc_ok(
            json!(7),
            json!({ "content": [{ "type": "text", "text": inner }], "isError": false }),
        );
        let line = encode_response(&resp, MAX_RESPONSE_BYTES);
        assert!(line.len() <= MAX_RESPONSE_BYTES, "{}", line.len());
        let sent: Value = serde_json::from_slice(&line).expect("valid JSON");
        assert_eq!(sent["id"], 7);
        assert_eq!(sent["result"]["isError"], true);
        assert!(
            sent["result"]["content"][0]["text"]
                .as_str()
                .expect("text")
                .contains("byte limit")
        );

        // An error response keeps its code; an ID too long to echo gets the minimal answer.
        let error = jsonrpc_error(json!("e"), -32601, &"\u{1}".repeat(4 * 1024 * 1024));
        let sent: Value =
            serde_json::from_slice(&encode_response(&error, MAX_RESPONSE_BYTES)).expect("JSON");
        assert_eq!(
            (sent["id"].clone(), sent["error"]["code"].clone()),
            (json!("e"), json!(-32601))
        );
        let long_id = jsonrpc_error(json!("\u{1}".repeat(3 * 1024 * 1024)), -32601, "x");
        let line = encode_response(&long_id, MAX_RESPONSE_BYTES);
        let null_id = serde_json::to_vec(&minimal_response(Value::Null)).expect("json");
        assert_eq!(line, null_id);
        // A small response is written as it is.
        let small = jsonrpc_ok(json!(1), json!({}));
        assert_eq!(
            encode_response(&small, MAX_RESPONSE_BYTES),
            serde_json::to_vec(&small).expect("json")
        );
    }

    #[test]
    fn the_shortest_answer_keeps_the_request_id_whenever_its_room_was_kept() {
        let id = json!(format!("req-{}", "x".repeat(4096)));
        let shortest = serialized_len(&minimal_response(id.clone()));
        assert_eq!(
            shortest,
            serde_json::to_vec(&minimal_response(id.clone()))
                .expect("json")
                .len()
        );
        // Neither the result nor the shorter tool error fits; the room kept for the request is
        // exactly its shortest answer, which still echoes its ID.
        let resp = jsonrpc_ok(
            id.clone(),
            json!({ "content": [{ "type": "text", "text": "y".repeat(8192) }], "isError": false }),
        );
        let sent: Value =
            serde_json::from_slice(&encode_response(&resp, shortest)).expect("valid JSON");
        assert_eq!(sent["id"], id);
        assert_eq!(sent["error"]["code"], -32603);
        // The ID each message's answer carries is reserved, `null` only for an invalid one.
        assert_eq!(
            reply_id(&json!({ "id": "a", "method": "ping" })),
            json!("a")
        );
        assert_eq!(
            reply_id(&json!({ "id": 1.5, "method": "ping" })),
            Value::Null
        );
        assert_eq!(reply_id(&json!([1])), Value::Null);
    }

    #[test]
    fn an_in_process_batch_answer_has_the_stdio_size_limit() {
        let batch_session = || McpServer {
            offline: true,
            protocol_version: Some(BATCH_PROTOCOL_VERSION),
        };
        // Forty "method not found" errors that each quote a 1 MiB method name: 40 MiB of
        // responses, which one answer must not hold.
        let method = "m".repeat(1024 * 1024);
        let batch = Value::Array(
            (0..40)
                .map(|id| json!({ "jsonrpc": "2.0", "id": id, "method": method }))
                .collect(),
        );
        let answer = batch_session()
            .handle_message(&batch)
            .expect("a batch answer");
        let encoded = serde_json::to_vec(&answer).expect("json");
        assert!(encoded.len() <= MAX_RESPONSE_BYTES, "{}", encoded.len());
        let answers = answer.as_array().expect("an array");
        assert_eq!(answers.len(), 40);
        for (id, resp) in answers.iter().enumerate() {
            assert_eq!(resp["id"], id, "{id}");
            assert_eq!(resp["error"]["code"], -32601, "{id}");
        }
        let last = answers[39]["error"]["message"].as_str().expect("message");
        assert!(last.contains("message omitted"), "{last}");

        // The answer is the line the stdio transport writes for the same frame.
        let mut line = Vec::new();
        batch_session()
            .respond(&batch, &mut line)
            .expect("write into memory");
        assert_eq!(
            serde_json::from_slice::<Value>(&line).expect("one JSON line"),
            answer
        );
        // A single message is bounded the same way, and a notification still gets nothing.
        let single = batch_session()
            .handle_message(&json!({ "jsonrpc": "2.0", "id": 1, "method": "x".repeat(20 << 20) }))
            .expect("an answer");
        assert_eq!(single["error"]["code"], -32601);
        assert!(serde_json::to_vec(&single).expect("json").len() <= MAX_RESPONSE_BYTES);
        assert!(
            batch_session()
                .handle_message(&json!({ "jsonrpc": "2.0", "method": "ping" }))
                .is_none()
        );
    }

    #[test]
    fn an_over_long_error_message_is_cut_at_a_character_boundary() {
        let cut = bounded_text("é".repeat(MAX_TOOL_RESULT_BYTES));
        assert!(cut.len() <= MAX_TOOL_RESULT_BYTES, "{}", cut.len());
        assert!(cut.ends_with("(message cut short)"));
        assert_eq!(bounded_text("short".to_string()), "short");
    }
}
