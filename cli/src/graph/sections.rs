//! RFC-6901 section indexing, BM25 lexical scoring, and on-demand fold/expand (S-73).
use super::*;
use shared_serialization_infrastructure::serde_json::json;
use shared_serialization_infrastructure::toml;
use std::collections::HashMap;

/// Escape one JSON Pointer segment per RFC 6901 (`~` -> `~0`, `/` -> `~1`).
pub(super) fn escape_pointer_segment(seg: &str) -> String {
    seg.replace('~', "~0").replace('/', "~1")
}

/// Tokenize text for section-level BM25 scoring.
pub(super) fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() > 2)
        .map(|w| w.to_ascii_lowercase())
        .filter(|s| {
            !matches!(
                s.as_str(),
                "the"
                    | "for"
                    | "and"
                    | "add"
                    | "update"
                    | "new"
                    | "from"
                    | "with"
                    | "src"
                    | "toml"
                    | "that"
                    | "this"
                    | "are"
                    | "not"
                    | "only"
            )
        })
        .map(|mut s| {
            if s.len() > 4 && s.ends_with('s') {
                s.pop();
            }
            s
        })
        .collect()
}

#[derive(Clone, Debug)]
pub(super) struct IndexedSection {
    pub(super) section_id: String,
    pub(super) node: NodeIndex,
    pub(super) rule_id: String,
    pub(super) target: String,
    pub(super) path: String,
    pub(super) table_path: String,
    pub(super) label: Option<String>,
    pub(super) snippet: String,
    pub(super) full_text: String,
    pub(super) approx_tokens: usize,
    pub(super) doc_len: usize,
    pub(super) tf: HashMap<String, u32>,
}

#[derive(Default, Debug)]
pub(super) struct SectionIndex {
    pub(super) sections: Vec<IndexedSection>,
    pub(super) by_id: BTreeMap<String, usize>,
    pub(super) by_node: HashMap<NodeIndex, Vec<usize>>,
    pub(super) df: HashMap<String, u32>,
    pub(super) avgdl: f64,
}

#[derive(Clone, Debug)]
pub(super) struct NodeBm25 {
    pub(super) score: f64,
    pub(super) matched_terms: usize,
    pub(super) top_sections: Vec<(usize, f64)>,
}

impl SectionIndex {
    /// Index top-level tables and arrays-of-tables from a parsed TOML rule document.
    pub(super) fn index_rule(
        &mut self,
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
        self.walk_table(node, target, path, rel, rule_id, root, &mut prefix, 0);
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_table(
        &mut self,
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
                        self.push_section(node, target, path, rel, rule_id, prefix, v);
                    }
                    if depth < 2 {
                        self.walk_table(node, target, path, rel, rule_id, sub, prefix, depth + 1);
                    }
                    prefix.pop();
                }
                toml::Value::Array(items) if items.iter().all(toml::Value::is_table) => {
                    for (idx, item) in items.iter().enumerate() {
                        prefix.push(k.clone());
                        prefix.push(idx.to_string());
                        self.push_section(node, target, path, rel, rule_id, prefix, item);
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
        &mut self,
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
        if self.by_id.contains_key(&section_id) {
            return;
        }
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
        let approx_tokens = full_text.len().div_ceil(4);

        let mut tf: HashMap<String, u32> = HashMap::new();
        let mut doc_len = 0usize;
        for tok in tokenize(&format!("{rule_id} {table_path} {full_text}")) {
            *tf.entry(tok).or_insert(0) += 1;
            doc_len += 1;
        }
        let idx = self.sections.len();
        self.sections.push(IndexedSection {
            section_id: section_id.clone(),
            node,
            rule_id: rule_id.to_owned(),
            target: target.to_owned(),
            path: path.to_owned(),
            table_path,
            label,
            snippet,
            full_text,
            approx_tokens,
            doc_len,
            tf,
        });
        self.by_id.insert(section_id, idx);
        self.by_node.entry(node).or_default().push(idx);
    }

    /// Finalize corpus document-frequency statistics once compilation completes.
    pub(super) fn finalize(&mut self) {
        self.df.clear();
        let mut total_len = 0usize;
        for sec in &self.sections {
            total_len += sec.doc_len;
            for term in sec.tf.keys() {
                *self.df.entry(term.clone()).or_insert(0) += 1;
            }
        }
        self.avgdl = if self.sections.is_empty() {
            1.0
        } else {
            (total_len as f64 / self.sections.len() as f64).max(1.0)
        };
    }

    /// Score sections using BM25 (`k1 = 1.2, b = 0.75`) and aggregate top sections per node.
    pub(super) fn score_nodes(
        &self,
        query_terms: &[String],
        allowed: impl Fn(NodeIndex) -> bool,
    ) -> HashMap<NodeIndex, NodeBm25> {
        const K1: f64 = 1.2;
        const B: f64 = 0.75;
        let n_docs = self.sections.len().max(1) as f64;
        let mut result: HashMap<NodeIndex, NodeBm25> = HashMap::new();
        if query_terms.is_empty() {
            return result;
        }

        let idfs: Vec<(&str, f64)> = query_terms
            .iter()
            .map(|t| {
                let df = f64::from(self.df.get(t).copied().unwrap_or(0));
                let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln().max(0.05);
                (t.as_str(), idf)
            })
            .collect();

        for (sec_idx, sec) in self.sections.iter().enumerate() {
            if !allowed(sec.node) {
                continue;
            }
            let mut score = 0.0;
            let mut matched_terms = 0usize;
            for &(term, idf) in &idfs {
                if let Some(&freq) = sec.tf.get(term) {
                    matched_terms += 1;
                    let tf = f64::from(freq);
                    let norm = 1.0 - B + B * (sec.doc_len as f64 / self.avgdl);
                    score += idf * (tf * (K1 + 1.0)) / (tf + K1 * norm);
                }
            }
            if score > 0.0 {
                let entry = result.entry(sec.node).or_insert_with(|| NodeBm25 {
                    score: 0.0,
                    matched_terms: 0,
                    top_sections: Vec::new(),
                });
                if score > entry.score {
                    entry.score = score;
                }
                if matched_terms > entry.matched_terms {
                    entry.matched_terms = matched_terms;
                }
                entry.top_sections.push((sec_idx, score));
            }
        }
        for entry in result.values_mut() {
            entry
                .top_sections
                .sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            entry.top_sections.truncate(3);
        }
        result
    }

    /// Return the first section index for a rule node (used when a mandatory rule had no lexical hit).
    pub(super) fn primary_section(&self, node: NodeIndex) -> Option<&IndexedSection> {
        let list = self.by_node.get(&node)?;
        list.iter()
            .map(|&i| &self.sections[i])
            .find(|s| {
                matches!(
                    s.table_path.as_str(),
                    "rule" | "invariant" | "dependency_flow"
                )
            })
            .or_else(|| list.first().map(|&i| &self.sections[i]))
    }

    pub(super) fn get(&self, id: &str) -> Option<&IndexedSection> {
        self.by_id.get(id).map(|&i| &self.sections[i])
    }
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
