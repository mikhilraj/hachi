use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufWriter, Write};
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::error::{HachiError, Result};
use crate::graph::{DEFAULT_BYTES, GraphCache, ImpactFilter, MAX_BYTES, MIN_BYTES};
use crate::proc::CancelScope;
use crate::query;

mod compiler;
mod prompts;
mod resources;
#[path = "workflow.rs"]
mod workflow;

/// Most tool calls that may run at once. One more is refused with a JSON-RPC error instead of
/// starting another thread. A batch that runs tools counts as one slot and executes its members
/// one after another.
const MAX_IN_FLIGHT: usize = 8;

/// JSON-RPC server error returned when [`MAX_IN_FLIGHT`] is already reached.
const SERVER_BUSY: i64 = -32000;

type CancelFlags = HashMap<Value, Arc<AtomicBool>>;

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
    "contracts-verify",
    "contracts-drift",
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
    graphs: Arc<GraphCache>,
    workflows: Arc<workflow::Store>,
    offline: bool,
    elicitation: bool,
    input_closed: Arc<AtomicBool>,
    /// Protocol revision agreed by this session's `initialize`; `None` until the session is
    /// initialized.
    protocol_version: Option<&'static str>,
}

impl McpServer {
    pub fn new(offline: bool) -> Self {
        Self {
            offline,
            graphs: Arc::default(),
            workflows: Arc::default(),
            elicitation: false,
            input_closed: Arc::default(),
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
    pub fn serve_io<R: BufRead, W: Write + Send>(&mut self, reader: R, writer: W) -> Result<()> {
        self.serve_with_hub(reader, writer, &InFlight::default())
    }

    fn serve_with_hub<R: BufRead, W: Write + Send>(
        &mut self,
        mut reader: R,
        writer: W,
        hub: &InFlight,
    ) -> Result<()> {
        self.input_closed.store(false, Ordering::SeqCst);
        let shared = SharedWriter {
            inner: Mutex::new(writer),
            hub,
        };
        let result = thread::scope(|scope| {
            let result = self.pump(&mut reader, &shared, scope);
            self.input_closed.store(true, Ordering::SeqCst);
            if result.is_err() {
                hub.active().cancel_all();
            }
            #[cfg(unix)]
            if result.is_ok() && hub.stdout.is_some() {
                // Watch for disconnects until all tools have finished. The scope
                // joins the writers, which report their own flush errors.
                while hub.has_running_tools() {
                    hub.poll_stdio(-1);
                }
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
            graphs: self.graphs.clone(),
            workflows: self.workflows.clone(),
            elicitation: self.elicitation,
            input_closed: self.input_closed.clone(),
            protocol_version: self.protocol_version,
        }
    }

    fn pump<'scope, 'env, R, W>(
        &mut self,
        reader: &mut R,
        out: &'scope SharedWriter<W>,
        scope: &'scope thread::Scope<'scope, 'env>,
    ) -> Result<()>
    where
        R: BufRead,
        W: Write + Send,
        'env: 'scope,
    {
        let hub = out.hub;
        loop {
            if let Some(err) = hub.take_error() {
                return Err(err);
            }
            let line = read_bounded_line(reader, MAX_RPC_FRAME_BYTES)
                .map_err(|err| HachiError::io("stdin", err))?;
            if let Some(err) = hub.take_error() {
                return Err(err);
            }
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
                    self.dispatch_frame(parsed, out, scope)?;
                }
            }
        }
    }

    fn dispatch_frame<'scope, 'env, W>(
        &mut self,
        msg: Value,
        out: &'scope SharedWriter<W>,
        scope: &'scope thread::Scope<'scope, 'env>,
    ) -> Result<()>
    where
        W: Write + Send,
        'env: 'scope,
    {
        match self.admit(&msg, out.hub) {
            Err(err) => emit(out, &err),
            Ok(Some(guard)) => {
                let worker = self.snapshot();
                scope.spawn(move || execute_frame(worker, msg, guard, out));
                Ok(())
            }
            Ok(None) => out.write_frame(self.respond(&msg, &CancelFlags::new(), &|_| {})),
        }
    }

    fn admit<'a>(
        &self,
        msg: &Value,
        hub: &'a InFlight,
    ) -> std::result::Result<Option<FlightGuard<'a>>, Value> {
        if let Value::Array(items) = msg
            && let Some(rejection) = self.batch_rejection(items)
        {
            return Err(rejection);
        }
        let runs_tool = self.frame_runs_a_tool(msg);
        let guard = hub.try_acquire(msg, runs_tool)?;
        // Register a batch's own IDs before applying any cancellations. Valid notifications
        // for earlier requests still take effect when all workers are busy.
        note_cancellations(hub, msg);
        if runs_tool && guard.is_none() {
            return Err(busy_response(msg));
        }
        Ok(guard)
    }

    /// Check the params envelope before reserving a worker, including in a batch.
    fn tool_rejection(&self, id: &Value, raw: Option<&Value>) -> Option<Value> {
        let params = match extract_object_params(raw) {
            Ok(params) => params,
            Err(message) => return Some(jsonrpc_error(id.clone(), -32602, message)),
        };
        self.begin_tool_call(id, params).err()
    }

    fn frame_runs_a_tool(&self, msg: &Value) -> bool {
        if self.protocol_version.is_none() {
            return false;
        }
        let is_tool = |message: &Value| {
            message.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
                && message.get("method").and_then(Value::as_str) == Some("tools/call")
                && message.get("id").is_some_and(|id| {
                    is_valid_request_id(id)
                        && self.tool_rejection(id, message.get("params")).is_none()
                })
        };
        match msg {
            Value::Array(items) => items.iter().any(is_tool),
            other => is_tool(other),
        }
    }

    /// Encode each reply once, reserving room for every later ID. Keep the encoded
    /// members separate until publication so cancellation never requires reparsing JSON.
    fn respond(
        &mut self,
        msg: &Value,
        flags: &CancelFlags,
        notify: &dyn Fn(&Value),
    ) -> ResponseFrame {
        let mut frame = ResponseFrame {
            batch: msg.is_array(),
            replies: Vec::new(),
        };
        let Value::Array(messages) = msg else {
            let flag = msg.get("id").and_then(|id| flags.get(id));
            if let Some(resp) = self.handle_single(msg, false, flag, notify) {
                frame.push(&resp, MAX_RESPONSE_BYTES, flag);
            }
            return frame;
        };
        // The shortest answer to each message with its separator, and the closing bracket. A
        // notification needs none, but keeping room for one only leaves later members more.
        let shortest: Vec<usize> = messages
            .iter()
            .map(|message| serialized_len(&minimal_response(reply_id(message))) + 1)
            .collect();
        let mut reserved = shortest.iter().sum::<usize>() + 1;
        let mut written = 0usize;
        for (message, shortest) in messages.iter().zip(shortest) {
            // From here on, kept only for the messages after this one.
            reserved -= shortest;
            let flag = message.get("id").and_then(|id| flags.get(id));
            let Some(resp) = self.handle_single(message, true, flag, notify) else {
                continue;
            };
            let room = MAX_RESPONSE_BYTES.saturating_sub(written + 1 + reserved);
            written += 1 + frame.push(&resp, room, flag);
        }
        frame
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
        let hub = InFlight::default();
        let guard = match self.admit(msg, &hub) {
            Ok(guard) => guard,
            Err(err) => {
                return serde_json::from_slice(&encode_response(&err, MAX_RESPONSE_BYTES)).ok();
            }
        };
        let empty = CancelFlags::new();
        let flags = guard.as_ref().map_or(&empty, |guard| &guard.flags);
        let mut line = Vec::new();
        self.respond(msg, flags, &|_| {}).write_to(&mut line).ok()?;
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

    fn handle_single(
        &mut self,
        msg: &Value,
        in_batch: bool,
        flag: Option<&Arc<AtomicBool>>,
        notify: &dyn Fn(&Value),
    ) -> Option<Value> {
        let (method, raw_id) = match request_parts(msg, in_batch) {
            Ok(parts) => parts,
            Err(err) => return Some(err),
        };

        // Per JSON-RPC 2.0, notifications omit `id` and never receive a response.
        let id = raw_id.cloned()?;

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
                let negotiated = SUPPORTED_PROTOCOL_VERSIONS
                    .iter()
                    .copied()
                    .find(|supported| *supported == requested_version)
                    .unwrap_or(DEFAULT_PROTOCOL_VERSION);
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

    fn list_tools(&self) -> Value {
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

    /// Validate `tools/call` params. `Err` is the JSON-RPC response for a request that must not
    /// run; `Ok` is the tool name and its argument object.
    fn begin_tool_call<'a>(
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
    fn answer_tool_call(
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

    fn structured_output(&self) -> bool {
        matches!(self.protocol_version, Some("2025-06-18" | "2025-11-25"))
    }

    fn tool_response(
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
                    && (!body.is_error || name == "hachi_apply_plan")
                    && (graph_fields(name).is_some()
                        || compiler::keys(name).is_some()
                        || name.starts_with("hachi_workflow_"))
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

    /// Run tool `name` and return its result as JSON text.
    fn dispatch_tool(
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
                self.graphs.apply_plan(repo, args, &self.input_closed)
            } else {
                self.graphs.compile_tool(repo, name, args)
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
        let repo_key = if graph_fields(name).is_some() || name == "hachi_workflow_start" {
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
            other => Err(ToolCallError::InvalidParams(format!(
                "unknown tool '{other}'"
            ))),
        }
    }
}

enum ToolCallError {
    Protocol(String),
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

/// Validate the envelope before deciding whether to answer, run a tool, or report saturation.
fn request_parts(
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

fn is_valid_request_id(id: &Value) -> bool {
    match id {
        Value::String(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn validate_request_meta(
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
    let writer = BufWriter::new(io::stdout());
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        let hub = InFlight {
            stdout: StdoutMonitor::open().map_err(|e| HachiError::io("stdout", e))?,
            ..InFlight::default()
        };
        // Buffer above the poll, so a complete buffered line never waits for more input.
        let fd = io::stdin()
            .as_fd()
            .try_clone_to_owned()
            .map_err(|e| HachiError::io("stdin", e))?;
        let reader = io::BufReader::new(SessionInput {
            file: fd.into(),
            hub: &hub,
        });
        #[cfg(target_vendor = "apple")]
        if let Some(StdoutMonitor::Stream(stream)) = &hub.stdout {
            return McpServer::new(offline).serve_with_hub(reader, BufWriter::new(stream), &hub);
        }
        McpServer::new(offline).serve_with_hub(reader, writer, &hub)
    }
    #[cfg(not(unix))]
    serve_io(io::stdin().lock(), writer, offline)
}

#[cfg(unix)]
struct SessionInput<'a> {
    file: std::fs::File,
    hub: &'a InFlight,
}

#[cfg(unix)]
enum InputStatus {
    Waiting,
    Ready,
    CheckEof,
}

#[cfg(unix)]
impl io::Read for SessionInput<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        use std::os::fd::AsRawFd;
        while !self.hub.has_failed() {
            match self.hub.poll_stdio(self.file.as_raw_fd()) {
                InputStatus::Waiting => continue,
                InputStatus::Ready => return self.file.read(buf),
                InputStatus::CheckEof => {
                    // A hangup can still have queued requests. Only an empty
                    // read confirms both ends closed while the server was idle.
                    if self.file.read(buf)? != 0 {
                        self.hub.active().broken_pipe();
                    }
                    return Ok(0);
                }
            }
        }
        Ok(0)
    }
}

/// Serve the MCP JSON-RPC 2.0 protocol over any `BufRead` / `Write` pair (for tests & stdio).
pub fn serve_io<R: BufRead, W: Write + Send>(reader: R, writer: W, offline: bool) -> Result<()> {
    let mut server = McpServer::new(offline);
    server.serve_io(reader, writer)
}

struct ResponseFrame {
    batch: bool,
    replies: Vec<(Vec<u8>, Option<Arc<AtomicBool>>)>,
}

impl ResponseFrame {
    fn push(&mut self, resp: &Value, room: usize, flag: Option<&Arc<AtomicBool>>) -> usize {
        let bytes = encode_response(resp, room);
        let len = bytes.len();
        self.replies.push((bytes, flag.cloned()));
        len
    }

    fn write_to(mut self, writer: &mut impl Write) -> Result<()> {
        // The caller holds the stdout lock. Recheck even replies that finished before
        // a slow sibling or before another writer released the lock.
        self.replies
            .retain(|(_, flag)| !flag.as_ref().is_some_and(|f| f.load(Ordering::SeqCst)));
        if self.replies.is_empty() {
            return Ok(());
        }
        for (index, (bytes, _)) in self.replies.iter().enumerate() {
            if self.batch {
                write_bytes(writer, if index == 0 { b"[" } else { b"," })?;
            }
            write_bytes(writer, bytes)?;
        }
        write_bytes(writer, if self.batch { b"]\n" } else { b"\n" })?;
        writer.flush().map_err(|e| HachiError::io("stdout", e))
    }
}

/// Stdout shared by the reader thread and tool workers. Each write is one complete frame.
struct SharedWriter<'a, W> {
    hub: &'a InFlight,
    inner: Mutex<W>,
}

impl<W: Write> SharedWriter<'_, W> {
    fn write_frame(&self, frame: ResponseFrame) -> Result<()> {
        if frame.replies.is_empty() {
            return Ok(());
        }
        let mut writer = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        frame.write_to(&mut *writer)
    }
}

fn emit<W: Write>(out: &SharedWriter<W>, resp: &Value) -> Result<()> {
    let mut frame = ResponseFrame {
        batch: false,
        replies: Vec::new(),
    };
    frame.push(resp, MAX_RESPONSE_BYTES, None);
    out.write_frame(frame)
}

#[cfg(unix)]
enum StdoutMonitor {
    Poll,
    #[cfg(target_vendor = "apple")]
    Stream(DarwinStream),
    #[cfg(not(target_vendor = "apple"))]
    Stream,
}

#[cfg(unix)]
fn socket_int(file: &std::fs::File, option: libc::c_int) -> io::Result<libc::c_int> {
    use std::os::fd::AsRawFd;

    let mut value: libc::c_int = 0;
    let mut len = size_of_val(&value) as libc::socklen_t;
    // SAFETY: the supplied buffer holds one int for the duration of the call.
    if unsafe {
        libc::getsockopt(
            file.as_raw_fd(),
            libc::SOL_SOCKET,
            option,
            (&raw mut value).cast(),
            &mut len,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(value)
}

#[cfg(unix)]
impl StdoutMonitor {
    fn open() -> io::Result<Option<Self>> {
        use std::os::fd::AsFd;
        use std::os::unix::fs::FileTypeExt;

        let file = std::fs::File::from(io::stdout().as_fd().try_clone_to_owned()?);
        let kind = file.metadata()?.file_type();
        if !kind.is_socket() {
            return Ok(kind.is_fifo().then_some(Self::Poll));
        }

        // A zero-byte send would deliver a real message on a datagram or seqpacket socket.
        if socket_int(&file, libc::SO_TYPE)? != libc::SOCK_STREAM {
            return Ok(Some(Self::Poll));
        }
        #[cfg(target_vendor = "apple")]
        return Ok(Some(Self::Stream(DarwinStream::new(file)?)));
        #[cfg(not(target_vendor = "apple"))]
        Ok(Some(Self::Stream))
    }

    fn disconnected(&self, events: libc::c_short) -> bool {
        if events & (libc::POLLERR | libc::POLLNVAL) != 0 {
            return true;
        }
        match self {
            Self::Poll => events & libc::POLLHUP != 0,
            #[cfg(target_vendor = "apple")]
            Self::Stream(stream) => stream.write_capacity(&stream.lock_queue()).is_err(),
            #[cfg(not(target_vendor = "apple"))]
            Self::Stream => {
                // A peer can close its reader without causing POLLHUP on Linux.
                // SAFETY: send reads no bytes and cannot block or raise SIGPIPE.
                let sent = unsafe {
                    libc::send(
                        libc::STDOUT_FILENO,
                        b"".as_ptr().cast(),
                        0,
                        libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                    )
                };
                sent < 0
                    && !matches!(
                        io::Error::last_os_error().kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    )
            }
        }
    }
}

// Darwin Unix streams silently discard writes after peer SHUT_RD. Both that
// shutdown and ordinary backpressure suppress EVFILT_WRITE without EV_EOF.
#[cfg(target_vendor = "apple")]
struct DarwinStream {
    file: std::fs::File,
    queue: Mutex<std::os::fd::OwnedFd>,
    // A second kqueue, so a writer can block for room without the queue lock
    // that the disconnect check needs.
    waiter: std::os::fd::OwnedFd,
    local: bool,
}

#[cfg(target_vendor = "apple")]
impl DarwinStream {
    fn new(file: std::fs::File) -> io::Result<Self> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

        // SAFETY: sockaddr is plain data. Only the family of the address is needed.
        let mut addr: libc::sockaddr = unsafe { std::mem::zeroed() };
        let mut len = size_of_val(&addr) as libc::socklen_t;
        // SAFETY: getsockname truncates the address to the supplied buffer size.
        if unsafe { libc::getsockname(file.as_raw_fd(), &mut addr, &mut len) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let local = i32::from(addr.sa_family) == libc::AF_UNIX;
        if local {
            let low: libc::c_int = 1;
            // SAFETY: SO_SNDLOWAT reads one int for the duration of the call.
            if unsafe {
                libc::setsockopt(
                    file.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_SNDLOWAT,
                    (&raw const low).cast(),
                    size_of_val(&low) as libc::socklen_t,
                )
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        let kqueue = || {
            // SAFETY: kqueue takes no arguments and returns a new descriptor on success.
            let fd = unsafe { libc::kqueue() };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: take sole ownership of the descriptor just created.
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        };
        Ok(Self {
            file,
            queue: Mutex::new(kqueue()?),
            waiter: kqueue()?,
            local,
        })
    }

    fn lock_queue(&self) -> std::sync::MutexGuard<'_, std::os::fd::OwnedFd> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Serialize the empty-queue check and second kevent with all local writes.
    // A reader can drain the queue between observations, restoring writability.
    fn write_capacity(&self, queue: &std::os::fd::OwnedFd) -> io::Result<usize> {
        let room = self.write_event(queue, 0)?;
        #[cfg(target_os = "macos")]
        if room == 0 && self.local && self.send_buffer_empty() {
            let room = self.write_event(queue, 0)?;
            if room == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            return Ok(room);
        }
        Ok(room)
    }

    #[cfg(target_os = "macos")]
    fn send_buffer_empty(&self) -> bool {
        use std::os::fd::AsRawFd;

        let fd = self.file.as_raw_fd();
        // A zero-byte send succeeds even on SHUT_RD, but refreshes the sender's
        // accounting after the peer discarded unread data. SO_NWRITE stays zero
        // even for a full Unix stream because the bytes live on the peer.
        // SAFETY: this is a stream socket and send reads no bytes.
        if unsafe {
            libc::send(
                fd,
                b"".as_ptr().cast(),
                0,
                libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
            )
        } < 0
        {
            return false;
        }

        // macOS sys/proc_info.h: socket_fdinfo.psi.soi_snd.sbi_hiwat is the
        // remaining byte allowance. SO_SNDBUF includes the bytes still queued.
        // libc exposes proc_pidfdinfo but not this structure. Only accept the
        // known ABI and treat unavailable accounting as backpressure.
        const PROC_PIDFDSOCKETINFO: libc::c_int = 3;
        const SOCKET_FDINFO_SIZE: usize = 792;
        const SND_HIWAT: usize = 236;
        let mut info = [0i32; SOCKET_FDINFO_SIZE / 4];
        // SAFETY: info is a writable buffer of exactly the supplied byte size.
        let n = unsafe {
            libc::proc_pidfdinfo(
                libc::getpid(),
                fd,
                PROC_PIDFDSOCKETINFO,
                info.as_mut_ptr().cast(),
                SOCKET_FDINFO_SIZE as libc::c_int,
            )
        };
        n == SOCKET_FDINFO_SIZE as libc::c_int
            && socket_int(&self.file, libc::SO_SNDBUF)
                .is_ok_and(|total| total > 0 && info[SND_HIWAT / 4] == total)
    }

    /// Report the room for a write, waiting up to `wait_ms` for some. Zero means none yet.
    fn write_event(
        &self,
        queue: &std::os::fd::OwnedFd,
        wait_ms: libc::c_long,
    ) -> io::Result<usize> {
        use std::os::fd::AsRawFd;

        let change = libc::kevent {
            ident: self.file.as_raw_fd() as usize,
            filter: libc::EVFILT_WRITE,
            flags: libc::EV_ADD,
            fflags: 0,
            data: 0,
            udata: std::ptr::null_mut(),
        };
        let timeout = libc::timespec {
            tv_sec: 0,
            tv_nsec: wait_ms * 1_000_000,
        };
        loop {
            let mut event = change;
            // SAFETY: both event buffers and the timeout live through kevent.
            let n = unsafe { libc::kevent(queue.as_raw_fd(), &change, 1, &mut event, 1, &timeout) };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if n == 0 {
                return Ok(0);
            }
            if event.flags & (libc::EV_EOF | libc::EV_ERROR) != 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            return Ok(event.data.max(0) as usize);
        }
    }
}

#[cfg(target_vendor = "apple")]
impl Write for &DarwinStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.local || bytes.is_empty() {
            return (&self.file).write(bytes);
        }
        loop {
            let queue = self.lock_queue();
            let room = self.write_capacity(&queue)?;
            if room != 0 {
                return (&self.file).write(&bytes[..bytes.len().min(room)]);
            }
            drop(queue);
            // A reader that makes room wakes this wait. A peer SHUT_RD never does,
            // so the timeout returns to the full check above.
            self.write_event(&self.waiter, 50)?;
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        (&self.file).flush()
    }
}

#[derive(Default)]
struct InFlight {
    active: Mutex<Active>,
    #[cfg(unix)]
    stdout: Option<StdoutMonitor>,
}

#[derive(Default)]
struct Active {
    workers: usize,
    writing: usize,
    flags: CancelFlags,
    failed: Option<HachiError>,
}

impl Active {
    #[cfg(unix)]
    fn broken_pipe(&mut self) {
        self.fail(HachiError::io("stdout", io::ErrorKind::BrokenPipe.into()));
    }

    fn cancel_all(&self) {
        for flag in self.flags.values() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    fn fail(&mut self, err: HachiError) {
        self.failed.get_or_insert(err);
        self.cancel_all();
    }
}

impl InFlight {
    fn active(&self) -> std::sync::MutexGuard<'_, Active> {
        self.active.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn try_acquire(
        &self,
        msg: &Value,
        runs_tool: bool,
    ) -> std::result::Result<Option<FlightGuard<'_>>, Value> {
        let mut active = self.active();
        if active.failed.is_some() {
            return Ok(None);
        }
        let mut seen = HashSet::new();
        for id in request_ids(msg) {
            if active.flags.contains_key(id) || !seen.insert(id) {
                return Err(jsonrpc_error(
                    id.clone(),
                    -32600,
                    "invalid request: duplicate request ID in flight or in this batch",
                ));
            }
        }
        if !runs_tool || active.workers >= MAX_IN_FLIGHT {
            return Ok(None);
        }
        let flags: CancelFlags = seen
            .into_iter()
            .map(|id| (id.clone(), Arc::new(AtomicBool::new(false))))
            .collect();
        active.flags.extend(flags.clone());
        active.workers += 1;
        Ok(Some(FlightGuard {
            hub: self,
            flags,
            writing: false,
        }))
    }

    fn cancel_id(&self, id: &Value) {
        if let Some(flag) = self.active().flags.get(id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    #[cfg(unix)]
    /// Poll once for input or a silent disconnect. Negative descriptors are ignored by poll.
    fn poll_stdio(&self, stdin: std::os::fd::RawFd) -> InputStatus {
        let mut fds = [
            libc::pollfd {
                fd: stdin,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                // A Darwin socket's read-side EOF would wake every poll during drain.
                fd: if matches!(self.stdout, Some(StdoutMonitor::Poll))
                    || (!cfg!(target_vendor = "apple") && self.stdout.is_some())
                {
                    libc::STDOUT_FILENO
                } else {
                    -1
                },
                events: libc::POLLERR | libc::POLLHUP,
                revents: 0,
            },
        ];
        if !self.poll(&mut fds, 50) {
            return InputStatus::Waiting;
        }
        if self
            .stdout
            .as_ref()
            .is_some_and(|out| out.disconnected(fds[1].revents))
        {
            // At EOF let writes report their own errors. A client may already have
            // received the final newline while the worker is still in flush().
            let idle = {
                let active = self.active();
                active.workers == active.writing
            };
            // Only this thread starts tools, so none starts during the second poll.
            if idle {
                if stdin < 0 {
                    return InputStatus::Waiting;
                }
                // A client that closes both ends can close stdout first. Give its
                // stdin a moment to follow before treating stdout as lost.
                if fds[0].revents == 0 && !self.poll(&mut fds[..1], 25) {
                    return InputStatus::Waiting;
                }
                if fds[0].revents != 0 {
                    return InputStatus::CheckEof;
                }
            }
            self.active().broken_pipe();
            return InputStatus::Waiting;
        }
        if fds[0].revents != 0 {
            InputStatus::Ready
        } else {
            InputStatus::Waiting
        }
    }

    #[cfg(unix)]
    /// Poll `fds` once. A failed poll returns false, and is recorded unless a signal caused it.
    fn poll(&self, fds: &mut [libc::pollfd], timeout_ms: libc::c_int) -> bool {
        // SAFETY: fds is a slice of initialized entries for the duration of the call.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) } < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                self.active().fail(HachiError::io("stdio", err));
            }
            return false;
        }
        true
    }

    #[cfg(unix)]
    fn has_running_tools(&self) -> bool {
        let active = self.active();
        active.workers != active.writing && active.failed.is_none()
    }

    #[cfg(unix)]
    fn has_failed(&self) -> bool {
        self.active().failed.is_some()
    }

    fn take_error(&self) -> Option<HachiError> {
        self.active().failed.take()
    }
}

struct FlightGuard<'a> {
    hub: &'a InFlight,
    flags: CancelFlags,
    writing: bool,
}

impl Drop for FlightGuard<'_> {
    fn drop(&mut self) {
        let mut active = self.hub.active();
        for id in self.flags.keys() {
            active.flags.remove(id);
        }
        active.workers -= 1;
        if self.writing {
            active.writing -= 1;
        }
    }
}

fn execute_frame<W: Write + Send>(
    mut server: McpServer,
    msg: Value,
    mut guard: FlightGuard<'_>,
    out: &SharedWriter<W>,
) {
    let run = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let frame = server.respond(&msg, &guard.flags, &|notification| {
            if let Err(err) = emit(out, notification) {
                out.hub.active().fail(err);
            }
        });
        {
            let mut active = guard.hub.active();
            for id in std::mem::take(&mut guard.flags).into_keys() {
                active.flags.remove(&id);
            }
            active.writing += 1;
        }
        guard.writing = true;
        out.write_frame(frame)
    }));
    match run {
        Ok(Ok(())) => {}
        Ok(Err(err)) => guard.hub.active().fail(err),
        Err(_) => guard.hub.active().fail(HachiError::InvalidArgument(
            "internal error while handling a tool call".to_string(),
        )),
    }
}

fn request_ids(msg: &Value) -> impl Iterator<Item = &Value> {
    msg.as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(msg))
        .iter()
        .filter_map(|message| message.get("id").filter(|id| is_valid_request_id(id)))
}

fn note_cancellations(hub: &InFlight, msg: &Value) {
    let apply = |message: &Value| {
        if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
            || message.get("id").is_some()
            || message.get("method").and_then(|method| method.as_str())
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

fn busy_response(msg: &Value) -> Value {
    let busy = |id| jsonrpc_error(id, SERVER_BUSY, "too many in-flight requests");
    if let Value::Array(items) = msg {
        Value::Array(
            items
                .iter()
                .filter_map(|item| match request_parts(item, true) {
                    Ok((_, id)) => id.cloned().map(busy),
                    Err(err) => Some(err),
                })
                .collect(),
        )
    } else {
        busy(reply_id(msg))
    }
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
        _ => compiler::keys(name),
    }
}

/// Tool-specific top-level graph fields, shared by schema and response negotiation.
fn graph_fields(name: &str) -> Option<&'static [(&'static str, &'static str, &'static str)]> {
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
                        "enum": ["check", "todo", "boundaries", "module-files", "rename-check", "contracts-verify", "contracts-drift"],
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

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    // Move potentially large resource and structured tool payloads into the envelope.
    let mut response = json!({"jsonrpc": "2.0"});
    response["id"] = id;
    response["result"] = result;
    response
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

    fn batch_server() -> McpServer {
        McpServer {
            protocol_version: Some(BATCH_PROTOCOL_VERSION),
            ..McpServer::new(true)
        }
    }

    fn tool(id: usize) -> Value {
        json!({"jsonrpc":"2.0", "id":id, "method":"tools/call",
            "params":{"name":"hachi_project_context"}})
    }

    #[test]
    fn invalid_frames_cannot_cancel_or_take_worker_slots() {
        let mut server = batch_server();
        let hub = InFlight::default();
        let mut invalid = tool(1);
        invalid["params"]["_meta"] = json!({"progressToken":false});
        assert!(server.admit(&invalid, &hub).unwrap().is_none());
        assert!(server.admit(&json!([invalid]), &hub).unwrap().is_none());
        let guard = server.admit(&tool(1), &hub).unwrap().unwrap();
        let cancel =
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}});
        let mut oversized = vec![cancel.clone(); MAX_BATCH_MESSAGES];
        oversized.push(tool(2));
        let err = server.admit(&Value::Array(oversized), &hub).err().unwrap();
        assert_eq!(err["error"]["code"], -32600);
        server.protocol_version = Some(DEFAULT_PROTOCOL_VERSION);
        let err = server.admit(&json!([tool(2), cancel]), &hub).err().unwrap();
        assert_eq!(err["error"]["code"], -32600);
        for (field, value) in [
            ("id", json!(2)),
            ("id", Value::Null),
            ("jsonrpc", json!("1.0")),
        ] {
            let mut invalid = cancel.clone();
            invalid[field] = value;
            assert!(server.admit(&invalid, &hub).unwrap().is_none());
        }
        assert_eq!(hub.active().workers, 1);
        assert!(!guard.flags[&json!(1)].load(Ordering::SeqCst));
        server.protocol_version = Some(BATCH_PROTOCOL_VERSION);
        server.admit(&json!([cancel]), &hub).unwrap();
        assert!(guard.flags[&json!(1)].load(Ordering::SeqCst));
    }

    #[test]
    fn duplicate_ids_reject_the_whole_frame_without_registering_a_prefix() {
        let server = batch_server();
        let hub = InFlight::default();
        let guard = server.admit(&tool(1), &hub).unwrap().unwrap();
        for msg in [
            tool(1),
            json!([tool(2), tool(1)]),
            json!([tool(2), tool(2)]),
            json!({"jsonrpc":"2.0","method":"ping","id":1}),
        ] {
            let err = server.admit(&msg, &hub).err().unwrap();
            assert_eq!(err["error"]["code"], -32600);
            assert!(
                err["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("duplicate")
            );
            assert_eq!(hub.active().flags.len(), 1);
        }
        drop(guard);
        assert!(server.admit(&tool(1), &hub).unwrap().is_some());
    }

    #[test]
    fn saturated_batches_keep_ids_and_bad_params_are_answered_on_the_reader() {
        let mut server = batch_server();
        let hub = InFlight::default();
        let _guards: Vec<_> = (0..MAX_IN_FLIGHT)
            .map(|id| server.admit(&tool(id), &hub).unwrap().unwrap())
            .collect();
        let batch = json!([tool(42), {"jsonrpc":"2.0","method":"notifications/initialized"},
                            {"jsonrpc":"2.0","method":"ping","id":"next"}]);
        let bad = json!({"jsonrpc":"2.0","method":"tools/call","id":43,"params":[]});
        let input = format!("{batch}\n{bad}\n[{bad}]\n");
        let mut output = Vec::new();
        server
            .serve_with_hub(input.as_bytes(), &mut output, &hub)
            .unwrap();
        let lines: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .collect::<serde_json::Result<_>>()
            .unwrap();
        assert_eq!(lines[0].as_array().unwrap().len(), 2);
        for (member, id) in lines[0]
            .as_array()
            .unwrap()
            .iter()
            .zip([json!(42), json!("next")])
        {
            assert_eq!(member["id"], id);
            assert_eq!(member["error"]["code"], SERVER_BUSY);
        }
        assert_eq!(lines[1]["error"]["code"], -32602);
        assert_eq!(lines[2][0]["error"]["code"], -32602);
    }

    #[test]
    fn saturated_batches_still_report_invalid_members_and_skip_notifications() {
        let server = batch_server();
        let hub = InFlight::default();
        let _guards: Vec<_> = (0..MAX_IN_FLIGHT)
            .map(|id| server.admit(&tool(id), &hub).unwrap().unwrap())
            .collect();
        let batch = json!([
            17,
            tool(42),
            {"jsonrpc":"2.0","method":"notifications/initialized"},
            {"jsonrpc":"2.0","method":"ping","id":false},
            {"jsonrpc":"2.0","id":43},
            {"jsonrpc":"1.0","method":"ping","id":"wrong-version"},
            {"jsonrpc":"2.0","method":"initialize","id":44},
            {"jsonrpc":"2.0","method":"ping","id":"next"}
        ]);
        let response = server.admit(&batch, &hub).err().unwrap();
        let replies: Vec<_> = response
            .as_array()
            .unwrap()
            .iter()
            .map(|member| json!([member["id"], member["error"]["code"]]))
            .collect();
        assert_eq!(
            Value::Array(replies),
            json!([
                [null, -32600],
                [42, SERVER_BUSY],
                [null, -32600],
                [43, -32600],
                ["wrong-version", -32600],
                [44, -32600],
                ["next", SERVER_BUSY]
            ])
        );
    }

    #[test]
    fn cancellation_after_encoding_suppresses_single_and_batch_replies() {
        let mut server = batch_server();
        let hub = InFlight::default();
        for msg in [tool(1), json!([tool(1)]), json!([tool(1), tool(2)])] {
            let guard = server.admit(&msg, &hub).unwrap().unwrap();
            let frame = server.respond(&msg, &guard.flags, &|_| {});
            assert_eq!(frame.replies.len(), guard.flags.len());
            let out = SharedWriter {
                inner: Mutex::new(Vec::new()),
                hub: &hub,
            };
            thread::scope(|scope| {
                let lock = out.inner.lock().unwrap();
                let writer = scope.spawn(|| out.write_frame(frame));
                hub.cancel_id(&json!(1));
                drop(lock);
                writer.join().unwrap().unwrap();
            });
            let bytes = out.inner.into_inner().unwrap();
            if guard.flags.len() == 1 {
                assert!(bytes.is_empty());
            } else {
                let result: Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(result.as_array().unwrap().len(), 1);
                assert_eq!(result[0]["id"], 2);
            }
        }
    }

    #[test]
    fn gate_description_distinguishes_reports_from_setup_errors() {
        let tools = tool_definitions(true);
        let gate = tools
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "hachi_run_gates")
            .unwrap();
        let description = gate["description"].as_str().unwrap();
        assert!(description.contains("timed_out only when true"));
        assert!(description.contains("plain text with isError: true"));
    }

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
    fn in_process_duplicate_id_rejections_have_the_stdio_size_limit() {
        let ping = json!({"jsonrpc":"2.0","id":"x".repeat(MAX_RESPONSE_BYTES),"method":"ping"});
        let batch = Value::Array(vec![ping.clone(), ping]);
        let answer = batch_server().handle_message(&batch).unwrap();
        assert!(serialized_len(&answer) <= MAX_RESPONSE_BYTES);
        assert_eq!(answer["id"], Value::Null);
        assert!(answer["error"].is_object());
    }

    #[test]
    fn an_in_process_batch_answer_has_the_stdio_size_limit() {
        // Forty "method not found" errors that each quote a 1 MiB method name: 40 MiB of
        // responses, which one answer must not hold.
        let method = "m".repeat(1024 * 1024);
        let batch = Value::Array(
            (0..40)
                .map(|id| json!({ "jsonrpc": "2.0", "id": id, "method": method }))
                .collect(),
        );
        let answer = batch_server()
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
        batch_server()
            .respond(&batch, &CancelFlags::new(), &|_| {})
            .write_to(&mut line)
            .expect("write into memory");
        assert_eq!(
            serde_json::from_slice::<Value>(&line).expect("one JSON line"),
            answer
        );
        // A single message is bounded the same way, and a notification still gets nothing.
        let single = batch_server()
            .handle_message(&json!({ "jsonrpc": "2.0", "id": 1, "method": "x".repeat(20 << 20) }))
            .expect("an answer");
        assert_eq!(single["error"]["code"], -32601);
        assert!(serde_json::to_vec(&single).expect("json").len() <= MAX_RESPONSE_BYTES);
        assert!(
            batch_server()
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
