//! Section indexing and BM25 scoring. Storage keys are supplied by the caller.
use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
/// Escape one JSON Pointer segment per RFC 6901 (`~` -> `~0`, `/` -> `~1`).
pub fn escape_pointer_segment(seg: &str) -> String {
    seg.replace('~', "~0").replace('/', "~1")
}

/// Tokenize text for section-level BM25 scoring.
pub fn tokenize(text: &str) -> Vec<String> {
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
pub struct IndexedSection<N> {
    pub section_id: String,
    pub node: N,
    pub rule_id: String,
    pub target: String,
    pub path: String,
    pub table_path: String,
    pub label: Option<String>,
    pub snippet: String,
    pub full_text: String,
    pub approx_tokens: usize,
    doc_len: usize,
    tf: HashMap<String, u32>,
}

#[derive(Default, Debug)]
pub struct SectionIndex<N> {
    pub sections: Vec<IndexedSection<N>>,
    by_id: BTreeMap<String, usize>,
    by_node: HashMap<N, Vec<usize>>,
    df: HashMap<String, u32>,
    avgdl: f64,
}

#[derive(Clone, Debug)]
pub struct NodeBm25 {
    pub score: f64,
    pub matched_terms: usize,
    pub top_sections: Vec<(usize, f64)>,
}

impl<N: Copy + Eq + Hash> SectionIndex<N> {
    #[allow(clippy::too_many_arguments)]
    pub fn insert(
        &mut self,
        section_id: String,
        node: N,
        rule_id: &str,
        target: &str,
        path: &str,
        table_path: String,
        label: Option<String>,
        snippet: String,
        full_text: String,
    ) {
        if self.by_id.contains_key(&section_id) {
            return;
        }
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
    pub fn finalize(&mut self) {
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
    pub fn score_nodes(
        &self,
        query_terms: &[String],
        allowed: impl Fn(N) -> bool,
    ) -> HashMap<N, NodeBm25> {
        const K1: f64 = 1.2;
        const B: f64 = 0.75;
        let n_docs = self.sections.len().max(1) as f64;
        let mut result: HashMap<N, NodeBm25> = HashMap::new();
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
    pub fn primary_section(&self, node: N) -> Option<&IndexedSection<N>> {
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

    pub fn get(&self, id: &str) -> Option<&IndexedSection<N>> {
        self.by_id.get(id).map(|&i| &self.sections[i])
    }
}
