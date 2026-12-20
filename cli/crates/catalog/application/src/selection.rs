//! Select targets from explicit scope, file ownership and task intent.
use catalog_domain::{
    facts::{ARBITER, GraphNode, Kind},
    ranking::{Terms, words},
};
use std::collections::BTreeSet;

pub fn select<'a>(
    targets: &mut BTreeSet<&'a str>,
    mut terms: Terms<'a>,
    task: String,
    target: Option<&'a str>,
    active: &'a [String],
    nodes: impl Iterator<Item = &'a GraphNode>,
    allow_fallback: bool,
) -> Vec<String> {
    if let Some(t) = target {
        *targets = BTreeSet::from([t]);
    } else {
        for t in active {
            if task.contains(&t.to_lowercase()) {
                targets.insert(t);
            }
        }
    }
    if targets.is_empty() {
        let rules = nodes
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
                return Vec::new();
            }
            targets.extend(active.iter().map(String::as_str));
        }
    }
    targets.insert(ARBITER);
    let mut intent = task;
    for t in targets.iter() {
        intent = intent.replace(t, " ");
    }
    terms.keywords.extend(words(&intent).take(32));
    terms.ranked()
}
