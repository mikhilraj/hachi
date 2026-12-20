//! MCP's JSON-RPC transport. The host supplies session state and method handlers.
//! Both in-memory calls and stdio use the same admission and response budgets.
pub mod encoding;
pub mod request;
mod transport;

pub use transport::{
    Endpoint, MAX_IN_FLIGHT, handle_message, serve_io, serve_stdio, write_message,
};

mod limits;
pub use limits::{MAX_RESPONSE_BYTES, MAX_RPC_FRAME_BYTES, MAX_TOOL_RESULT_BYTES};
