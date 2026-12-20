//! Read-only views of a compiled snapshot. No repository handles are needed.
use super::*;
use shared_serialization_infrastructure::serde_json::{Value, json};

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Binding<'a> {
    target: &'a str,
    role: &'static str,
    provenance: EdgeProvenance,
}

impl ArchGraph {
    pub fn active_targets(&self) -> &[String] {
        &self.scope.active_targets
    }

    // Resolve names once, in canonical path order. Reserve numbered aliases for
    // duplicates and IDs that cannot fit safely in a single resource segment.
    fn contracts(&self) -> &BTreeMap<String, NodeIndex> {
        self.contract_resources.get_or_init(|| {
            let mut contracts = BTreeMap::new();
            for &i in self.index.values() {
                let node = &self.graph[i];
                if node.kind != Kind::Contract {
                    continue;
                }
                let id = &node.id;
                let name = if id.len() > MAX_BYTES
                    || dir::component_problem(id).is_some()
                    || id.contains(char::is_control)
                    || id.starts_with('~')
                    || contracts.contains_key(id)
                    // Keep the flat document's existing URI if a nested file
                    // makes its stem ambiguous. Other duplicates use aliases.
                    || self.contract_by_name(id).or_else(|| self.contract_at(id)) != Some(i)
                {
                    format!("~{}", contracts.len())
                } else {
                    id.clone()
                };
                contracts.insert(name, i);
            }
            contracts
        })
    }

    pub fn contract_names(&self) -> impl Iterator<Item = &str> {
        self.contracts().keys().map(String::as_str)
    }

    pub fn summary(&self) -> Value {
        json!({
            "snapshot_id": self.snapshot_id, "repo_dir": self.repo_dir,
            "active_targets": self.active_targets(),
            "nodes": self.graph.node_count(), "edges": self.graph.edge_count(),
            "inherit_cycles": self.inherit_cycles, "warnings": self.warnings,
            "contracts": self.contract_names().collect::<Vec<_>>()
        })
    }

    pub fn target_resource(&self, target: &str) -> Option<Value> {
        let &owner = self.index.get(&key(Kind::Target, target, ""))?;
        let selection = review::Selection {
            targets: BTreeSet::from([ARBITER, target]),
            ..Default::default()
        };
        let mut rules = Vec::new();
        let mut templates = Vec::new();
        let mut compliance_count = 0;
        let precedence = if target == ARBITER {
            vec![ARBITER]
        } else {
            vec![ARBITER, target]
        };
        for &source in &precedence {
            for &i in self.index.values() {
                let n = &self.graph[i];
                if n.target != source || !self.applicable(i, &selection, |_| true) {
                    continue;
                }
                match n.kind {
                    Kind::Rule => rules.push(json!({
                        "target": source, "path": n.path, "rule_id": n.id, "summary": n.summary,
                        "category": n.category, "layer": n.layer, "binds": n.binds,
                        "precedence": usize::from(source != ARBITER)
                    })),
                    Kind::Template => {
                        templates.push(json!({"target":source,"path":n.path,"layer":n.layer}))
                    }
                    Kind::ChecklistRow => compliance_count += 1,
                    _ => {}
                }
            }
        }
        let roots: BTreeSet<_> = self
            .graph
            .edges(owner)
            .filter_map(|edge| match &edge.weight().relation {
                Relation::OwnsPath { root, .. } if edge.weight().provenance == Declared => {
                    Some(root.trim_end_matches('/'))
                }
                _ => None,
            })
            .collect();
        let declared: BTreeSet<_> = self
            .graph
            .edges(owner)
            .filter(|e| {
                e.weight().provenance == Declared
                    && matches!(e.weight().relation, Relation::Produces | Relation::Consumes)
            })
            .map(|e| e.target())
            .collect();
        let contracts: Vec<_> = self
            .contracts()
            .iter()
            .filter_map(|(name, i)| declared.contains(i).then_some(name))
            .collect();
        let modules: Vec<_> = self
            .scope
            .modules
            .iter()
            .filter(|m| m.target == target)
            .collect();
        Some(json!({
            "snapshot_id": self.snapshot_id, "target": target, "active": true,
            "roots": roots, "modules": modules,
            "precedence": precedence, "rules": rules, "templates": templates,
            "compliance_count": compliance_count, "contracts": contracts
        }))
    }

    // Packs report the traversal's provenance. Resources retain the evidence
    // for each binding, independent of any particular query.
    fn contract_details(&self, id: NodeIndex) -> (Value, BTreeSet<Binding<'_>>) {
        let mut producers = BTreeSet::new();
        let mut consumers = BTreeSet::new();
        let mut bindings = BTreeSet::new();
        for edge in self.graph.edges_directed(id, directed::Incoming) {
            let provenance = edge.weight().provenance;
            if provenance == Unresolved {
                continue;
            }
            let target = self.graph[edge.source()].target.as_str();
            let role = match edge.weight().relation {
                Relation::Produces => {
                    producers.insert(target);
                    "producer"
                }
                Relation::Consumes => {
                    consumers.insert(target);
                    "consumer"
                }
                _ => continue,
            };
            bindings.insert(Binding {
                target,
                role,
                provenance,
            });
        }
        let item = json!({"path":self.graph[id].path,"producers":producers,"consumers":consumers});
        (item, bindings)
    }

    pub(super) fn contract_item(&self, node: &GraphNode, provenance: EdgeProvenance) -> Value {
        let id = self.index[&key(Kind::Contract, ARBITER, &node.path)];
        let (mut item, _) = self.contract_details(id);
        item["provenance"] = json!(evidence_label(provenance));
        item
    }

    pub fn contract_resource(&self, name: &str) -> Option<Value> {
        let &i = self.contracts().get(name)?;
        let (mut item, bindings) = self.contract_details(i);
        let provenance = bindings
            .iter()
            .map(|b| b.provenance)
            .min()
            .unwrap_or(Unresolved);
        item["snapshot_id"] = json!(self.snapshot_id);
        item["id"] = json!(self.graph[i].id);
        item["provenance"] = json!(evidence_label(provenance));
        item["bindings"] = Value::Array(bindings.iter().map(|b|json!({"target":b.target,"role":b.role,"provenance":evidence_label(b.provenance)})).collect());
        Some(item)
    }
}
