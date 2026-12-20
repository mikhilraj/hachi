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
