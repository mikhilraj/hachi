use shared_serialization_infrastructure::serde_json::{Value, json};
use shared_serialization_infrastructure::serialized_len;

/// Start with upper bounds for both counters. Each append charges the
/// encoded value (including JSON escapes) and its separating comma.
pub(super) struct Output {
    pub(super) value: Value,
    pub(super) remaining: usize,
}

impl Output {
    pub(super) fn response(mut value: Value, max: usize) -> Self {
        value["budget"] = json!({
            "max_bytes": max,
            "used_bytes": max,
            "estimated_tokens": max.div_ceil(4),
            "token_estimator": "utf8_bytes_div_4_ceil",
            "truncated": false
        });
        if value.get("warnings").is_none() {
            value["warnings"] = json!([]);
        }
        Self::new(value, max)
    }

    pub(super) fn new(mut value: Value, max: usize) -> Self {
        // User paths, refs and ownership labels can each exceed even the entire budget.
        // Drop the largest variable field first and keep the response shape intact.
        let mut used = serialized_len(&value);
        while used > max {
            let Some((field, _)) = [
                "/repo_dir",
                "/path",
                "/base_ref",
                "/ownership/targets",
                "/ownership/layer",
                "/authoritative_gates",
                "/snapshot_id",
            ]
            .into_iter()
            .filter_map(|p| {
                let len = serialized_len(value.pointer(p)?);
                (len > 5).then_some((p, len))
            })
            .max_by_key(|(_, len)| *len) else {
                break;
            };
            let item = value.pointer_mut(field).unwrap();
            *item = if item.is_array() {
                json!([])
            } else {
                json!("…")
            };
            value["budget"]["truncated"] = json!(true);
            used = serialized_len(&value);
        }
        Self {
            remaining: max.saturating_sub(used),
            value,
        }
    }
    pub(super) fn push(&mut self, name: &str, item: Value) -> bool {
        let array = self.value[name].as_array_mut().unwrap();
        let cost = serialized_len(&item) + usize::from(!array.is_empty());
        if cost <= self.remaining {
            self.remaining -= cost;
            array.push(item);
            true
        } else {
            self.value["budget"]["truncated"] = json!(true);
            false
        }
    }
    // Optional live evidence must not reserve space or change the historical
    // dependency truncation flag. Include the key and brackets on first use.
    pub(super) fn push_trace(&mut self, key: &str, item: Value) -> bool {
        let overhead = if self.value.get(key).is_some() {
            1
        } else {
            key.len() + 6
        };
        let Some(remaining) = self.remaining.checked_sub(serialized_len(&item) + overhead) else {
            return false;
        };
        self.remaining = remaining;
        self.value
            .as_object_mut()
            .unwrap()
            .entry(key)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(item);
        true
    }

    // Temporarily reclaim space for other sections, then restore as much
    // of this list as still fits. The deferred list is itself budget-bounded.
    pub(super) fn defer_tail(&mut self, name: &str, reserve: usize) -> Vec<Value> {
        let array = self.value[name].as_array_mut().unwrap();
        let mut tail = Vec::new();
        while self.remaining < reserve && array.len() > 1 {
            let item = array.pop().unwrap();
            self.remaining += serialized_len(&item) + 1;
            tail.push(item);
        }
        tail
    }

    pub(super) fn count_rules(&mut self) {
        self.value["budget"]["returned_rules"] =
            json!(self.value["rules"].as_array().unwrap().len());
    }
    pub(super) fn finish(self) -> String {
        finish_budget(self.value)
    }
}

pub fn finish_budget(mut value: Value) -> String {
    for _ in 0..16 {
        let text = value.to_string();
        let bytes = text.len();
        let est_tokens = bytes.div_ceil(4);
        let bytes_ok = value["budget"]["used_bytes"] == bytes;
        let tokens_ok = value["budget"].get("estimated_tokens").is_none()
            || value["budget"]["estimated_tokens"] == est_tokens;
        if bytes_ok && tokens_ok {
            return text;
        }
        value["budget"]["used_bytes"] = json!(bytes);
        if value["budget"].get("estimated_tokens").is_some() {
            value["budget"]["estimated_tokens"] = json!(est_tokens);
        }
    }
    value.to_string()
}

// Reserve guidance first. Reuse the graph writer's accounting for escaped
// paths, commas, rule counters and the final self-referential byte count.
pub fn with_guidance(mut value: Value, guidance: Value) -> String {
    let max = value["budget"]["max_bytes"].as_u64().unwrap() as usize;
    value["budget"]["used_bytes"] = json!(max);
    value["guidance"] = guidance;
    let object = value.as_object_mut().unwrap();
    let files = object.remove("traced_files");
    let symbols = object.remove("traced_symbols");
    let mut lists = Vec::new();
    for (name, item) in value.as_object_mut().unwrap() {
        if name != "recommended_gates"
            && let Some(list) = item.as_array_mut()
        {
            lists.push((name.clone(), std::mem::take(list)));
        }
    }
    // A start suggestion can repeat an arbitrarily long repository path or ref.
    // Reduce only its scope if necessary, before asking Output to fit graph fields.
    if value["guidance"]["next_step"]["tool"] == "hachi_workflow_start"
        && serialized_len(&value) > max
    {
        value["budget"]["truncated"] = json!(true);
        let args = &mut value["guidance"]["next_step"]["arguments"];
        *args =
            json!({"workflow":args["workflow"],"scope":"repository","repo_dir":args["repo_dir"]});
        if serialized_len(&value) > max {
            let next = &mut value["guidance"]["next_step"];
            next["arguments"]
                .as_object_mut()
                .unwrap()
                .remove("repo_dir");
            next["rationale"] = json!("Supply the original repo_dir to start.");
        }
    }
    // Task packs are ordered mandatory-first. Repack their rules ahead of
    // optional sections and retain the original coverage flag on optional loss.
    lists.sort_by_key(|(key, _)| match key.as_str() {
        "unresolved_mandatory" | "findings" | "targets" | "seeds" => 0,
        "rules" if value.get("mandatory_context_complete").is_some() => 1,
        _ => 2,
    });
    let mut out = Output::new(value, max);
    for (name, list) in lists {
        for item in list {
            if name == "rules"
                && item["mandatory"] == true
                && out.value.get("mandatory_context_complete").is_some()
            {
                let notice = json!({"rule_id": item["rule_id"], "target": item["target"]});
                if !out.push(&name, item) {
                    out.value["mandatory_context_complete"] = json!(false);
                    out.push("unresolved_mandatory", notice);
                }
            } else {
                out.push(&name, item);
            }
        }
    }
    if let Some(Value::Array(files)) = files {
        let mut retained = std::collections::BTreeSet::new();
        for file in files {
            let path = file["path"].as_str().unwrap().to_owned();
            if !out.push_trace("traced_files", file) {
                break;
            }
            retained.insert(path);
        }
        if let Some(Value::Array(symbols)) = symbols {
            for symbol in symbols {
                if retained.contains(symbol["path"].as_str().unwrap())
                    && !out.push_trace("traced_symbols", symbol)
                {
                    break;
                }
            }
        }
    }
    if out.value["budget"].get("returned_rules").is_some() {
        out.count_rules();
    }
    out.finish()
}
