//! Traverse dependency edges in both directions, keeping derived and inferred paths distinct.
use super::*;
use shared_serialization_infrastructure::serde_json::json;
use std::collections::VecDeque;

#[derive(Default)]
pub(crate) struct ImpactFilter<'a> {
    pub paths: &'a [&'a str],
    pub contract: Option<&'a str>,
    pub rule: Option<&'a str>,
    pub target: Option<&'a str>,
}

#[derive(Default)]
struct Traversal {
    // A weaker path may have enough depth left to reach additional nodes.
    visited: BTreeMap<(NodeIndex, &'static str, EdgeProvenance), usize>,
    queue: VecDeque<(NodeIndex, &'static str, EdgeProvenance, usize)>,
    unexpanded_owners: BTreeSet<(NodeIndex, EdgeProvenance, usize)>,
}

impl Traversal {
    fn visit(&mut self, idx: NodeIndex, role: &'static str, p: EdgeProvenance, depth: usize) {
        let key = (idx, role, p);
        if self.visited.get(&key).is_some_and(|&best| best <= depth) {
            return;
        }
        self.visited.insert(key, depth);
        self.queue.push_back((idx, role, p, depth));
    }

    fn walk(&mut self, arch: &ArchGraph, max_depth: usize) -> Result<()> {
        let graph = &arch.graph;
        while let Some((idx, role, evidence, depth)) = self.queue.pop_front() {
            check_cancelled()?;
            let node = &graph[idx];
            if depth > self.visited[&(idx, role, evidence)]
                || depth == max_depth && !node.path.starts_with("product/overrides/")
            {
                continue;
            }
            // A template override that doubles as a rule uses the rule's AppliesTo bindings.
            if depth < max_depth
                && matches!(node.kind, Kind::Template | Kind::FolderStructure)
                && arch.document_at(&node.path) == Some(idx)
            {
                let owner = arch.index[&key(Kind::Target, &node.target, "")];
                self.unexpanded_owners
                    .insert((owner, evidence.max(Derived), depth + 1));
            }
            for direction in [petgraph::Outgoing, petgraph::Incoming] {
                let forward = direction == petgraph::Outgoing;
                for edge in graph.edges_directed(idx, direction) {
                    let weight = edge.weight();
                    if weight.provenance == Unresolved {
                        continue;
                    }
                    let next = if forward {
                        edge.target()
                    } else {
                        edge.source()
                    };
                    // The rule and template views of one override share the same
                    // evidence and depth, even at the traversal boundary.
                    if weight.relation == Relation::Governs && node.path == graph[next].path {
                        self.visit(next, role, evidence, depth);
                        continue;
                    }
                    if depth == max_depth {
                        continue;
                    }
                    let node = &graph[next];
                    let next_role = match weight.relation {
                        // A prefix is a self-edge. Only path selection can follow it.
                        Relation::OwnsPath { .. } => continue,
                        Relation::Produces if !forward => "producer",
                        Relation::Consumes if !forward => "consumer",
                        Relation::AppliesTo if forward => {
                            // Reaching the arbiter as one bound target must not undo a rule's binds.
                            if graph[idx].kind == Kind::Target && role != "owner" {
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

    fn write(mut self, arch: &ArchGraph, out: &mut Output) {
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
            let n = &arch.graph[i];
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
        for ((i, role, p), depth) in hits {
            let n = &arch.graph[i];
            // An override with a rule ID governs checks as well as defining a layout.
            for kind in
                std::iter::once(n.kind).chain(n.is_layout_rule().then_some(Kind::FolderStructure))
            {
                let (kind, field) = match kind {
                    Kind::Target => ("target", "affected_targets"),
                    Kind::Rule => ("rule", "affected_rules"),
                    Kind::FolderStructure => ("folder_structure", "affected_folder_structures"),
                    Kind::Template => ("template", "affected_templates"),
                    Kind::Contract => ("contract", "affected_contracts"),
                    Kind::ChecklistRow => continue,
                };
                let mut item = if n.kind == Kind::Target {
                    json!({"target":n.target,"role":role,"provenance":p.label()})
                } else {
                    json!({"path":n.path,"provenance":p.label()})
                };
                out.push(field, item.clone());
                item["kind"] = json!(kind);
                item["depth"] = json!(depth);
                out.push(
                    if p == Inferred {
                        "advisory_impacts"
                    } else {
                        "declared_impacts"
                    },
                    item,
                );
            }
        }
    }
}

impl ImpactFilter<'_> {
    pub(crate) fn validate(&self, depth: usize) -> Result<()> {
        if self.paths.is_empty()
            && self.target.is_none()
            && self.contract.is_none()
            && self.rule.is_none()
        {
            return Err(HachiError::InvalidArgument(
                "provide at least one path, contract, rule or target".into(),
            ));
        }
        if !(1..=4).contains(&depth) {
            return Err(HachiError::InvalidArgument(
                "max_depth must be in 1..=4".into(),
            ));
        }
        for path in self
            .paths
            .iter()
            .copied()
            .chain(self.rule)
            .chain(self.contract)
        {
            review::relative(path)?;
        }
        Ok(())
    }
}

impl GraphCache {
    pub(crate) fn impact(
        &self,
        repo: &Path,
        filter: &ImpactFilter<'_>,
        depth: usize,
        max: usize,
    ) -> Result<String> {
        filter.validate(depth)?;
        let root = Dir::open(repo)?;
        let mut paths = BTreeSet::new();
        for raw in filter.paths {
            check_cancelled()?;
            paths.insert(review::checked_path(&root, raw)?);
        }
        let rule = filter.rule.map(review::relative).transpose()?;
        let arch = self.snapshot(repo)?;
        let mut walk = Traversal::default();
        let mut out = Output::response(
            json!({
                "repo_dir":repo, "snapshot_id":arch.snapshot_id,"seeds":[],
                "affected_targets":[],"affected_contracts":[],"affected_rules":[],"affected_templates":[],
                "affected_folder_structures":[],
                "declared_impacts":[],"advisory_impacts":[],"recommended_gates":["check","boundaries"]
            }),
            max,
        );
        if let Some(target) = filter.target {
            ensure_active_target(target, &arch.scope)?;
            walk.visit(
                arch.index[&key(Kind::Target, target, "")],
                "owner",
                Declared,
                0,
            );
            out.push("seeds", json!(target));
        }
        // An explicit document can share its name with an ordinary file in paths.
        let mut seeds: BTreeSet<_> = paths.iter().map(|(path, _)| path.as_str()).collect();
        if let Some(path) = rule.as_deref() {
            let idx = arch
                .reference_path(path)
                .and_then(|document| arch.document_at(document))
                .filter(|&i| arch.graph[i].kind == Kind::Rule)
                .ok_or_else(|| {
                    HachiError::InvalidArgument(format!("unknown active rule: {path}"))
                })?;
            walk.visit(idx, "", Declared, 0);
            seeds.insert(&arch.graph[idx].path);
        }
        let mut contracts = BTreeSet::new();
        if let Some(name) = filter.contract {
            let idx = arch
                .contract_index(name)
                .ok_or_else(|| HachiError::InvalidArgument(format!("unknown contract: {name}")))?;
            walk.visit(idx, "", Declared, 0);
            contracts.insert(idx);
            seeds.insert(&arch.graph[idx].path);
        }
        for path in seeds {
            out.push("seeds", json!(path));
        }
        for (path, exists) in paths {
            check_cancelled()?;
            let owner = arch.ownership(&path, exists).unwrap_or_default();
            if let Some(i) = owner.document {
                if arch.graph[i].kind == Kind::Contract {
                    contracts.insert(i);
                }
                walk.visit(i, "", Declared, 0);
            } else if let Some(checklist) = owner.checklist {
                walk.unexpanded_owners.insert((checklist.owner, Derived, 1));
                for &row in &checklist.rows {
                    walk.visit(row, "", Declared, 0);
                }
            } else if owner.targets.is_empty() {
                out.push("warnings", json!(format!("No active target owns {path}")));
            } else {
                for (t, p) in owner.targets {
                    let target = arch.index[&key(Kind::Target, t, "")];
                    if owner.filtered {
                        walk.unexpanded_owners.insert((target, Derived, 1));
                    } else {
                        walk.visit(target, "owner", p, 1);
                    }
                }
            }
        }
        walk.walk(&arch, depth)?;
        let mut targets: BTreeSet<_> = walk
            .visited
            .keys()
            .map(|(i, _, _)| &arch.graph[*i])
            .filter(|n| n.kind == Kind::Target)
            .map(|n| n.target.as_str())
            .chain(
                walk.unexpanded_owners
                    .iter()
                    .map(|(i, _, _)| arch.graph[*i].target.as_str()),
            )
            .collect();
        // Explicit owners can exist without a producer edge. Include their
        // live sources without changing the historical dependency traversal.
        for bindings in contracts
            .iter()
            .filter_map(|id| arch.declarations.resolved.get(id))
        {
            targets.extend(
                bindings
                    .0
                    .iter()
                    .filter(|b| b.provenance != "Unresolved")
                    .map(|b| b.target.as_str()),
            );
        }
        walk.write(&arch, &mut out);
        for warning in &arch.warnings {
            out.push("warnings", json!(warning));
        }
        let single_contract = filter.target.is_none()
            && filter.rule.is_none()
            && contracts.len() == 1
            && filter.paths.len() + usize::from(filter.contract.is_some()) == 1;
        let trace_filter = if single_contract {
            ImpactFilter {
                contract: Some(&arch.graph[*contracts.first().unwrap()].path),
                ..Default::default()
            }
        } else {
            ImpactFilter {
                rule: rule.as_deref(),
                ..*filter
            }
        };
        // Optional evidence cannot add warnings or change the dependency budget.
        if let Err(HachiError::Cancelled) =
            compile::trace::impact(&arch, root, &targets, &trace_filter, &mut out)
        {
            return Err(HachiError::Cancelled);
        }
        // S-74: Optional local Trakr symbol/map enrichment when already indexed.
        if crate::trakr_bridge::has_local_index(repo) {
            let mut terms: Vec<String> = Vec::new();
            if let Some(c) = filter.contract {
                terms.push(c.to_owned());
            }
            if let Some(r) = filter.rule {
                terms.push(r.to_owned());
            }
            if let Some(intel) =
                crate::trakr_bridge::task_code_intelligence(repo, filter.paths, &terms)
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
