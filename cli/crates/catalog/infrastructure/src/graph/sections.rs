//! RFC-6901 section indexing, BM25 lexical scoring, and on-demand fold/expand (S-73).
use super::*;
use catalog_domain::sections::escape_pointer_segment;
use shared_serialization_infrastructure::serde_json::json;
use shared_serialization_infrastructure::toml;
pub(super) type SectionIndex = catalog_domain::sections::SectionIndex<NodeIndex>;

/// Index top-level tables and arrays-of-tables from a parsed TOML rule document.
pub(super) fn index_rule(
    index: &mut SectionIndex,
    node: NodeIndex,
    target: &str,
    path: &str,
    rule_id: &str,
    doc: &toml::Value,
) {
    let Some(root) = doc.as_table() else {
        return;
    };
    let rel = rel_below(rel_below(path, "product/overrides"), target);
    let mut prefix = Vec::new();
    walk_table(
        index,
        node,
        target,
        path,
        rel,
        rule_id,
        root,
        &mut prefix,
        0,
    );
}

#[allow(clippy::too_many_arguments)]
fn walk_table(
    index: &mut SectionIndex,
    node: NodeIndex,
    target: &str,
    path: &str,
    rel: &str,
    rule_id: &str,
    table: &toml::map::Map<String, toml::Value>,
    prefix: &mut Vec<String>,
    depth: usize,
) {
    for (k, v) in table {
        if k == "metadata" || k == "cross_cutting" {
            continue;
        }
        match v {
            toml::Value::Table(sub) => {
                prefix.push(k.clone());
                let has_scalar = sub.values().any(|child| !child.is_table());
                if has_scalar || depth >= 1 {
                    push_section(index, node, target, path, rel, rule_id, prefix, v);
                }
                if depth < 2 {
                    walk_table(
                        index,
                        node,
                        target,
                        path,
                        rel,
                        rule_id,
                        sub,
                        prefix,
                        depth + 1,
                    );
                }
                prefix.pop();
            }
            toml::Value::Array(items) if items.iter().all(toml::Value::is_table) => {
                for (idx, item) in items.iter().enumerate() {
                    prefix.push(k.clone());
                    prefix.push(idx.to_string());
                    push_section(index, node, target, path, rel, rule_id, prefix, item);
                    prefix.pop();
                    prefix.pop();
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_section(
    index: &mut SectionIndex,
    node: NodeIndex,
    target: &str,
    path: &str,
    rel: &str,
    rule_id: &str,
    segments: &[String],
    val: &toml::Value,
) {
    let pointer = segments
        .iter()
        .map(|s| escape_pointer_segment(s))
        .collect::<Vec<_>>()
        .join("/");
    let section_id = format!("{target}:{rel}#/{pointer}");
    let table_path = segments.join(".");
    let label = val.as_table().and_then(|t| {
        ["seam", "id", "code", "name", "rule"]
            .into_iter()
            .find_map(|k| t.get(k).and_then(toml::Value::as_str))
            .map(|s| compact_snippet(s, 64))
    });
    let full_text = toml::to_string_pretty(val).unwrap_or_else(|_| val.to_string());
    let snippet_raw = extract_snippet_text(val, &full_text);
    let snippet = compact_snippet(&snippet_raw, 160);
    index.insert(
        section_id, node, rule_id, target, path, table_path, label, snippet, full_text,
    );
}

fn extract_snippet_text(val: &toml::Value, fallback: &str) -> String {
    if let Some(table) = val.as_table() {
        for key in [
            "statement",
            "description",
            "rule",
            "name",
            "allowed",
            "checklist",
            "check",
        ] {
            if let Some(s) = table.get(key).and_then(toml::Value::as_str)
                && !s.trim().is_empty()
            {
                return s.to_owned();
            }
        }
    }
    fallback.to_owned()
}

fn compact_snippet(text: &str, max_len: usize) -> String {
    let mut s = text
        .split_whitespace()
        .take(32)
        .collect::<Vec<_>>()
        .join(" ");
    if s.len() > max_len {
        let cut = max_len.saturating_sub(4);
        let end = (0..=cut)
            .rev()
            .find(|&i| s.is_char_boundary(i))
            .unwrap_or(0);
        s.truncate(end);
        s.push('…');
    }
    s
}

impl ArchGraph {
    /// Expand specific folded section IDs (`<target>:<rel_path>#/<seg>...`) on demand.
    pub(crate) fn expand_sections(&self, ids: &[String], max_bytes: usize) -> Result<String> {
        if !(MIN_BYTES..=MAX_BYTES).contains(&max_bytes) {
            return Err(HachiError::InvalidArgument(format!(
                "max_bytes must be in {MIN_BYTES}..={MAX_BYTES}"
            )));
        }
        let mut out = Output::new(
            json!({
                "snapshot_id": self.snapshot_id,
                "repo_dir": self.repo_dir,
                "sections": [],
                "missing_ids": [],
                "warnings": [],
                "budget": {
                    "max_bytes": max_bytes,
                    "used_bytes": max_bytes,
                    "estimated_tokens": max_bytes.div_ceil(4),
                    "token_estimator": "utf8_bytes_div_4_ceil",
                    "truncated": false
                }
            }),
            max_bytes,
        );
        let mut seen = BTreeSet::new();
        for id in ids {
            check_cancelled()?;
            if !seen.insert(id.as_str()) {
                continue;
            }
            if let Some(sec) = self.sections.get(id) {
                let item = json!({
                    "section_id": sec.section_id,
                    "rule_id": sec.rule_id,
                    "target": sec.target,
                    "path": sec.path,
                    "table_path": sec.table_path,
                    "label": sec.label,
                    "precedence": usize::from(sec.target != ARBITER),
                    "approx_tokens": sec.approx_tokens,
                    "content": sec.full_text,
                });
                out.push("sections", item);
            } else {
                out.push("missing_ids", json!(id));
            }
        }
        Ok(out.finish())
    }
}
