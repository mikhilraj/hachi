use super::review::Selection;
use super::sections::{self, NodeBm25};
use super::*;
use shared_serialization_infrastructure::serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::HashMap;

#[derive(Clone)]
pub(super) struct Rank {
    pub(super) score: usize,
    hop: usize,
    pub(super) provenance: EdgeProvenance,
    pub(super) why: Vec<String>,
    pub(super) dep_path: Vec<String>,
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() > 2)
        .map(|word| word.to_lowercase())
        .filter(|s| {
            !matches!(
                s.as_str(),
                "the" | "for" | "and" | "add" | "update" | "new" | "from" | "with" | "src" | "toml"
            )
        })
        .map(|mut s| {
            if s.len() > 4 && s.ends_with('s') {
                s.pop();
            }
            s
        })
}

type Matches<'a> = [Vec<(&'a GraphNode, Rank)>; 4];

const AUTHORITATIVE_GATES: &[&str] = &[
    "hachi check",
    "hachi boundaries",
    "hachi module-files",
    "hachi audit",
    "hachi contracts verify --strict-pin",
];

const SAFETY_CRITICAL_RULES: &[&str] = &[
    "model-opacity",
    "security-privacy",
    "redaction",
    "cross-workspace-owners",
    "cross-repo-contracts",
];

#[derive(Default)]
pub(super) struct Terms<'a> {
    layers: BTreeSet<&'a str>,
    keywords: BTreeSet<String>,
}

impl<'a> Terms<'a> {
    const LIMIT: usize = 64;

    pub(super) fn add_review_file(
        &mut self,
        path: &str,
        layers: impl IntoIterator<Item = &'a str>,
    ) {
        self.layers.extend(layers);
        if self.keywords.len() < Self::LIMIT {
            self.keywords.extend(words(path).take(16));
        }
    }

    pub(super) fn ranked(mut self) -> Vec<String> {
        // Only ordinary keywords can be dropped when the budget fills up.
        for &layer in &self.layers {
            self.keywords.remove(layer);
        }
        let remaining = Self::LIMIT.saturating_sub(self.layers.len());
        self.layers
            .into_iter()
            .map(str::to_owned)
            .chain(self.keywords.into_iter().take(remaining))
            .collect()
    }
}

fn is_dep_task(task_lc: &str) -> bool {
    [
        "depend",
        "import",
        "crate",
        "package",
        "cargo.toml",
        "package.json",
        "owner",
        "firewall",
        "external",
    ]
    .iter()
    .any(|kw| task_lc.contains(kw))
}

fn is_layer_task(task_lc: &str) -> bool {
    [
        "layer",
        "depend",
        "import",
        "boundary",
        "boundaries",
        "ddd",
        "domain",
        "application",
        "infrastructure",
        "presentation",
        "api",
        "export",
    ]
    .iter()
    .any(|kw| task_lc.contains(kw))
}

fn edge_label(rel: &Relation) -> &'static str {
    match rel {
        Relation::AppliesTo => "AppliesTo",
        Relation::MustRead => "MustRead",
        Relation::InheritsFrom => "InheritsFrom",
        Relation::Governs => "Governs",
        Relation::Produces => "Produces",
        Relation::Consumes => "Consumes",
        Relation::OwnsPath { .. } => "OwnsPath",
    }
}

impl ArchGraph {
    fn select<'a>(
        &'a self,
        filter: &'a TaskPackFilter<'_>,
        files: &[(String, bool)],
    ) -> Result<(Selection<'a>, Vec<String>, BTreeSet<String>)> {
        let target = filter.target.map(str::trim);
        if let Some(t) = target {
            ensure_active_target(t, &self.scope)?;
        }
        let mut selection = Selection::default();
        let mut terms = Terms::default();
        let mut matched_layers = BTreeSet::new();
        let task = filter.task.to_lowercase();
        let mut allow_fallback = files.is_empty();
        for (file, exists) in files {
            check_cancelled()?;
            let Some(owner) = self.ownership(file, *exists) else {
                continue;
            };
            if owner.matched_declared_root && owner.targets.is_empty() {
                continue;
            }
            allow_fallback = true;
            selection.add(self, &owner);
            if let Some(l) = owner.layer {
                matched_layers.insert(l.to_ascii_lowercase());
            }
            terms.layers.extend(owner.layer);
            terms.keywords.extend(words(file).take(16));
        }
        let targets = &mut selection.targets;
        if let Some(t) = target {
            *targets = BTreeSet::from([t]);
        } else {
            for t in &self.scope.active_targets {
                if task.contains(&t.to_lowercase()) {
                    targets.insert(t);
                }
            }
        }
        if targets.is_empty() {
            let rules = self
                .graph
                .node_weights()
                .filter(|n| n.kind == Kind::Rule && n.target != ARBITER)
                .map(|n| (n.id.strip_suffix('s').unwrap_or(&n.id), n.target.as_str()))
                .filter(|(suffix, _)| suffix.len() >= 5)
                .collect::<Vec<_>>();
            for word in words(&task).take(32) {
                let Some((best, _)) = rules
                    .iter()
                    .copied()
                    .filter(|(suffix, _)| word.ends_with(suffix))
                    .max_by_key(|(suffix, _)| suffix.len())
                else {
                    continue;
                };
                terms.keywords.insert(best.to_owned());
                targets.extend(
                    rules
                        .iter()
                        .copied()
                        .filter(|(suffix, _)| *suffix == best)
                        .map(|(_, target)| target),
                );
            }
            if targets.is_empty() {
                if !allow_fallback {
                    return Ok((selection, Vec::new(), matched_layers));
                }
                targets.extend(self.scope.active_targets.iter().map(String::as_str));
            }
        }
        targets.insert(ARBITER);
        if target.is_some() {
            selection
                .nodes
                .retain(|&i| self.graph[i].applies_to(targets));
        }
        let mut intent = task;
        for t in targets.iter() {
            intent = intent.replace(t, " ");
        }
        terms.keywords.extend(words(&intent).take(32));
        Ok((selection, terms.ranked(), matched_layers))
    }

    fn rank_document(
        &self,
        i: NodeIndex,
        rank: Rank,
        ranks: &mut [Option<Rank>],
        queue: &mut VecDeque<NodeIndex>,
    ) {
        let node = &self.graph[i];
        if node.kind == Kind::Contract {
            let dest = &mut ranks[i.index()];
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
        .and_then(|kind| self.index.get(&key(kind, &node.target, &node.path)));
        let priority = |r: &Rank| (r.hop, Reverse(r.score), r.provenance);
        for j in std::iter::once(i).chain(peer.copied()) {
            let dest = &mut ranks[j.index()];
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
        seeds: Vec<(NodeIndex, Rank)>,
        terms: &[String],
        allowed: impl Fn(NodeIndex) -> bool,
    ) -> Result<Vec<Option<Rank>>> {
        let mut ranks = vec![None; self.graph.node_count()];
        let mut queue = VecDeque::new();
        for (i, rank) in seeds {
            self.rank_document(i, rank, &mut ranks, &mut queue);
        }
        for depth in 0..2 {
            check_cancelled()?;
            for _ in 0..queue.len() {
                let i = queue.pop_front().unwrap();
                let parent = ranks[i.index()].as_ref().unwrap().clone();
                let parent_label = if self.graph[i].id.is_empty() {
                    self.graph[i].target.clone()
                } else {
                    self.graph[i].id.clone()
                };
                for e in self.graph.edges(i) {
                    let j = e.target();
                    if e.weight().provenance == Unresolved
                        || matches!(e.weight().relation, Relation::OwnsPath { .. })
                        || !allowed(j)
                    {
                        continue;
                    }
                    let child = &self.graph[j];
                    let mut score = parent.score.saturating_sub(3);
                    if child.kind == Kind::Contract {
                        let matched = terms.iter().filter(|s| child.search.contains(*s)).count();
                        if e.weight().provenance == Inferred
                            && self.graph[i].target == ARBITER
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
                        edge_label(&e.weight().relation)
                    ));
                    let mut why = parent.why.clone();
                    why.push(format!(
                        "graph:{}:hop{}",
                        edge_label(&e.weight().relation),
                        depth + 1
                    ));
                    let rank = Rank {
                        score,
                        hop: depth + 1,
                        provenance: e.weight().provenance,
                        why,
                        dep_path,
                    };
                    self.rank_document(j, rank, &mut ranks, &mut queue);
                }
            }
        }
        Ok(ranks)
    }

    pub(super) fn rank<'t>(
        &self,
        selection: &Selection<'_>,
        terms_for: impl Fn(&str) -> &'t [String],
        category: Option<String>,
    ) -> Result<Matches<'_>> {
        let (lists, _) = self.rank_with_bm25(selection, terms_for, category)?;
        Ok(lists)
    }

    fn rank_with_bm25<'t>(
        &self,
        selection: &Selection<'_>,
        terms_for: impl Fn(&str) -> &'t [String],
        category: Option<String>,
    ) -> Result<(Matches<'_>, HashMap<NodeIndex, NodeBm25>)> {
        let allowed = |i: NodeIndex| self.applicable(i, selection, |_| true);
        let matches_category = |i: NodeIndex| {
            let n = &self.graph[i];
            category.as_ref().is_none_or(|cat| {
                let matches = |node: &GraphNode| {
                    case_fold(&node.category).contains(cat) || case_fold(&node.path).contains(cat)
                };
                matches(n)
                    || n.folder_check && case_fold(&n.id).contains(cat)
                    || n.kind == Kind::ChecklistRow
                        && self
                            .governing_rules(i)
                            .any(|rule| allowed(rule) && matches(&self.graph[rule]))
            })
        };

        // Precompute BM25 section scores across all eligible rules.
        let mut all_query_terms: Vec<String> = Vec::new();
        for &t in &selection.targets {
            for term in terms_for(t) {
                for tok in sections::tokenize(term) {
                    if !all_query_terms.contains(&tok) {
                        all_query_terms.push(tok);
                    }
                }
            }
        }
        let bm25_map = self.sections.score_nodes(&all_query_terms, allowed);
        let has_concrete_target = selection.targets.iter().any(|&t| t != ARBITER);

        let mut seeds = Vec::new();
        let mut fallback = BTreeMap::<_, Vec<NodeIndex>>::new();
        for i in self.graph.node_indices() {
            if i.index() % 128 == 0 {
                check_cancelled()?;
            }
            if !allowed(i) {
                continue;
            }
            let node = &self.graph[i];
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
                || node.kind == Kind::FolderStructure && !selection.nodes.contains(&i)
                || matches!(node.kind, Kind::Rule | Kind::ChecklistRow) && !matches_category(i)
            {
                continue;
            }
            const ID_MATCH: usize = 40;
            let terms = terms_for(&node.target);
            let selected = selection.nodes.contains(&i);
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
            if !seeds
                .iter()
                .any(|(i, _)| self.graph[*i].kind == Kind::Rule && self.graph[*i].target == t)
            {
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
        seeds.sort_by_key(|(i, r)| (Reverse(r.score), i.index()));
        let ranks = self.traverse(seeds, terms_for(ARBITER), allowed)?;
        let mut lists: [Vec<_>; 4] = Default::default();
        for (i, rank) in self.graph.node_indices().zip(ranks) {
            let n = &self.graph[i];
            let Some(rank) = rank else { continue };
            let list = match n.kind {
                Kind::Target => continue,
                Kind::Rule if matches_category(i) => 0,
                Kind::Template => 1,
                Kind::ChecklistRow if matches_category(i) => 2,
                Kind::Contract => 3,
                _ => continue,
            };
            lists[list].push((n, rank));
        }
        if lists[3].iter().any(|(_, rank)| rank.score > 0) {
            lists[3].retain(|(_, rank)| rank.score > 0 || rank.provenance == Declared);
        }
        // S-73: Separate authority (`precedence`) from search order for rules/compliance!
        // A directly selected document or governing checklist rule outranks
        // incidental keyword matches in a path such as "compliance".
        lists[0].sort_by_cached_key(|(n, r)| {
            (
                !self
                    .document_at(&n.path)
                    .is_some_and(|node| selection.nodes.contains(&node)),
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
        Ok((lists, bm25_map))
    }

    /// Deterministically identify Lane-A mandatory constraints for the resolved selection.
    fn mandatory_reason(
        &self,
        node: &GraphNode,
        matched_layers: &BTreeSet<String>,
        files: &[(String, bool)],
        task_lc: &str,
        terms: &[String],
    ) -> Option<&'static str> {
        let is_target_rule = node.target != ARBITER;
        let path_lc = node.path.to_ascii_lowercase();
        let id_lc = node.id.to_ascii_lowercase();

        // 1. Direct layer index (_<layer>_layer_rules.toml) for any matched layer.
        if is_target_rule && !matched_layers.is_empty() {
            for layer in matched_layers {
                let marker = format!("_{layer}_layer_rules.toml");
                if path_lc.ends_with(&marker) {
                    return Some("direct_layer_index");
                }
            }
        }
        // 2. Target layer-dependencies.toml whenever a source file/layer or layer task is active.
        if is_target_rule
            && (id_lc == "layer-dependencies" || path_lc.ends_with("/layer-dependencies.toml"))
            && (!files.is_empty() || !matched_layers.is_empty() || is_layer_task(task_lc))
        {
            return Some("layer_dependencies");
        }
        // 3. Dependency ownership rule when task touches imports/manifests/deps.
        if is_target_rule
            && is_dep_task(task_lc)
            && matches!(
                id_lc.as_str(),
                "external-crates" | "external-dependencies" | "external-dependency-wrapping"
            )
        {
            return Some("dependency_ownership");
        }
        // 4. Active product override overriding a stack rule.
        if node.path.starts_with("product/overrides/") {
            return Some("active_override");
        }
        // 5. Safety-critical cross-target rule directly matched by task terms.
        if node.target == ARBITER
            && SAFETY_CRITICAL_RULES.contains(&id_lc.as_str())
            && terms
                .iter()
                .any(|t| id_lc.contains(t) || node.category.to_ascii_lowercase().contains(t))
        {
            return Some("safety_critical_match");
        }
        None
    }

    pub(super) fn pack(
        &self,
        filter: &TaskPackFilter<'_>,
        files: &[(String, bool)],
        hit: bool,
    ) -> Result<String> {
        let (selection, terms, matched_layers) = self.select(filter, files)?;
        let (mut lists, bm25_map) = self.rank_with_bm25(
            &selection,
            |_| &terms,
            nonblank(filter.category).map(case_fold),
        )?;
        let mut ordered: Vec<_> = selection.targets.into_iter().collect();
        ordered.sort_by_key(|&t| (t != ARBITER, t));
        let max = filter.max_bytes.unwrap_or(DEFAULT_BYTES);
        let total_matching_rules = lists[0].len();
        let task_lc = filter.task.to_lowercase();

        // Partition rules into Lane A (mandatory) and Lane B (relevance-ranked).
        let mut mandatory_rules: Vec<(&GraphNode, Rank, &'static str)> = Vec::new();
        let mut relevance_rules: Vec<(&GraphNode, Rank)> = Vec::new();
        for (n, r) in std::mem::take(&mut lists[0]) {
            if let Some(reason) = self.mandatory_reason(n, &matched_layers, files, &task_lc, &terms)
            {
                mandatory_rules.push((n, r, reason));
            } else {
                relevance_rules.push((n, r));
            }
        }
        // Order Lane A deterministically: layer-dependencies & direct layer index first,
        // then overrides, then dependency ownership, then safety-critical arbiter matches.
        mandatory_rules.sort_by_key(|(n, r, reason)| {
            let prio = match *reason {
                "layer_dependencies" => 0u8,
                "direct_layer_index" => 1,
                "active_override" => 2,
                "dependency_ownership" => 3,
                _ => 4,
            };
            (
                prio,
                Reverse(r.score),
                n.target != ARBITER,
                &n.target,
                &n.path,
            )
        });

        let ultra_compact = max <= MIN_BYTES;
        let compact_budget = max <= 4096;
        let max_folded_sections: usize = if ultra_compact {
            0
        } else if compact_budget {
            2
        } else {
            4
        };
        let gates: &[&str] = if ultra_compact {
            &["check"]
        } else {
            AUTHORITATIVE_GATES
        };

        let mut budget_obj = json!({
            "max_bytes": max, "used_bytes": max,
            "estimated_tokens": max.div_ceil(4),
            "truncated": false,
            "total_matching_rules": total_matching_rules,
            "returned_rules": total_matching_rules
        });
        if !ultra_compact {
            budget_obj["token_estimator"] = json!("utf8_bytes_div_4_ceil");
        }
        let mut out = Output::new(
            json!({
                "snapshot_id": self.snapshot_id,
                "repo_dir": self.repo_dir,
                "targets": [],
                "rules": [],
                "sections": [],
                "unresolved_mandatory": [],
                "mandatory_context_complete": true,
                "authoritative_gates": gates,
                "templates": [],
                "compliance": [],
                "contracts": [],
                "warnings": [],
                "graph_stats": {
                    "nodes": self.graph.node_count(), "edges": self.graph.edge_count(),
                    "sections": self.sections.sections.len(),
                    "inherit_cycles": self.inherit_cycles, "cache_hit": hit
                },
                "budget": budget_obj
            }),
            max,
        );
        for t in ordered {
            out.push("targets", json!(t));
        }

        // Helper to build a rule entry + folded section hit.
        let build_rule_and_section = |n: &GraphNode,
                                      r: &Rank,
                                      mandatory: bool,
                                      m_reason: Option<&str>|
         -> (Value, Option<Value>) {
            let idx = self.index.get(&key(n.kind, &n.target, &n.path)).copied();
            let precedence = usize::from(n.target != ARBITER);
            let mut why = r.why.clone();
            if let Some(reason) = m_reason {
                why.insert(0, format!("mandatory:{reason}"));
            }
            why.truncate(if ultra_compact {
                1
            } else if compact_budget {
                2
            } else {
                3
            });
            let top_sec = (!ultra_compact)
                .then(|| {
                    idx.and_then(|ni| {
                        bm25_map
                            .get(&ni)
                            .and_then(|b| {
                                b.top_sections
                                    .first()
                                    .map(|&(si, _)| &self.sections.sections[si])
                            })
                            .or_else(|| self.sections.primary_section(ni))
                    })
                })
                .flatten();
            let section_ids: Vec<&str> = if ultra_compact {
                Vec::new()
            } else {
                idx.map(|ni| {
                    if let Some(bm) = bm25_map.get(&ni) {
                        bm.top_sections
                            .iter()
                            .take(1)
                            .map(|&(si, _)| self.sections.sections[si].section_id.as_str())
                            .collect()
                    } else if let Some(sec) = self.sections.primary_section(ni) {
                        vec![sec.section_id.as_str()]
                    } else {
                        Vec::new()
                    }
                })
                .unwrap_or_default()
            };
            let summary = if ultra_compact && n.summary.len() > 48 {
                let end = (0..=44)
                    .rev()
                    .find(|&i| n.summary.is_char_boundary(i))
                    .unwrap_or(0);
                format!("{}…", &n.summary[..end])
            } else if compact_budget && n.summary.len() > 100 {
                let end = (0..=96)
                    .rev()
                    .find(|&i| n.summary.is_char_boundary(i))
                    .unwrap_or(0);
                format!("{}…", &n.summary[..end])
            } else {
                n.summary.clone()
            };
            let overrides_target = n.path.strip_prefix("product/overrides/").map(str::to_owned);
            let mut rule_obj = if ultra_compact {
                let mut obj = json!({
                    "rule_id": n.id,
                    "target": n.target,
                    "category": n.category,
                    "path": n.path,
                    "precedence": precedence,
                    "provenance": r.provenance,
                    "hop": r.hop,
                    "score": r.score,
                });
                if mandatory {
                    obj["mandatory"] = json!(true);
                }
                if !summary.is_empty() {
                    obj["summary"] = json!(summary);
                }
                obj
            } else {
                json!({
                    "rule_id": n.id,
                    "target": n.target,
                    "category": n.category,
                    "path": n.path,
                    "summary": summary,
                    "precedence": precedence,
                    "mandatory": mandatory,
                    "provenance": r.provenance,
                    "hop": r.hop,
                    "score": r.score,
                    "why_matched": why,
                })
            };
            if !section_ids.is_empty() {
                rule_obj["section_ids"] = json!(section_ids);
            }
            if let Some(orig) = overrides_target {
                rule_obj["overrides"] = json!(orig);
            }
            let sec_obj = top_sec.map(|sec| {
                let mut dep = r.dep_path.clone();
                dep.truncate(if compact_budget { 2 } else { 3 });
                let snippet = if compact_budget && sec.snippet.len() > 96 {
                    let end = (0..=92)
                        .rev()
                        .find(|&i| sec.snippet.is_char_boundary(i))
                        .unwrap_or(0);
                    format!("{}…", &sec.snippet[..end])
                } else {
                    sec.snippet.clone()
                };
                json!({
                    "section_id": sec.section_id,
                    "rule_id": sec.rule_id,
                    "target": sec.target,
                    "path": sec.path,
                    "table_path": sec.table_path,
                    "precedence": precedence,
                    "mandatory": mandatory,
                    "snippet": snippet,
                    "approx_tokens": sec.approx_tokens,
                    "dependency_path": dep,
                })
            });
            (rule_obj, sec_obj)
        };

        // Lane A: pack mandatory rules FIRST; record any overflow into unresolved_mandatory.
        let mut pending_sections: Vec<Value> = Vec::new();
        let mandatory_count = mandatory_rules.len();
        for (m_idx, (n, r, reason)) in mandatory_rules.into_iter().enumerate() {
            check_cancelled()?;
            let (rule_val, sec_val) = build_rule_and_section(n, &r, true, Some(reason));
            let rule_cost = rule_val.to_string().len() + 1;
            let more_mandatory_after = m_idx + 1 < mandatory_count;
            // Under ultra-tight budgets, leave minimal headroom for an unresolved_mandatory
            // marker if additional mandatory rules still follow and will overflow.
            let reserve = if ultra_compact && more_mandatory_after {
                64
            } else {
                0
            };
            if rule_cost + reserve <= out.remaining && out.push("rules", rule_val) {
                if let Some(s) = sec_val {
                    pending_sections.push(s);
                }
            } else {
                // Record unresolved mandatory notice so callers know retrieval is incomplete.
                let notice = json!({
                    "rule_id": n.id,
                    "target": n.target,
                    "path": n.path,
                    "reason": reason,
                });
                if !out.push("unresolved_mandatory", notice) {
                    let compact_notice = json!({
                        "rule_id": n.id,
                        "target": n.target,
                    });
                    let _ = out.push("unresolved_mandatory", compact_notice);
                }
                out.value["budget"]["truncated"] = json!(true);
                out.value["mandatory_context_complete"] = json!(false);
            }
        }

        // Lane B: interleave relevance-ranked rules, folded sections, templates, compliance, contracts.
        let mut rel_iter = relevance_rules.into_iter();
        let mut tpl_iter = std::mem::take(&mut lists[1]).into_iter();
        let mut cmp_iter = std::mem::take(&mut lists[2]).into_iter();
        let mut ctr_iter = std::mem::take(&mut lists[3]).into_iter();
        let mut sec_queue: VecDeque<Value> = pending_sections.into();
        let mut emitted_sections = 0usize;
        let mut warnings = self.warnings.iter();

        // Emit the highest-priority folded section immediately if room permits so tight
        // budgets still expose an expandable section_id.
        if emitted_sections < max_folded_sections
            && let Some(first_sec) = sec_queue.pop_front()
            && out.push("sections", first_sec)
        {
            emitted_sections += 1;
        }

        loop {
            check_cancelled()?;
            let mut any = false;
            // Pack 2 relevance rules per round, interleaved with bounded folded sections.
            for _ in 0..2 {
                let Some((n, r)) = rel_iter.next() else { break };
                any = true;
                let (rule_val, sec_val) = build_rule_and_section(n, &r, false, None);
                if out.push("rules", rule_val)
                    && emitted_sections + sec_queue.len() < max_folded_sections
                    && let Some(s) = sec_val
                {
                    sec_queue.push_back(s);
                }
            }
            if emitted_sections < max_folded_sections
                && let Some(sec_val) = sec_queue.pop_front()
            {
                any = true;
                if out.push("sections", sec_val) {
                    emitted_sections += 1;
                }
            }
            if let Some((n, r)) = tpl_iter.next() {
                any = true;
                out.push(
                    "templates",
                    json!({"target":n.target,"path":n.path,"provenance":r.provenance}),
                );
            }
            if let Some((n, r)) = cmp_iter.next() {
                any = true;
                out.push(
                    "compliance",
                    json!({
                        "target": n.target, "path": n.path, "rule_id": n.id,
                        "summary": n.summary, "category": n.category, "provenance": r.provenance
                    }),
                );
            }
            if let Some((n, r)) = ctr_iter.next() {
                any = true;
                out.push("contracts", self.contract_item(n, r.provenance));
            }
            if let Some(w) = warnings.next() {
                any = true;
                out.push("warnings", json!(w));
            }
            if !any {
                break;
            }
            if out.remaining < 32 {
                let more = warnings.len() != 0
                    || rel_iter.len() != 0
                    || !sec_queue.is_empty()
                    || tpl_iter.len() != 0
                    || cmp_iter.len() != 0
                    || ctr_iter.len() != 0;
                if more {
                    out.value["budget"]["truncated"] = json!(true);
                }
                break;
            }
        }
        out.count_rules();
        // S-74: Optional local Trakr enrichment (zero disk writes on unindexed/read-only repos,
        // never displaces rules/templates/compliance/contracts or mutates truncation flags).
        let repo_path = Path::new(&self.repo_dir);
        if !ultra_compact && crate::trakr_bridge::has_local_index(repo_path) {
            let focus: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
            if let Some(intel) =
                crate::trakr_bridge::task_code_intelligence(repo_path, &focus, &terms)
            {
                crate::trakr_bridge::insert_optional_field(
                    &mut out.value,
                    &mut out.remaining,
                    "code_intelligence",
                    intel,
                );
            }
        }
        Ok(out.finish())
    }
}
