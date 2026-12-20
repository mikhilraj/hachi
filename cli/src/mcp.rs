//! Compose the MCP session with Hachi's existing query, catalog and workflow handlers.
//! The transport owns frame admission and delivery for both public entry points.
use crate::error::{HachiError, Result};
use crate::graph::GraphCache;
pub use definitions::tool_definitions;
use mcp_infrastructure::request::{
    extract_object_params, jsonrpc_error, jsonrpc_ok, validate_request_meta,
};
pub use mcp_infrastructure::{MAX_RESPONSE_BYTES, MAX_RPC_FRAME_BYTES, MAX_TOOL_RESULT_BYTES};
#[cfg(test)]
use mcp_presentation::protocol::DEFAULT_PROTOCOL_VERSION;
use mcp_presentation::tools::graph_fields;
use shared_serialization_infrastructure::serde_json::{Map, Value, json};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, atomic::AtomicBool};
use tools::to_pretty_json;

mod compiler;
mod definitions;
mod dispatch;
mod prompts;
mod resources;
mod session;
mod tools;
#[path = "workflow.rs"]
mod workflow;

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
    /// [`mcp_infrastructure::MAX_IN_FLIGHT`] at once, so a slow gate does not delay `ping`.
    /// Responses are written as complete frames under one lock. A clean end of input waits
    /// for those threads to finish. A failed read cancels them first so their child processes
    /// are reaped.
    ///
    /// Returns `Ok(())` on a clean end of input and an error when the transport fails.
    pub fn serve_io<R: BufRead, W: Write + Send>(&mut self, reader: R, writer: W) -> Result<()> {
        mcp_infrastructure::serve_io(self, reader, writer)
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
        mcp_infrastructure::handle_message(self, msg)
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

/// Serve the MCP JSON-RPC 2.0 protocol over process `stdin` / `stdout`.
pub fn serve_stdio(offline: bool) -> Result<()> {
    mcp_infrastructure::serve_stdio(&mut McpServer::new(offline))
}

/// Serve the MCP JSON-RPC 2.0 protocol over any `BufRead` / `Write` pair (for tests & stdio).
pub fn serve_io<R: BufRead, W: Write + Send>(reader: R, writer: W, offline: bool) -> Result<()> {
    let mut server = McpServer::new(offline);
    server.serve_io(reader, writer)
}

/// Handle one decoded JSON-RPC 2.0 frame on a fresh session; returns `None` for notifications.
pub fn handle_message(msg: &Value, offline: bool) -> Option<Value> {
    let mut server = McpServer::new(offline);
    server.handle_message(msg)
}

#[cfg(test)]
mod tests;
