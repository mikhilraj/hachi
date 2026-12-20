//! Count or encode JSON under the transport's per-response byte budget.
use crate::MAX_RESPONSE_BYTES;
use crate::request::{is_valid_request_id, jsonrpc_error, jsonrpc_ok};
use shared_serialization_infrastructure::serde_json::{self, Value, json};
use std::io::{self, Write};

/// The message of the shortest answer a request can get (see [`minimal_response`]).
const MINIMAL_MESSAGE: &str =
    "internal error: the response would exceed the JSON-RPC message size limit";

/// An in-memory writer that fails once it would hold more than `limit` bytes.
pub struct BoundedBuffer {
    bytes: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl BoundedBuffer {
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    pub fn exceeded(&self) -> bool {
        self.exceeded
    }

    pub fn new(limit: usize) -> Self {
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

/// The ID the response to `message` carries: its own when it is a valid request ID, `null`
/// otherwise (as the request handler answers it).
pub(crate) fn reply_id(message: &Value) -> Value {
    message
        .get("id")
        .filter(|id| is_valid_request_id(id))
        .cloned()
        .unwrap_or(Value::Null)
}

/// The shortest answer to the request `id`, which every response line keeps room for: an error
/// that echoes the ID and says the response would exceed the size limit.
pub(crate) fn minimal_response(id: Value) -> Value {
    jsonrpc_error(id, -32603, MINIMAL_MESSAGE)
}

/// How many bytes `value` takes serialized, counted without being stored.
pub fn serialized_len(value: &Value) -> usize {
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
/// fit, a minimal error answers with the request's ID. Every response line keeps room for
/// that answer: a single response has the whole limit, which an ID read from a frame of at most
/// [`crate::MAX_RPC_FRAME_BYTES`] never fills, and a batch keeps room for each member's own (see
/// the frame encoder). Only an ID too long to echo within `limit` at all, which no frame
/// can carry, is answered with a `null` ID.
pub fn encode_response(resp: &Value, limit: usize) -> Vec<u8> {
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
pub fn encode_within(value: &Value, limit: usize) -> Option<Vec<u8>> {
    let mut out = BoundedBuffer::new(limit);
    serde_json::to_writer(&mut out, value)
        .ok()
        .map(|()| out.bytes)
}
