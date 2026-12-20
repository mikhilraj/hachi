use super::*;
use crate::encoding::encode_response;
use crate::request::{extract_object_params, jsonrpc_ok, validate_request_meta};
use shared_serialization_infrastructure::serde_json::json;

/// No host services are needed for ID, cancellation and writer coordination tests.
#[derive(Clone)]
struct Probe {
    protocol_version: Option<&'static str>,
    closed: Arc<AtomicBool>,
}

impl Endpoint for Probe {
    fn snapshot(&self) -> Self {
        self.clone()
    }

    fn input_closed(&self) -> &AtomicBool {
        &self.closed
    }

    fn protocol_version(&self) -> Option<&str> {
        self.protocol_version
    }

    fn accepts_tool(&self, id: &Value, params: &Map<String, Value>) -> bool {
        validate_request_meta(id, params).is_ok()
    }

    fn handle_request(
        &mut self,
        _: &str,
        id: Value,
        msg: &Value,
        _: Option<&Arc<AtomicBool>>,
        _: &dyn Fn(&Value),
    ) -> Option<Value> {
        Some(match extract_object_params(msg.get("params")) {
            Ok(_) => jsonrpc_ok(id, json!({})),
            Err(message) => jsonrpc_error(id, -32602, message),
        })
    }
}

fn batch_server() -> Probe {
    Probe {
        protocol_version: Some(BATCH_PROTOCOL_VERSION),
        closed: Arc::default(),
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
    assert!(admit(&server, &invalid, &hub).unwrap().is_none());
    assert!(admit(&server, &json!([invalid]), &hub).unwrap().is_none());
    let guard = admit(&server, &tool(1), &hub).unwrap().unwrap();
    let cancel =
        json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}});
    let mut oversized = vec![cancel.clone(); MAX_BATCH_MESSAGES];
    oversized.push(tool(2));
    let err = admit(&server, &Value::Array(oversized), &hub)
        .err()
        .unwrap();
    assert_eq!(err["error"]["code"], -32600);
    server.protocol_version = Some("2025-11-25");
    let err = admit(&server, &json!([tool(2), cancel]), &hub)
        .err()
        .unwrap();
    assert_eq!(err["error"]["code"], -32600);
    for (field, value) in [
        ("id", json!(2)),
        ("id", Value::Null),
        ("jsonrpc", json!("1.0")),
    ] {
        let mut invalid = cancel.clone();
        invalid[field] = value;
        assert!(admit(&server, &invalid, &hub).unwrap().is_none());
    }
    assert_eq!(hub.active().workers, 1);
    assert!(!guard.flags[&json!(1)].load(Ordering::SeqCst));
    server.protocol_version = Some(BATCH_PROTOCOL_VERSION);
    admit(&server, &json!([cancel]), &hub).unwrap();
    assert!(guard.flags[&json!(1)].load(Ordering::SeqCst));
}

#[test]
fn duplicate_ids_reject_the_whole_frame_without_registering_a_prefix() {
    let server = batch_server();
    let hub = InFlight::default();
    let guard = admit(&server, &tool(1), &hub).unwrap().unwrap();
    for msg in [
        tool(1),
        json!([tool(2), tool(1)]),
        json!([tool(2), tool(2)]),
        json!({"jsonrpc":"2.0","method":"ping","id":1}),
    ] {
        let err = admit(&server, &msg, &hub).err().unwrap();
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
    assert!(admit(&server, &tool(1), &hub).unwrap().is_some());
}

#[test]
fn saturated_batches_keep_ids_and_bad_params_are_answered_on_the_reader() {
    let mut server = batch_server();
    let hub = InFlight::default();
    let _guards: Vec<_> = (0..MAX_IN_FLIGHT)
        .map(|id| admit(&server, &tool(id), &hub).unwrap().unwrap())
        .collect();
    let batch = json!([tool(42), {"jsonrpc":"2.0","method":"notifications/initialized"},
                        {"jsonrpc":"2.0","method":"ping","id":"next"}]);
    let bad = json!({"jsonrpc":"2.0","method":"tools/call","id":43,"params":[]});
    let input = format!("{batch}\n{bad}\n[{bad}]\n");
    let mut output = Vec::new();
    serve_with_hub(&mut server, input.as_bytes(), &mut output, &hub).unwrap();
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
        .map(|id| admit(&server, &tool(id), &hub).unwrap().unwrap())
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
    let response = admit(&server, &batch, &hub).err().unwrap();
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
fn cancellation_while_queued_for_stdout_suppresses_single_and_batch_replies() {
    let mut server = batch_server();
    let hub = InFlight::default();
    let cancel =
        json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}});
    for msg in [tool(1), json!([tool(1)]), json!([tool(1), tool(2)])] {
        let has_sibling = msg.get(1).is_some();
        let (tx, queued) = std::sync::mpsc::channel();
        let out = SharedWriter {
            inner: Mutex::new(Vec::new()),
            hub: &hub,
            before_lock: Some(tx),
        };
        thread::scope(|scope| {
            // Let the real worker finish encoding, but keep publication queued.
            let lock = out.inner.lock().unwrap();
            dispatch_frame(&mut server, msg, &out, scope).unwrap();
            queued
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            assert!(admit(&server, &cancel, &hub).unwrap().is_none());
            let duplicate = admit(&server, &tool(1), &hub).err().unwrap();
            assert_eq!(duplicate["error"]["code"], -32600);
            drop(lock);
        });
        assert!(hub.take_error().is_none());
        assert_eq!(hub.active().workers, 0);
        assert!(hub.active().flags.is_empty());
        assert!(admit(&server, &tool(1), &hub).unwrap().is_some());
        let bytes = out.inner.into_inner().unwrap();
        if !has_sibling {
            assert!(bytes.is_empty());
        } else {
            let result: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(result.as_array().unwrap().len(), 1);
            assert_eq!(result[0]["id"], 2);
        }
    }
}

#[test]
fn a_response_line_never_exceeds_the_limit_after_escaping() {
    // 6 MiB of backslashes: 12 MiB as the result text, 24 MiB once that text is escaped
    // again inside its response.
    let text = "\\".repeat(6 * 1024 * 1024);
    let inner = serde_json::to_string_pretty(&json!({"text":text})).expect("the text fits");
    assert!(inner.len() <= crate::MAX_TOOL_RESULT_BYTES);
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
