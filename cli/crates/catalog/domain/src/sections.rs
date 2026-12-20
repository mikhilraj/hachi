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
}

#[derive(Default, Debug)]
pub struct SectionIndex<N> {
    sections: Vec<IndexedSection<N>>,
    by_id: BTreeMap<String, usize>,
    by_node: HashMap<N, Vec<usize>>,
    postings: HashMap<String, Vec<(usize, u32)>>,
    finalized_len: usize,
    avgdl: f64,
}

#[derive(Clone, Debug)]
pub struct NodeBm25 {
    pub score: f64,
    pub matched_terms: usize,
    pub top_sections: Vec<(usize, f64)>,
}

impl<N: Copy + Eq + Hash> SectionIndex<N> {
    /// Postings and section IDs depend on this insertion order.
    pub fn entries(&self) -> &[IndexedSection<N>] {
        &self.sections
    }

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

        let idx = self.sections.len();
        let terms = tokenize(&format!("{rule_id} {table_path} {full_text}"));
        let doc_len = terms.len();
        for term in terms {
            // Each section is inserted once, so only the last posting can match.
            let list = self.postings.entry(term).or_default();
            if let Some((last, freq)) = list.last_mut()
                && *last == idx
            {
                *freq += 1;
            } else {
                list.push((idx, 1));
            }
        }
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
        });
        self.by_id.insert(section_id, idx);
        self.by_node.entry(node).or_default().push(idx);
    }
    /// Finalize corpus document-frequency statistics once compilation completes.
    pub fn finalize(&mut self) {
        self.finalized_len = self.sections.len();
        let total_len: usize = self.sections.iter().map(|sec| sec.doc_len).sum();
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

        let mut scores = vec![(0.0, 0usize); self.sections.len()];
        // Accumulate in query order, including repeated terms, to preserve rounding.
        for term in query_terms {
            let Some(list) = self.postings.get(term) else {
                continue;
            };
            // Inserts after finalize are searchable but do not yet count toward IDF.
            let df = list.partition_point(|&(idx, _)| idx < self.finalized_len) as f64;
            let idf = ((n_docs - df + 0.5) / (df + 0.5) + 1.0).ln().max(0.05);
            for &(idx, freq) in list {
                let (score, matched_terms) = &mut scores[idx];
                *matched_terms += 1;
                let tf = f64::from(freq);
                let norm = 1.0 - B + B * (self.sections[idx].doc_len as f64 / self.avgdl);
                *score += idf * (tf * (K1 + 1.0)) / (tf + K1 * norm);
            }
        }

        for (sec_idx, (score, matched_terms)) in scores.into_iter().enumerate() {
            let sec = &self.sections[sec_idx];
            if !allowed(sec.node) {
                continue;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoring_keeps_query_multiplicity_ties_and_last_finalized_frequencies() {
        let mut index = SectionIndex::default();
        for i in 0..5 {
            index.insert(
                i.to_string(),
                i / 4,
                "",
                "",
                "",
                String::new(),
                None,
                String::new(),
                "needle thread needle".into(),
            );
            if i == 0 {
                index.finalize();
            }
        }
        let query = tokenize("needle thread needle");
        for df in [1.0_f64, 5.0] {
            let rows = index.score_nodes(&query, |node| node == 0);
            assert_eq!(rows.len(), 1);
            let row = &rows[&0];
            // Equal lengths give norm = 1. The excluded fifth section still counts for IDF.
            let idf = ((5.0 - df + 0.5) / (df + 0.5) + 1.0).ln();
            let needle = idf * 4.4 / 3.2;
            let score = needle + idf * 2.2 / 2.2 + needle;
            assert_eq!(row.matched_terms, 3);
            assert_eq!(row.score, score);
            assert_eq!(row.top_sections, [(0, score), (1, score), (2, score)]);
            index.finalize();
        }
    }
}
