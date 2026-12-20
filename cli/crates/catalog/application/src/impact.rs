//! Traverse dependency edges in both directions, keeping derived and inferred paths distinct.
use crate::graph::Graph;
use catalog_domain::facts::{ARBITER, EdgeProvenance, EdgeProvenance::*, Kind, Relation};
use shared_kernel_domain::error::Result;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub type Hit<N> = ((N, &'static str, EdgeProvenance), usize);
#[derive(Default)]
pub struct Traversal<N> {
    // A weaker path may have enough depth left to reach additional nodes.
    pub visited: BTreeMap<(N, &'static str, EdgeProvenance), usize>,
    queue: VecDeque<(N, &'static str, EdgeProvenance, usize)>,
    pub unexpanded_owners: BTreeSet<(N, EdgeProvenance, usize)>,
}

impl<N: Ord + Copy> Traversal<N> {
    pub fn visit(&mut self, idx: N, role: &'static str, p: EdgeProvenance, depth: usize) {
        let key = (idx, role, p);
        if self.visited.get(&key).is_some_and(|&best| best <= depth) {
            return;
        }
        self.visited.insert(key, depth);
        self.queue.push_back((idx, role, p, depth));
    }

    pub fn walk(&mut self, graph: &impl Graph<Id = N>, max_depth: usize) -> Result<()> {
        while let Some((idx, role, evidence, depth)) = self.queue.pop_front() {
            graph.check_cancelled()?;
            let node = graph.node(idx);
            if depth > self.visited[&(idx, role, evidence)]
                || depth == max_depth && !node.path.starts_with("product/overrides/")
            {
                continue;
            }
            // A template override that doubles as a rule uses the rule's AppliesTo bindings.
            if depth < max_depth
                && matches!(node.kind, Kind::Template | Kind::FolderStructure)
                && graph.document(&node.path) == Some(idx)
            {
                let owner = graph
                    .find(Kind::Target, &node.target, "")
                    .expect("compiled target");
                self.unexpanded_owners
                    .insert((owner, evidence.max(Derived), depth + 1));
            }
            for forward in [true, false] {
                for (next, weight) in graph.edges(idx, forward) {
                    if weight.provenance == Unresolved {
                        continue;
                    }
                    // The rule and template views of one override share the same
                    // evidence and depth, even at the traversal boundary.
                    if weight.relation == Relation::Governs && node.path == graph.node(next).path {
                        self.visit(next, role, evidence, depth);
                        continue;
                    }
                    if depth == max_depth {
                        continue;
                    }
                    let node = graph.node(next);
                    let next_role = match weight.relation {
                        // A prefix is a self-edge. Only path selection can follow it.
                        Relation::OwnsPath { .. } => continue,
                        Relation::Produces if !forward => "producer",
                        Relation::Consumes if !forward => "consumer",
                        Relation::AppliesTo if forward => {
                            // Reaching the arbiter as one bound target must not undo a rule's binds.
                            if graph.node(idx).kind == Kind::Target && role != "owner" {
                                continue;
                            }
                            "governed"
                        }
                        Relation::AppliesTo if role != "owner" || node.kind == Kind::Target => {
                            continue;
                        }
                        _ => "",
                    };
                    if node.kind != Kind::ChecklistRow {
                        self.visit(next, next_role, evidence.max(weight.provenance), depth + 1);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn hits(mut self, graph: &impl Graph<Id = N>) -> Vec<Hit<N>> {
        // Keep document ownership without selecting the owner's unrelated rules and targets.
        for (owner, evidence, depth) in self.unexpanded_owners {
            self.visited
                .entry((owner, "owner", evidence))
                .and_modify(|best| *best = (*best).min(depth))
                .or_insert(depth);
        }
        // Map order puts the strongest reachable provenance first for each role.
        let mut hits: Vec<_> = self.visited.into_iter().collect();
        hits.dedup_by_key(|&mut ((i, role, _), _)| (i, role));
        hits.sort_by_key(|&((i, role, p), depth)| {
            let n = graph.node(i);
            (
                n.kind != Kind::Target,
                depth,
                p,
                n.target != ARBITER,
                &n.target,
                &n.path,
                role,
            )
        });
        hits
    }
}
