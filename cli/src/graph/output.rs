use serde_json::{Value, json};

/// Start with upper bounds for both counters. Each append charges the
/// encoded value (including JSON escapes) and its separating comma.
pub(super) struct Output {
    pub(super) value: Value,
    pub(super) remaining: usize,
}

impl Output {
    pub(super) fn response(mut value: Value, max: usize) -> Self {
        value["budget"] = json!({"max_bytes": max, "used_bytes": max, "truncated": false});
        if value.get("warnings").is_none() {
            value["warnings"] = json!([]);
        }
        Self::new(value, max)
    }

    pub(super) fn new(mut value: Value, max: usize) -> Self {
        // User paths, refs and ownership labels can each exceed even the entire budget.
        // Drop the largest variable field first and keep the response shape intact.
        while value.to_string().len() > max {
            let field = [
                "/repo_dir",
                "/path",
                "/base_ref",
                "/ownership/targets",
                "/ownership/layer",
            ]
            .into_iter()
            .filter_map(|p| Some((p, value.pointer(p)?.to_string().len())))
            .max_by_key(|(_, len)| *len)
            .unwrap()
            .0;
            let item = value.pointer_mut(field).unwrap();
            *item = if item.is_array() {
                json!([])
            } else {
                json!("…")
            };
            value["budget"]["truncated"] = json!(true);
        }
        Self {
            remaining: max - value.to_string().len(),
            value,
        }
    }
    pub(super) fn push(&mut self, name: &str, item: Value) {
        let array = self.value[name].as_array_mut().unwrap();
        let cost = item.to_string().len() + usize::from(!array.is_empty());
        if cost <= self.remaining {
            self.remaining -= cost;
            array.push(item);
        } else {
            self.value["budget"]["truncated"] = json!(true);
        }
    }
    // Temporarily reclaim space for other sections, then restore as much
    // of this list as still fits. The deferred list is itself budget-bounded.
    pub(super) fn defer_tail(&mut self, name: &str, reserve: usize) -> Vec<Value> {
        let array = self.value[name].as_array_mut().unwrap();
        let mut tail = Vec::new();
        while self.remaining < reserve && array.len() > 1 {
            let item = array.pop().unwrap();
            self.remaining += item.to_string().len() + 1;
            tail.push(item);
        }
        tail
    }

    pub(super) fn count_rules(&mut self) {
        self.value["budget"]["returned_rules"] =
            json!(self.value["rules"].as_array().unwrap().len());
    }
    pub(super) fn finish(mut self) -> String {
        loop {
            let text = self.value.to_string();
            if self.value["budget"]["used_bytes"] == text.len() {
                return text;
            }
            self.value["budget"]["used_bytes"] = json!(text.len());
        }
    }
}
