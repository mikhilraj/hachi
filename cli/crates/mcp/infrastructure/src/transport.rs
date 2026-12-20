//! Admit a whole frame before scheduling work or applying cancellations.
mod input;
mod output;
mod stdio;
mod workers;

use input::{BoundedLine, read_bounded_line};
use output::{ResponseFrame, SharedWriter, emit};
pub use stdio::serve_stdio;
pub use workers::MAX_IN_FLIGHT;
use workers::{CancelFlags, FlightGuard, InFlight, note_cancellations};

use crate::encoding::{minimal_response, reply_id, serialized_len};
use crate::request::{extract_object_params, is_valid_request_id, jsonrpc_error, request_parts};
use crate::{MAX_RESPONSE_BYTES, MAX_RPC_FRAME_BYTES};
use shared_kernel_domain::error::{HachiError, Result};
use shared_serialization_infrastructure::serde_json::{self, Map, Value};
use std::io::{BufRead, Write};
use std::panic::AssertUnwindSafe;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

/// JSON-RPC server error returned when [`MAX_IN_FLIGHT`] is already reached.
const SERVER_BUSY: i64 = -32000;

/// The one supported revision whose base protocol requires a server to accept JSON-RPC batches.
/// Earlier revisions never defined batching and later ones removed it.
const BATCH_PROTOCOL_VERSION: &str = "2025-03-26";

/// Maximum number of messages accepted in one JSON-RPC batch.
const MAX_BATCH_MESSAGES: usize = 100;

/// One client connection. Workers snapshot the negotiated revision and share the
/// session's input-closed flag so a disconnected client cannot approve new work.
pub trait Endpoint: Send + Sized {
    fn snapshot(&self) -> Self;
    fn input_closed(&self) -> &AtomicBool;
    fn protocol_version(&self) -> Option<&str>;
    /// A rejected tool call stays on the reader and consumes no worker slot.
    fn accepts_tool(&self, id: &Value, params: &Map<String, Value>) -> bool;
    /// Called only for valid envelopes with request IDs.
    fn handle_request(
        &mut self,
        method: &str,
        id: Value,
        msg: &Value,
        flag: Option<&Arc<AtomicBool>>,
        notify: &dyn Fn(&Value),
    ) -> Option<Value>;
}

pub fn serve_io<R: BufRead, W: Write + Send>(
    server: &mut impl Endpoint,
    reader: R,
    writer: W,
) -> Result<()> {
    serve_with_hub(server, reader, writer, &InFlight::default())
}

fn serve_with_hub<R: BufRead, W: Write + Send>(
    server: &mut impl Endpoint,
    mut reader: R,
    writer: W,
    hub: &InFlight,
) -> Result<()> {
    server.input_closed().store(false, Ordering::SeqCst);
    let shared = SharedWriter {
        inner: Mutex::new(writer),
        hub,
        #[cfg(test)]
        before_lock: None,
    };
    let result = thread::scope(|scope| {
        let result = pump(server, &mut reader, &shared, scope);
        server.input_closed().store(true, Ordering::SeqCst);
        if result.is_err() {
            hub.active().cancel_all();
        }
        #[cfg(unix)]
        if result.is_ok() && hub.stdout.is_some() {
            // Watch for disconnects until all tools have finished. The scope
            // joins the writers, which report their own flush errors.
            while hub.has_running_tools() {
                hub.poll_stdio(None);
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

fn pump<'scope, 'env, R, W>(
    server: &mut (impl Endpoint + 'scope),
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
                dispatch_frame(server, parsed, out, scope)?;
            }
        }
    }
}

fn dispatch_frame<'scope, 'env, W>(
    server: &mut (impl Endpoint + 'scope),
    msg: Value,
    out: &'scope SharedWriter<W>,
    scope: &'scope thread::Scope<'scope, 'env>,
) -> Result<()>
where
    W: Write + Send,
    'env: 'scope,
{
    match admit(server, &msg, out.hub) {
        Err(err) => emit(out, &err),
        Ok(Some(guard)) => {
            let worker = server.snapshot();
            scope.spawn(move || execute_frame(worker, msg, guard, out));
            Ok(())
        }
        Ok(None) => out.write_frame(respond(server, &msg, &CancelFlags::new(), &|_| {}), None),
    }
}

fn admit<'a>(
    server: &impl Endpoint,
    msg: &Value,
    hub: &'a InFlight,
) -> std::result::Result<Option<FlightGuard<'a>>, Value> {
    if let Value::Array(items) = msg
        && let Some(rejection) = batch_rejection(server, items)
    {
        return Err(rejection);
    }
    let runs_tool = frame_runs_a_tool(server, msg);
    let guard = hub.try_acquire(msg, runs_tool)?;
    // Register a batch's own IDs before applying any cancellations. Valid notifications
    // for earlier requests still take effect when all workers are busy.
    note_cancellations(hub, msg);
    if runs_tool && guard.is_none() {
        return Err(busy_response(msg));
    }
    Ok(guard)
}

fn frame_runs_a_tool(server: &impl Endpoint, msg: &Value) -> bool {
    if server.protocol_version().is_none() {
        return false;
    }
    let is_tool = |message: &Value| {
        message.get("jsonrpc").and_then(Value::as_str) == Some("2.0")
            && message.get("method").and_then(Value::as_str) == Some("tools/call")
            && message.get("id").is_some_and(|id| {
                is_valid_request_id(id)
                    && extract_object_params(message.get("params"))
                        .is_ok_and(|params| server.accepts_tool(id, params))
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
    server: &mut impl Endpoint,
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
        if let Some(resp) = handle_single(server, msg, false, flag, notify) {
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
        let Some(resp) = handle_single(server, message, true, flag, notify) else {
            continue;
        };
        let room = MAX_RESPONSE_BYTES.saturating_sub(written + 1 + reserved);
        written += 1 + frame.push(&resp, room, flag);
    }
    frame
}

pub fn handle_message(server: &mut impl Endpoint, msg: &Value) -> Option<Value> {
    let mut line = Vec::new();
    write_message(server, msg, &mut line).ok()?;
    serde_json::from_slice(&line).ok()
}

/// Write one already-decoded frame with the same limits and cancellation
/// rules as the stream transport. Notifications write nothing.
pub fn write_message(
    server: &mut impl Endpoint,
    msg: &Value,
    writer: &mut impl Write,
) -> Result<()> {
    let hub = InFlight::default();
    let guard = match admit(server, msg, &hub) {
        Ok(guard) => guard,
        Err(err) => {
            let mut frame = ResponseFrame {
                batch: false,
                replies: Vec::new(),
            };
            frame.push(&err, MAX_RESPONSE_BYTES, None);
            return frame.write_to(writer);
        }
    };
    let empty = CancelFlags::new();
    let flags = guard.as_ref().map_or(&empty, |guard| &guard.flags);
    respond(server, msg, flags, &|_| {}).write_to(writer)
}

/// The single error that answers a whole batch this session must not run, if any.
fn batch_rejection(server: &impl Endpoint, messages: &[Value]) -> Option<Value> {
    if server.protocol_version() != Some(BATCH_PROTOCOL_VERSION) {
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
            &format!("invalid request: JSON-RPC batch exceeds {MAX_BATCH_MESSAGES} message limit"),
        ));
    }
    None
}

fn handle_single(
    server: &mut impl Endpoint,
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

    server.handle_request(method, id, msg, flag, notify)
}

fn execute_frame<W: Write + Send>(
    mut server: impl Endpoint,
    msg: Value,
    mut guard: FlightGuard<'_>,
    out: &SharedWriter<W>,
) {
    let run = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let frame = respond(&mut server, &msg, &guard.flags, &|notification| {
            if let Err(err) = emit(out, notification) {
                out.hub.active().fail(err);
            }
        });
        out.write_frame(frame, Some(&mut guard))
    }));
    match run {
        Ok(Ok(())) => {}
        Ok(Err(err)) => guard.hub.active().fail(err),
        Err(_) => guard.hub.active().fail(HachiError::InvalidArgument(
            "internal error while handling a tool call".to_string(),
        )),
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

#[cfg(test)]
mod tests;
