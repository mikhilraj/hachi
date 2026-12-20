use super::review::Selection;
use super::*;
pub(super) use catalog_domain::ranking::*;
use catalog_domain::sections::NodeBm25;
use shared_serialization_infrastructure::serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::HashMap;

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
        let ranked = catalog_application::selection::select(
            targets,
            terms,
            task,
            target,
            &self.scope.active_targets,
            self.graph.node_weights(),
            allow_fallback,
        );
        if target.is_some() {
            selection
                .nodes
                .retain(|&i| self.graph[i].applies_to(targets));
        }
        Ok((selection, ranked, matched_layers))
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

        catalog_application::retrieval::Retrieval {
            graph: self,
            sections: &self.sections,
        }
        .rank(
            &selection.targets,
            &selection.nodes,
            terms_for,
            category.is_some(),
            allowed,
            matches_category,
        )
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
            if let Some(reason) = mandatory_reason(n, &matched_layers, files, &task_lc, &terms) {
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
                    "provenance": evidence_label(r.provenance),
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
                    "provenance": evidence_label(r.provenance),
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
                    json!({"target":n.target,"path":n.path,"provenance":evidence_label(r.provenance)}),
                );
            }
            if let Some((n, r)) = cmp_iter.next() {
                any = true;
                out.push(
                    "compliance",
                    json!({
                        "target": n.target, "path": n.path, "rule_id": n.id,
                        "summary": n.summary, "category": n.category, "provenance": evidence_label(r.provenance)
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
