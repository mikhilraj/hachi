use super::*;
use mcp_infrastructure::encoding::serialized_len;
use shared_serialization_infrastructure::serde_json;

fn batch_server() -> McpServer {
    McpServer {
        protocol_version: Some("2025-03-26"),
        ..McpServer::new(true)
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
    for text in [description, mcp_presentation::protocol::SERVER_INSTRUCTIONS] {
        assert!(text.contains("native Rust"));
        assert!(text.contains("Older pins") && text.contains("scripts"));
        assert!(text.contains("permissions"));
    }
    assert!(description.contains("timed_out only when true"));
    assert!(description.contains("plain text with isError: true"));
}

#[test]
fn blocks_install_reference_source_schema_matches_omission_preserves_locked_source() {
    let tools = tool_definitions(true);
    let install = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "hachi_blocks_install")
        .expect("hachi_blocks_install tool definition");
    let ref_source = &install["inputSchema"]["properties"]["reference_source"];
    assert_eq!(ref_source["type"], "string");
    assert_eq!(ref_source["enum"], json!(["git-rev", "version"]));
    assert!(
        ref_source.get("default").is_none(),
        "reference_source schema must not declare default='git-rev' because omitting preserves the locked source on reapply: {ref_source}"
    );
    let desc = ref_source["description"]
        .as_str()
        .expect("reference_source description");
    assert!(
        desc.contains("Omit to preserve the locked source on reapply")
            && desc.contains("fresh install")
            && desc.contains("select or migrate")
            && desc.contains("newly installed transitive reference dependencies"),
        "unexpected reference_source description: {desc}"
    );

    let coord = &install["inputSchema"]["properties"]["coordinate_upgrades"];
    assert_eq!(coord["type"], "boolean");
    assert_eq!(coord["default"], false);

    let plan_sha = &install["inputSchema"]["properties"]["plan_sha256"];
    assert_eq!(plan_sha["type"], "string");
    assert_eq!(plan_sha["minLength"], 1);

    let git_desc = install["inputSchema"]["properties"]["reference_git_url"]["description"]
        .as_str()
        .expect("reference_git_url description");
    assert!(
        git_desc.contains("strictly to the requested block"),
        "unexpected reference_git_url description: {git_desc}"
    );
    let feat_desc = install["inputSchema"]["properties"]["features"]["description"]
        .as_str()
        .expect("features description");
    assert!(
        feat_desc.contains("strictly on the requested block"),
        "unexpected features description: {feat_desc}"
    );

    let server = McpServer {
        protocol_version: Some("2025-11-25"),
        ..McpServer::new(true)
    };
    let listed = server.list_tools();
    let install_listed = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "hachi_blocks_install")
        .expect("listed hachi_blocks_install");
    let out_props = &install_listed["outputSchema"]["properties"];
    assert_eq!(out_props["plan_sha256"]["type"], "string");
    assert_eq!(out_props["coordinated_lock_keys"]["type"], "array");
    assert_eq!(out_props["read_preconditions"]["type"], "array");

    let allowed = mcp_presentation::tools::allowed_keys_for_tool("hachi_blocks_install")
        .expect("allowed keys for hachi_blocks_install");
    assert!(allowed.contains(&"coordinate_upgrades"));
    assert!(allowed.contains(&"plan_sha256"));
    assert!(allowed.contains(&"reference_source"));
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
    mcp_infrastructure::write_message(&mut batch_server(), &batch, &mut line)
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
fn decoded_and_streamed_sessions_agree_across_revisions() {
    for version in [
        "2024-11-05",
        "2025-03-26",
        "2025-06-18",
        "2025-11-25",
        "unknown",
    ] {
        let requests = [
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{
                "protocolVersion":version,"capabilities":{},"clientInfo":{"name":"test","version":"1"}
            }}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":4,"method":"prompts/get","params":{
                "name":"hachi_add_module","arguments":{"module":"loans","target":"rust-backend"}
            }}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{
                "name":"hachi_project_context","_meta":{"progressToken":false}
            }}),
            json!([{"jsonrpc":"2.0","id":6,"method":"ping"}]),
        ];
        let mut server = McpServer::new(true);
        let replies: Vec<_> = requests
            .iter()
            .filter_map(|msg| server.handle_message(msg))
            .collect();
        assert_eq!(replies.len(), 6);
        assert_eq!(replies[0]["error"]["code"], -32002);
        assert!(replies[2]["result"]["tools"].is_array());
        assert!(
            replies[3]["result"]["messages"][0]["content"]["text"]
                .as_str()
                .unwrap()
                .contains("loans")
        );
        assert_eq!(replies[4]["error"]["code"], -32602);
        assert_eq!(replies[5].is_array(), version == "2025-03-26");

        let mut input = Vec::new();
        for request in requests {
            writeln!(input, "{request}").unwrap();
        }
        let mut output = Vec::new();
        serve_io(input.as_slice(), &mut output, true).unwrap();
        let streamed = serde_json::Deserializer::from_slice(&output)
            .into_iter::<Value>()
            .collect::<serde_json::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(streamed, replies, "{version}");
    }
}
