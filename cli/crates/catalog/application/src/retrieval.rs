//! Task pack, file review and diff review share one retrieval algorithm.
use crate::graph::Graph;
use catalog_domain::{
    facts::{ARBITER, EdgeProvenance::*, GraphNode, Kind, Relation},
    ranking::{Matches, Rank, Requirement, TaskRequirements},
    sections::{self, NodeBm25, SectionIndex},
};
use shared_kernel_domain::error::Result;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
};

pub struct Retrieval<'a, G: Graph> {
    pub graph: &'a G,
    pub sections: &'a SectionIndex<G::Id>,
}

/// Only a task pack needs the required rules. File and diff reviews use the
/// same search without changing their relevance order.
pub struct Ranked<'a, Id> {
    pub mandatory: Vec<(&'a GraphNode, Rank, Requirement)>,
    pub matches: Matches<'a>,
    pub sections: HashMap<Id, NodeBm25>,
}

impl<'a, G: Graph> Retrieval<'a, G> {
    fn rank_document(
        &self,
        i: G::Id,
        rank: Rank,
        ranks: &mut [Option<Rank>],
        queue: &mut VecDeque<G::Id>,
    ) {
        let node = self.graph.node(i);
        if node.kind == Kind::Contract {
            let dest = &mut ranks[self.graph.slot(i)];
            let priority = |r: &Rank| (r.provenance, Reverse(r.score), r.hop);
            if dest
                .as_ref()
                .is_none_or(|old| priority(&rank) < priority(old))
            {
                *dest = Some(rank);
            }
            return;
        }
        let peer = match node.kind {
            Kind::Rule => Some(Kind::Template),
            Kind::Template => Some(Kind::Rule),
            _ => None,
        }
        .filter(|_| node.path.starts_with("product/overrides/"))
        .and_then(|kind| self.graph.find(kind, &node.target, &node.path));
        let priority = |r: &Rank| (r.hop, Reverse(r.score), r.provenance);
        for j in std::iter::once(i).chain(peer) {
            let dest = &mut ranks[self.graph.slot(j)];
            if dest.is_none() {
                queue.push_back(j);
            }
            if dest
                .as_ref()
                .is_none_or(|old| priority(&rank) < priority(old))
            {
                *dest = Some(rank.clone());
            }
        }
    }

    fn traverse(
        &self,
        seeds: Vec<(G::Id, Rank)>,
        terms: &[String],
        allowed: impl Fn(G::Id) -> bool,
    ) -> Result<Vec<Option<Rank>>> {
        let mut ranks = vec![None; self.graph.nodes().len()];
        let mut queue = VecDeque::new();
        for (i, rank) in seeds {
            self.rank_document(i, rank, &mut ranks, &mut queue);
        }
        for depth in 0..2 {
            self.graph.check_cancelled()?;
            for _ in 0..queue.len() {
                let i = queue.pop_front().unwrap();
                let parent = ranks[self.graph.slot(i)].as_ref().unwrap().clone();
                let parent_label = if self.graph.node(i).id.is_empty() {
                    self.graph.node(i).target.clone()
                } else {
                    self.graph.node(i).id.clone()
                };
                for (j, edge) in self.graph.edges(i, true) {
                    if edge.provenance == Unresolved
                        || matches!(edge.relation, Relation::OwnsPath { .. })
                        || !allowed(j)
                    {
                        continue;
                    }
                    let child = self.graph.node(j);
                    let mut score = parent.score.saturating_sub(3);
                    if child.kind == Kind::Contract {
                        let matched = terms.iter().filter(|s| child.search.contains(*s)).count();
                        if edge.provenance == Inferred
                            && self.graph.node(i).target == ARBITER
                            && matched == 0
                        {
                            score = 0;
                        } else {
                            score += matched * 20;
                        }
                    }
                    let mut dep_path = parent.dep_path.clone();
                    let child_label = if child.id.is_empty() {
                        child.path.clone()
                    } else {
                        child.id.clone()
                    };
                    dep_path.push(format!(
                        "{parent_label} -{}-> {child_label}",
                        edge.relation.label()
                    ));
                    let mut why = parent.why.clone();
                    why.push(format!("graph:{}:hop{}", edge.relation.label(), depth + 1));
                    let rank = Rank {
                        score,
                        hop: depth + 1,
                        provenance: edge.provenance,
                        why,
                        dep_path,
                    };
                    self.rank_document(j, rank, &mut ranks, &mut queue);
                }
            }
        }
        Ok(ranks)
    }

    /// Preserve required rules even when a keyword match suppresses the target fallback.
    pub fn rank<'t>(
        &self,
        targets: &BTreeSet<&str>,
        selected_nodes: &BTreeSet<G::Id>,
        terms_for: impl Fn(&str) -> &'t [String],
        category: Option<impl Fn(G::Id) -> bool>,
        allowed: impl Fn(G::Id) -> bool,
        requirements: Option<&TaskRequirements<'_>>,
    ) -> Result<Ranked<'a, G::Id>> {
        let matches_category = |id| category.as_ref().is_none_or(|matches| matches(id));
        // Precompute BM25 section scores across all eligible rules.
        let mut all_query_terms: Vec<String> = Vec::new();
        for &t in targets {
            for term in terms_for(t) {
                for tok in sections::tokenize(term) {
                    if !all_query_terms.contains(&tok) {
                        all_query_terms.push(tok);
                    }
                }
            }
        }
        let bm25_map = self.sections.score_nodes(&all_query_terms, &allowed);
        let has_concrete_target = targets.iter().any(|&t| t != ARBITER);

        let mut seeds = Vec::new();
        let mut fallback = BTreeMap::<_, Vec<G::Id>>::new();
        for i in self.graph.nodes() {
            if self.graph.slot(i) % 128 == 0 {
                self.graph.check_cancelled()?;
            }
            if !allowed(i) {
                continue;
            }
            let node = self.graph.node(i);
            if node.kind == Kind::Target {
                seeds.push((
                    i,
                    Rank {
                        score: 10,
                        hop: 0,
                        provenance: Declared,
                        why: vec!["target:active".into()],
                        dep_path: vec![format!("target:{}", node.target)],
                    },
                ));
                continue;
            }
            if node.kind == Kind::Contract
                || node.kind == Kind::FolderStructure && !selected_nodes.contains(&i)
                || matches!(node.kind, Kind::Rule | Kind::ChecklistRow) && !matches_category(i)
            {
                continue;
            }
            const ID_MATCH: usize = 40;
            let terms = terms_for(&node.target);
            let selected = selected_nodes.contains(&i);
            let mut score = 0usize;
            let mut why = Vec::new();
            let mut dep_path = Vec::new();

            if selected {
                score += ID_MATCH * 2;
                why.push("path:selected".into());
                dep_path.push(format!("selected:{}", node.path));
            }
            let suffix = node.id.strip_suffix('s').unwrap_or(&node.id);
            let id_lc = node.id.to_ascii_lowercase();
            let id_parts: Vec<&str> = id_lc.split(['-', '_']).filter(|s| s.len() > 2).collect();
            let layer_lc = node.layer.to_ascii_lowercase();
            let mut id_part_hits = 0usize;
            for term in terms {
                if id_lc == *term
                    || id_lc.replace('-', "_") == *term
                    || (id_lc.len() > 4 && id_lc.strip_suffix('s') == Some(term.as_str()))
                {
                    score += 160;
                    why.push(format!("exact_id:{term}"));
                } else if id_parts
                    .iter()
                    .any(|p| p == term || p.strip_suffix('s') == Some(term.as_str()))
                {
                    id_part_hits += 1;
                    score += 38;
                    why.push(format!("id_token:{term}"));
                } else if suffix.len() >= 5 && term.ends_with(suffix) {
                    score += ID_MATCH;
                    why.push(format!("id_suffix:{term}"));
                } else if !layer_lc.is_empty() && layer_lc == *term {
                    score += 36;
                    why.push(format!("layer:{term}"));
                } else if node.search.contains(term) {
                    let pts = if (term.len() >= 3
                        && (node.category.contains(term) || id_lc.contains(term)))
                        || node.category == *term
                    {
                        26
                    } else if term.len() >= 3 && node.path.contains(term) {
                        18
                    } else {
                        5
                    };
                    score += pts;
                    why.push(format!("term:{term}"));
                }
            }
            if id_part_hits >= 2 {
                score += 40;
                why.push("id_multi_token".into());
            }
            if let Some(bm) = bm25_map.get(&i)
                && (score > 0 || (bm.matched_terms >= 2 && bm.score >= 3.5))
            {
                let bm_pts = ((bm.score * 6.0).round() as usize).clamp(1, 60);
                score += bm_pts;
                why.push(format!("bm25:{:.2}", bm.score));
            }
            if node.kind == Kind::Rule {
                fallback.entry(node.target.as_str()).or_default().push(i);
                if category.is_some() {
                    score += 8;
                }
                // Target-scoped rules get a slight specificity preference over generic cross-target
                // background rules when both match, while authority stays in `precedence`.
                if has_concrete_target && node.target != ARBITER && score > 0 {
                    score += 12;
                    why.push("scope:target_specific".into());
                }
            }
            if score > 0 {
                if dep_path.is_empty() {
                    dep_path.push(format!("rule:{}:{}", node.target, node.id));
                }
                seeds.push((
                    i,
                    Rank {
                        score,
                        hop: 0,
                        provenance: if selected { Derived } else { Inferred },
                        why,
                        dep_path,
                    },
                ));
            }
        }
        for (t, indices) in fallback {
            if !seeds.iter().any(|(i, _)| {
                self.graph.node(*i).kind == Kind::Rule && self.graph.node(*i).target == t
            }) {
                for i in indices {
                    seeds.push((
                        i,
                        Rank {
                            score: 4,
                            hop: 0,
                            provenance: Derived,
                            why: vec!["fallback:target_member".into()],
                            dep_path: vec![format!("target:{t}")],
                        },
                    ));
                }
            }
        }
        seeds.sort_by_key(|(i, r)| (Reverse(r.score), self.graph.slot(*i)));
        let ranks = self.traverse(seeds, terms_for(ARBITER), &allowed)?;
        let mut lists: [Vec<_>; 4] = Default::default();
        let mut mandatory = Vec::new();
        for (i, rank) in self.graph.nodes().zip(ranks) {
            if self.graph.slot(i) % 128 == 0 {
                self.graph.check_cancelled()?;
            }
            let n = self.graph.node(i);
            if rank.is_none() && (requirements.is_none() || n.kind != Kind::Rule) {
                continue;
            }
            let list = match n.kind {
                Kind::Target => continue,
                Kind::Rule if allowed(i) && matches_category(i) => {
                    // Only add missing requirements after traversal. They must
                    // never seed neighbours or inflate relevance scores.
                    if let Some(reason) = requirements.and_then(|task| task.reason(n)) {
                        let rank = rank.unwrap_or_else(|| Rank {
                            score: 0,
                            hop: 0,
                            provenance: Derived,
                            why: Vec::new(),
                            dep_path: vec![format!("rule:{}:{}", n.target, n.id)],
                        });
                        mandatory.push((n, rank, reason));
                        continue;
                    }
                    0
                }
                Kind::Template => 1,
                Kind::ChecklistRow if matches_category(i) => 2,
                Kind::Contract => 3,
                _ => continue,
            };
            if let Some(rank) = rank {
                lists[list].push((n, rank));
            }
        }
        mandatory.sort_by_key(|(n, r, reason)| {
            (
                *reason,
                Reverse(r.score),
                n.target != ARBITER,
                &n.target,
                &n.path,
            )
        });
        if lists[3].iter().any(|(_, rank)| rank.score > 0) {
            lists[3].retain(|(_, rank)| rank.score > 0 || rank.provenance == Declared);
        }
        // S-73: Separate authority (`precedence`) from search order for rules/compliance!
        // A directly selected document or governing checklist rule outranks
        // incidental keyword matches in a path such as "compliance".
        lists[0].sort_by_cached_key(|(n, r)| {
            (
                !self
                    .graph
                    .document(&n.path)
                    .is_some_and(|node| selected_nodes.contains(&node)),
                Reverse(r.score),
                r.hop,
                n.target != ARBITER,
                &n.target,
                &n.path,
            )
        });
        // Direct hop-0 template path matches rank ahead of transitive hop-1 templates.
        lists[1].sort_by_key(|(n, r)| {
            (
                r.hop,
                Reverse(r.score),
                n.target != ARBITER,
                &n.target,
                &n.path,
            )
        });
        lists[2].sort_by_key(|(n, r)| {
            (
                Reverse(r.score),
                r.hop,
                n.target != ARBITER,
                &n.target,
                &n.path,
            )
        });
        // Keep contracts deterministically ordered by score then canonical path.
        lists[3].sort_by_key(|(n, r)| (n.target != ARBITER, Reverse(r.score), &n.target, &n.path));
        Ok(Ranked {
            mandatory,
            matches: lists,
            sections: bm25_map,
        })
    }
}
