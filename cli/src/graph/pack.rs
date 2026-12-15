use super::*;
use petgraph::visit::{Bfs, VisitMap, Visitable};
use serde_json::{Value, json};
use std::cmp::Reverse;

#[derive(Clone, Copy)]
struct Rank {
    score: usize,
    hop: usize,
    provenance: EdgeProvenance,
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

impl ArchGraph {
    fn contract_item(&self, node: &GraphNode, provenance: EdgeProvenance) -> Value {
        let id = self.index[&key(Kind::Contract, ARBITER, &node.path)];
        let mut producers = BTreeSet::new();
        let mut consumers = BTreeSet::new();
        for edge in self.graph.edges_directed(id, petgraph::Incoming) {
            if edge.weight().provenance == Unresolved {
                continue;
            }
            let target = &self.graph[edge.source()].target;
            match edge.weight().relation {
                Relation::Produces => {
                    producers.insert(target);
                }
                Relation::Consumes => {
                    consumers.insert(target);
                }
                _ => {}
            }
        }
        json!({"path":node.path,"producers":producers,"consumers":consumers,"provenance":provenance})
    }

    fn select<'a>(
        &'a self,
        filter: &'a TaskPackFilter<'_>,
        files: &[String],
    ) -> Result<(BTreeSet<&'a str>, Vec<String>)> {
        let target = filter.target.map(str::trim);
        if let Some(t) = target {
            ensure_active_target(t, &self.scope)?;
        }
        let mut targets = BTreeSet::new();
        let mut terms = BTreeSet::new();
        let task = filter.task.to_lowercase();
        if let Some(t) = target {
            targets.insert(t);
        }
        for t in &self.scope.active_targets {
            if target.is_none() && task.contains(&t.to_lowercase()) {
                targets.insert(t);
            }
        }
        for file in files {
            check_cancelled()?;
            let mut best = None;
            for e in self.graph.edge_references() {
                let Relation::OwnsPath { prefix, layer } = &e.weight().relation else {
                    continue;
                };
                if (file == prefix
                    || file
                        .strip_prefix(prefix)
                        .is_some_and(|s| s.starts_with('/')))
                    && best.is_none_or(|(len, _, _)| prefix.len() > len)
                {
                    best = Some((prefix.len(), self.graph[e.source()].target.as_str(), layer));
                }
            }
            if let Some((_, owner, layer)) = best {
                if target.is_none() {
                    targets.insert(owner);
                }
                if !layer.is_empty() {
                    terms.insert(layer.clone());
                }
            }
            terms.extend(words(file).take(16));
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
                terms.insert(best.to_owned());
                targets.extend(
                    rules
                        .iter()
                        .copied()
                        .filter(|(suffix, _)| *suffix == best)
                        .map(|(_, target)| target),
                );
            }
            if targets.is_empty() {
                targets.extend(self.scope.active_targets.iter().map(String::as_str));
            }
        }
        targets.insert(ARBITER);
        // A target name scopes the task. Its language and platform should
        // not give every file under that target a keyword match.
        let mut intent = task;
        for t in &targets {
            intent = intent.replace(t, " ");
        }
        terms.extend(words(&intent).take(32));
        let terms = terms.into_iter().take(64).collect::<Vec<_>>();
        Ok((targets, terms))
    }

    fn traverse(
        &self,
        seeds: Vec<(NodeIndex, Rank)>,
        terms: &[String],
        allowed: impl Fn(NodeIndex) -> bool,
    ) -> Result<Vec<Option<Rank>>> {
        let mut ranks = vec![None; self.graph.node_count()];
        let mut bfs = Bfs {
            stack: Default::default(),
            discovered: self.graph.visit_map(),
        };
        for (i, rank) in seeds {
            bfs.stack.push_back(i);
            bfs.discovered.visit(i);
            ranks[i.index()] = Some(rank);
        }
        let edges = EdgeFiltered::from_fn(&self.graph, |e| {
            e.weight().provenance != Unresolved
                && !matches!(e.weight().relation, Relation::OwnsPath { .. })
                && allowed(e.target())
        });
        // Stop before expanding the second frontier. Bfs owns the visited
        // map, so parallel edges and cycles cannot re-enqueue a node.
        for depth in 0..2 {
            check_cancelled()?;
            for _ in 0..bfs.stack.len() {
                let i = bfs.next(&edges).unwrap();
                let parent: Rank = ranks[i.index()].unwrap();
                for e in self.graph.edges(i) {
                    let j = e.target();
                    if !bfs.discovered.is_visited(&j) || e.weight().provenance == Unresolved {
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
                    let dest = &mut ranks[j.index()];
                    if dest.is_none_or(|r| r.hop == depth + 1 && score > r.score) {
                        *dest = Some(Rank {
                            score,
                            hop: depth + 1,
                            provenance: e.weight().provenance,
                        });
                    }
                }
            }
        }
        Ok(ranks)
    }

    fn rank(
        &self,
        targets: &BTreeSet<&str>,
        terms: &[String],
        category: Option<String>,
    ) -> Result<Matches<'_>> {
        let allowed = |i: NodeIndex| {
            let n = &self.graph[i];
            targets.contains(n.target.as_str())
                && (n.binds.is_empty()
                    || n.binds.iter().any(|t| {
                        (t != ARBITER || targets.len() == 1) && targets.contains(t.as_str())
                    }))
        };
        let matches_category = |n: &GraphNode| {
            category.as_ref().is_none_or(|cat| {
                case_fold(&n.category).contains(cat) || case_fold(&n.path).contains(cat)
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
                || matches!(node.kind, Kind::Rule | Kind::ChecklistRow) && !matches_category(node)
            {
                continue;
            }
            let mut score = 0;
            let suffix = node.id.strip_suffix('s').unwrap_or(&node.id);
            for term in terms {
                if suffix.len() >= 5 && term.ends_with(suffix) {
                    score += 32;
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
                        provenance: Inferred,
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
        let ranks = self.traverse(seeds, terms, allowed)?;
        let mut lists: [Vec<_>; 4] = Default::default();
        for (n, rank) in self.graph.node_weights().zip(ranks) {
            let Some(rank) = rank else { continue };
            let list = match n.kind {
                Kind::Target => continue,
                Kind::Rule if matches_category(n) => 0,
                Kind::Template => 1,
                Kind::ChecklistRow if matches_category(n) => 2,
                Kind::Contract => 3,
                _ => continue,
            };
            lists[list].push((n, rank));
        }
        if lists[3].iter().any(|(_, rank)| rank.score > 0) {
            lists[3].retain(|(_, rank)| rank.score > 0);
        }
        for list in &mut lists {
            list.sort_by_key(|(n, r)| (n.target != ARBITER, Reverse(r.score), &n.target, &n.path));
        }
        Ok(lists)
    }

    pub(super) fn pack(
        &self,
        repo: &str,
        filter: &TaskPackFilter<'_>,
        files: &[String],
        hit: bool,
    ) -> Result<String> {
        let (targets, terms) = self.select(filter, files)?;
        let lists = self.rank(&targets, &terms, nonblank(filter.category).map(case_fold))?;
        let mut ordered: Vec<_> = targets.into_iter().collect();
        ordered.sort_by_key(|&t| (t != ARBITER, t));
        let max = filter.max_bytes.unwrap_or(DEFAULT_BYTES);
        let mut out = Output::new(
            json!({
                "snapshot_id": self.snapshot_id,
                "repo_dir": repo,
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
                        Kind::Target => unreachable!(),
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
        Ok(out.finish())
    }
}

/// Start with upper bounds for both counters. Each append charges the
/// encoded value (including JSON escapes) and its separating comma.
struct Output {
    value: Value,
    remaining: usize,
}

impl Output {
    fn new(mut value: Value, max: usize) -> Self {
        if value.to_string().len() > max {
            value["repo_dir"] = json!("…");
            value["budget"]["truncated"] = json!(true);
        }
        Self {
            remaining: max - value.to_string().len(),
            value,
        }
    }
    fn push(&mut self, name: &str, item: Value) {
        let array = self.value[name].as_array_mut().unwrap();
        let cost = item.to_string().len() + usize::from(!array.is_empty());
        if cost <= self.remaining {
            self.remaining -= cost;
            array.push(item);
        } else {
            self.value["budget"]["truncated"] = json!(true);
        }
    }
    fn finish(mut self) -> String {
        self.value["budget"]["returned_rules"] =
            json!(self.value["rules"].as_array().unwrap().len());
        loop {
            let text = self.value.to_string();
            if self.value["budget"]["used_bytes"] == text.len() {
                return text;
            }
            self.value["budget"]["used_bytes"] = json!(text.len());
        }
    }
}
