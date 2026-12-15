use super::review::Selection;
use super::*;
use serde_json::json;
use std::cmp::Reverse;

#[derive(Clone, Copy)]
pub(super) struct Rank {
    pub(super) score: usize,
    hop: usize,
    pub(super) provenance: EdgeProvenance,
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

impl ArchGraph {
    fn select<'a>(
        &'a self,
        filter: &'a TaskPackFilter<'_>,
        files: &[(String, bool)],
    ) -> Result<(Selection<'a>, Vec<String>)> {
        let target = filter.target.map(str::trim);
        if let Some(t) = target {
            ensure_active_target(t, &self.scope)?;
        }
        let mut selection = Selection::default();
        let mut terms = Terms::default();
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
            // A type such as LoansViewModel can identify a target even without
            // a path. Match a complete rule identifier or its singular suffix.
            let rules = self
                .graph
                .node_weights()
                .filter(|n| n.kind == Kind::Rule && n.target != ARBITER)
                .map(|n| (n.id.strip_suffix('s').unwrap_or(&n.id), n.target.as_str()))
                .filter(|(suffix, _)| suffix.len() >= 5)
                .collect::<Vec<_>>();
            for word in words(&task).take(32) {
                // Prefer the most specific suffix (ViewModel before Model),
                // retaining every active target that supplies that rule.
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
                // Conflicting or inactive roots alone cannot select the entire application.
                if !allow_fallback {
                    return Ok((selection, Vec::new()));
                }
                targets.extend(self.scope.active_targets.iter().map(String::as_str));
            }
        }
        targets.insert(ARBITER);
        if target.is_some() {
            // An explicit task target takes precedence over file selections.
            selection
                .nodes
                .retain(|&i| self.graph[i].applies_to(targets));
        }
        // A target name scopes the task. Its language and platform should
        // not give every file under that target a keyword match.
        let mut intent = task;
        for t in targets.iter() {
            intent = intent.replace(t, " ");
        }
        terms.keywords.extend(words(&intent).take(32));
        Ok((selection, terms.ranked()))
    }

    fn rank_document(
        &self,
        i: NodeIndex,
        rank: Rank,
        ranks: &mut [Option<Rank>],
        queue: &mut VecDeque<NodeIndex>,
    ) {
        let node = &self.graph[i];
        // Contracts are leaves. A declared citation can outrank an inferred
        // owner from an earlier frontier without changing traversal depth.
        if node.kind == Kind::Contract {
            let dest = &mut ranks[i.index()];
            let priority = |r: Rank| (r.provenance, Reverse(r.score), r.hop);
            if dest.is_none_or(|old| priority(rank) < priority(old)) {
                *dest = Some(rank);
            }
            return;
        }
        // Both views of an override have identical bindings. Enqueue them together
        // so the same score and evidence reach both, even on the last frontier.
        let peer = match node.kind {
            Kind::Rule => Some(Kind::Template),
            Kind::Template => Some(Kind::Rule),
            _ => None,
        }
        .filter(|_| node.path.starts_with("product/overrides/"))
        .and_then(|kind| self.index.get(&key(kind, &node.target, &node.path)));
        let priority = |r: Rank| (r.hop, Reverse(r.score), r.provenance);
        for j in std::iter::once(i).chain(peer.copied()) {
            let dest = &mut ranks[j.index()];
            if dest.is_none() {
                queue.push_back(j);
            }
            if dest.is_none_or(|old| priority(rank) < priority(old)) {
                *dest = Some(rank);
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
                let parent = ranks[i.index()].unwrap();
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
                    let rank = Rank {
                        score,
                        hop: depth + 1,
                        provenance: e.weight().provenance,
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
                        score: 12,
                        hop: 0,
                        provenance: Declared,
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
            // Exact document matches outrank keywords even when a checklist
            // and its governing rules have no words in common.
            const ID_MATCH: usize = 32;
            let terms = terms_for(&node.target);
            let selected = selection.nodes.contains(&i);
            let mut score = if selected {
                ID_MATCH * (terms.len() + 1)
            } else {
                0
            };
            let suffix = node.id.strip_suffix('s').unwrap_or(&node.id);
            for term in terms {
                if suffix.len() >= 5 && term.ends_with(suffix) {
                    score += ID_MATCH;
                } else if node.search.contains(term) {
                    score += if node.category.contains(term) || node.id.contains(term) {
                        24
                    } else if node.path.contains(term) {
                        16
                    } else {
                        6
                    };
                }
            }
            if node.kind == Kind::Rule {
                fallback.entry(node.target.as_str()).or_default().push(i);
                if category.is_some() || node.id == "cross-target-rules" {
                    score += 8;
                }
            }
            if score > 0 {
                seeds.push((
                    i,
                    Rank {
                        score,
                        hop: 0,
                        provenance: if selected { Derived } else { Inferred },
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
        for list in &mut lists {
            list.sort_by_key(|(n, r)| (n.target != ARBITER, Reverse(r.score), &n.target, &n.path));
        }
        Ok(lists)
    }

    pub(super) fn pack(
        &self,
        filter: &TaskPackFilter<'_>,
        files: &[(String, bool)],
        hit: bool,
    ) -> Result<String> {
        let (selection, terms) = self.select(filter, files)?;
        let lists = self.rank(
            &selection,
            |_| &terms,
            nonblank(filter.category).map(case_fold),
        )?;
        let mut ordered: Vec<_> = selection.targets.into_iter().collect();
        ordered.sort_by_key(|&t| (t != ARBITER, t));
        let max = filter.max_bytes.unwrap_or(DEFAULT_BYTES);
        let mut out = Output::new(
            json!({
                "snapshot_id": self.snapshot_id,
                "repo_dir": self.repo_dir,
                "targets": [], "rules": [], "templates": [], "compliance": [], "contracts": [], "warnings": [],
                "graph_stats": {
                    "nodes": self.graph.node_count(), "edges": self.graph.edge_count(),
                    "inherit_cycles": self.inherit_cycles, "cache_hit": hit
                },
                "budget": {
                    "max_bytes": max, "used_bytes": max, "truncated": false,
                    "total_matching_rules": lists[0].len(), "returned_rules": lists[0].len()
                }
            }),
            max,
        );
        for t in ordered {
            out.push("targets", json!(t));
        }
        let mut warnings = self.warnings.iter();
        // Interleave the sorted lists so templates, checks, and contracts
        // cannot be crowded out by a long rule listing.
        let mut iters = lists.map(Vec::into_iter);
        loop {
            check_cancelled()?;
            let mut any = false;
            for (idx, iter) in iters.iter_mut().enumerate() {
                for _ in 0..if idx == 0 { 4 } else { 1 } {
                    let Some((n, r)) = iter.next() else { break };
                    any = true;
                    let value = match n.kind {
                        Kind::Rule => {
                            json!({
                                "target": n.target, "category": n.category, "path": n.path,
                                "summary": n.summary, "precedence": if n.target == ARBITER {0} else {1},
                                "provenance": r.provenance, "hop": r.hop, "score": r.score
                            })
                        }
                        Kind::ChecklistRow => {
                            json!({
                                "target": n.target, "path": n.path, "rule_id": n.id,
                                "summary": n.summary, "category": n.category, "provenance": r.provenance
                            })
                        }
                        Kind::Template => {
                            json!({"target":n.target,"path":n.path,"provenance":r.provenance})
                        }
                        Kind::Contract => self.contract_item(n, r.provenance),
                        Kind::Target | Kind::FolderStructure => unreachable!(),
                    };
                    out.push(
                        ["rules", "templates", "compliance", "contracts"][idx],
                        value,
                    );
                }
            }
            if let Some(w) = warnings.next() {
                any = true;
                out.push("warnings", json!(w));
            }
            if !any {
                break;
            }
            if out.remaining < 32 {
                out.value["budget"]["truncated"] = json!(
                    warnings.len() != 0
                        || iters.iter().any(|it| it.len() != 0)
                        || out.value["budget"]["truncated"] == true
                );
                break;
            }
        }
        out.count_rules();
        Ok(out.finish())
    }
}
