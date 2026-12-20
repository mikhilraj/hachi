use super::*;
#[cfg(test)]
use mcp_infrastructure::encoding::encode_response;
use mcp_infrastructure::encoding::{encode_within, serialized_len};

const PREFIX: &str = "hachi://snapshot/";
const JSON: &str = "application/json";
const RESOURCE_NOT_FOUND: i64 = -32002;

pub(super) fn templates() -> Value {
    json!({"resourceTemplates": [
        {"uriTemplate":"hachi://snapshot/{snapshot_id}/summary","name":"Graph summary","mimeType":JSON},
        {"uriTemplate":"hachi://snapshot/{snapshot_id}/target/{target}","name":"Active target","mimeType":JSON},
        {"uriTemplate":"hachi://snapshot/{snapshot_id}/contract/{contract}","name":"Product contract","mimeType":JSON}
    ]})
}

fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~".contains(&b)
}

fn encode_segment(name: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in name.bytes() {
        if unreserved(byte) {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

// Split before decoding, and never reinterpret a decoded byte as a delimiter.
fn decode_segment(raw: &str) -> Option<String> {
    let mut bytes = raw.bytes();
    let mut decoded = Vec::with_capacity(raw.len());
    while let Some(b) = bytes.next() {
        let byte = match b {
            b'%' => {
                let hi = char::from(bytes.next()?).to_digit(16)?;
                let lo = char::from(bytes.next()?).to_digit(16)?;
                (hi * 16 + lo) as u8
            }
            b if unreserved(b) || b"!$&'()*+,;=:@".contains(&b) => b,
            _ => return None,
        };
        decoded.push(byte);
    }
    let name = String::from_utf8(decoded).ok()?;
    if name.contains(char::is_control) || crate::dir::component_problem(&name).is_some() {
        return None;
    }
    Some(name)
}

enum Resource {
    Summary,
    Target(String),
    Contract(String),
}

fn parse(uri: &str) -> Option<(String, Resource)> {
    let mut parts = uri.strip_prefix(PREFIX)?.split('/');
    let snapshot = decode_segment(parts.next()?)?;
    let resource = match decode_segment(parts.next()?)?.as_str() {
        "summary" => Resource::Summary,
        "target" => Resource::Target(decode_segment(parts.next()?)?),
        "contract" => Resource::Contract(decode_segment(parts.next()?)?),
        _ => return None,
    };
    parts.next().is_none().then_some((snapshot, resource))
}

// A URI cursor keeps the next page stable when a new snapshot sorts before
// the current position. An evicted cursor requires a fresh listing.
fn resource_page(
    id: Value,
    cursor: Option<&Value>,
    entries: impl Iterator<Item = (String, String)>,
    mut room: usize,
) -> Value {
    let mut entries = entries;
    if let Some(cursor) = cursor {
        let Some(uri) = cursor.as_str() else {
            return jsonrpc_error(id, -32602, "invalid resource cursor");
        };
        if !entries.any(|(key, _)| key == uri) {
            return jsonrpc_error(id, -32602, "unknown resource cursor");
        }
    }
    let mut resources: Vec<Value> = Vec::new();
    let mut result = json!({});
    for (uri, name) in entries {
        let item = json!({"uri":uri,"name":name,"mimeType":JSON});
        let size = serialized_len(&item) + 1;
        if size > room {
            let Some(last) = resources.last() else {
                return jsonrpc_error(id, -32603, "resource entry exceeds the page size limit");
            };
            result["nextCursor"] = last["uri"].clone();
            break;
        }
        room -= size;
        resources.push(item);
    }
    result["resources"] = Value::Array(resources);
    jsonrpc_ok(id, result)
}

impl McpServer {
    pub(super) fn list_resources(&self, id: Value, params: &Map<String, Value>) -> Value {
        let mut snapshots = self.graphs.snapshots();
        snapshots.sort_unstable_by(|a, b| a.snapshot_id.cmp(&b.snapshot_id));
        let entries = snapshots.into_iter().flat_map(|graph| {
            let prefix = format!("{PREFIX}{}/", graph.snapshot_id);
            let mut entries = vec![(format!("{prefix}summary"), "Graph summary".to_owned())];
            for target in graph.active_targets() {
                entries.push((
                    format!("{prefix}target/{}", encode_segment(target)),
                    format!("Target {target}"),
                ));
            }
            for name in graph.contract_names() {
                entries.push((
                    format!("{prefix}contract/{}", encode_segment(name)),
                    format!("Contract {name}"),
                ));
            }
            entries.sort_unstable();
            entries
        });
        // Leave space for the request ID, cursor and envelope. The shared
        // response encoder also enforces the remaining room in a batch.
        resource_page(id, params.get("cursor"), entries, MAX_RESPONSE_BYTES / 2)
    }

    pub(super) fn read_resource(&self, id: Value, params: &Map<String, Value>) -> Value {
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return jsonrpc_error(id, -32602, "resources/read requires string 'uri'");
        };
        let Some((snapshot, resource)) = parse(uri) else {
            return jsonrpc_error(id, -32602, "invalid snapshot resource URI");
        };
        let value = self
            .graphs
            .resource_snapshot(&snapshot)
            .and_then(|g| match resource {
                Resource::Summary => Some(g.summary()),
                Resource::Target(target) => g.target_resource(&target),
                Resource::Contract(name) => g.contract_resource(&name),
            });
        let Some(value) = value else {
            return jsonrpc_error(id, RESOURCE_NOT_FOUND, "snapshot resource not found");
        };
        let Some(bytes) = encode_within(&value, MAX_TOOL_RESULT_BYTES) else {
            return jsonrpc_error(
                id,
                -32603,
                "snapshot resource exceeds the result size limit",
            );
        };
        let text = String::from_utf8(bytes).expect("serialized JSON is UTF-8");
        jsonrpc_ok(
            id,
            json!({"contents":[{"uri":uri,"mimeType":JSON,"text":text}]}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared_serialization_infrastructure::serde_json;

    #[test]
    fn segments_round_trip_without_decoding_twice() {
        for name in ["_cross_target", "a+b", "café ?#%", "%2e%2e", "雪"] {
            assert_eq!(decode_segment(&encode_segment(name)).as_deref(), Some(name));
        }
        assert!(matches!(parse("hachi://snapshot/%61/%74arget/a%20b"),
            Some((s, Resource::Target(t))) if s == "a" && t == "a b"));
        for bad in [
            "",
            ".",
            "..",
            "%2E.",
            ".%2e",
            "a%2fb",
            "%5C",
            "%00",
            "%0A",
            "a b",
            "a?b",
            "a#b",
            "%",
            "%f",
            "%gg",
            "%ff",
            "%c0%af",
            "%ed%a0%80",
        ] {
            assert!(parse(&format!("{PREFIX}{bad}/summary")).is_none(), "{bad}");
            assert!(
                parse(&format!("{PREFIX}id/target/{bad}")).is_none(),
                "{bad}"
            );
            assert!(
                parse(&format!("{PREFIX}id/contract/{bad}")).is_none(),
                "{bad}"
            );
        }
    }

    #[test]
    fn resource_pages_resume_after_the_last_uri_and_reject_stale_cursors() {
        let entries = |names: &str| {
            names
                .chars()
                .map(|c| (format!("{PREFIX}{c}/summary"), "Graph summary".to_owned()))
                .collect::<Vec<_>>()
                .into_iter()
        };
        let first = resource_page(json!(1), None, entries("bcd"), 100);
        let cursor = &first["result"]["nextCursor"];
        assert_eq!(cursor, "hachi://snapshot/b/summary");
        assert_eq!(first["result"]["resources"][0]["uri"], *cursor);
        let next = resource_page(json!(2), Some(cursor), entries("abcd"), 200);
        let page = next["result"]["resources"].as_array().unwrap();
        assert_eq!(page.len(), 2);
        assert_eq!(page[0]["uri"], "hachi://snapshot/c/summary");
        assert_eq!(page[1]["uri"], "hachi://snapshot/d/summary");
        assert!(next["result"].get("nextCursor").is_none());
        for bad in [cursor, &Value::Null, &json!(42)] {
            let response = resource_page(json!(3), Some(bad), entries("acd"), 200);
            assert_eq!(response["error"]["code"], -32602);
        }
    }

    #[test]
    fn wire_limit_replaces_large_resources_and_structured_results() {
        let server = McpServer {
            protocol_version: Some(DEFAULT_PROTOCOL_VERSION),
            ..McpServer::new(true)
        };
        let text = json!({"rules":["\\".repeat(256)]}).to_string();
        let tool = server
            .tool_response(json!(1), "hachi_task_pack", Ok(ToolBody::ok(text.clone())))
            .unwrap();
        let resource = jsonrpc_ok(
            json!(2),
            json!({"contents":[{"uri":"hachi://snapshot/a/summary","mimeType":JSON,"text":text}]}),
        );
        let limited = |response: &Value, room| {
            let bytes = encode_response(response, room);
            assert!(bytes.len() <= room);
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };
        let mut plain = tool.clone();
        plain["result"]
            .as_object_mut()
            .unwrap()
            .remove("structuredContent");
        let replaced = limited(&tool, serialized_len(&plain));
        assert_eq!(replaced["result"]["isError"], true);
        assert!(replaced["result"].get("structuredContent").is_none());
        assert_eq!(limited(&resource, 512)["error"]["code"], -32603);
    }
}
