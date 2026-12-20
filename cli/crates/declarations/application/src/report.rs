use std::collections::BTreeMap;

use declarations_domain::model::{Corpus, Report};

fn plural(n: usize, label: &str) -> String {
    format!("{n} {label}{}", if n == 1 { "" } else { "s" })
}

pub fn check(mut corpus: Corpus, show_accepted: bool) -> Report {
    let stats = &corpus.stats;
    let mut counts = BTreeMap::<&str, [usize; 3]>::new();
    let mut totals = [0; 3];
    let items = &mut corpus.errors;
    items.sort_by(|a, b| {
        (&a.target, a.kind, &a.file, a.line, &a.name)
            .cmp(&(&b.target, b.kind, &b.file, b.line, &b.name))
    });
    items.dedup_by(|a, b| {
        a.target == b.target
            && a.kind == b.kind
            && a.file == b.file
            && a.line == b.line
            && a.name == b.name
    });
    for finding in items.iter() {
        let index = match finding.kind {
            "K1" => 0,
            "K2" => 1,
            "K3" => 2,
            _ => continue,
        };
        counts.entry(&finding.target).or_default()[index] += 1;
        totals[index] += 1;
    }
    let summary = format!(
        "{} in {} over {} (K1 {}, K2 {}, K3 {})",
        plural(items.len(), "finding"),
        plural(counts.len(), "target"),
        plural(corpus.snippets.len(), "code snippet"),
        totals[0],
        totals[1],
        totals[2]
    );
    let mut notes = Vec::new();
    let groups = stats.language_groups + stats.target_groups;
    if groups > 0 {
        notes.push(format!(
            "allow list: {}, {} ({} language, {} target); {} allowed for the {} targets",
            plural(groups, "group"),
            plural(stats.group_names, "name"),
            stats.language_groups,
            stats.target_groups,
            plural(corpus.allow.values().map(|group| group.len()).sum(), "name"),
            if counts.is_empty() {
                corpus.targets.len()
            } else {
                counts.len()
            }
        ));
    }
    if !stats.accepted.is_empty() {
        let mut by_kind = BTreeMap::<&str, usize>::new();
        for ((_, _, _, kind, _), count) in &stats.accepted {
            *by_kind.entry(kind).or_default() += count;
        }
        let kinds = ["template", "contract", "data", "allow"]
            .map(|kind| format!("{kind} {}", by_kind.get(kind).unwrap_or(&0)))
            .join(", ");
        notes.push(format!(
            "declaration sources: {} across {} ({kinds})",
            plural(stats.accepted.values().sum(), "accepted type use"),
            plural(stats.accepted.len(), "name-and-source row")
        ));
        if show_accepted {
            for ((target, name, lang, kind, detail), count) in &stats.accepted {
                notes.push(format!(
                    "source: {target} {name}/{lang} <- {kind} {detail} ({count} uses)"
                ));
            }
        }
    }
    for target in &corpus.targets {
        let [k1, k2, k3] = counts.get(target.as_str()).copied().unwrap_or_default();
        notes.push(format!(
            "{target}: {} (K1 {k1}, K2 {k2}, K3 {k3})",
            plural(k1 + k2 + k3, "finding")
        ));
    }
    notes.push(format!(
        "scanned {} in {}; skipped {}, {}, {} and {}; {} exempt from K2; {} expanded to Placeholder",
        plural(corpus.snippets.len(),"snippet"),plural(stats.read,"snippet read"),plural(stats.prose,"prose string"),
        plural(stats.manifests,"manifest"),plural(stats.noncode_fences,"non-code fence"),plural(stats.wrong,"wrong example"),
        plural(stats.excerpt,"excerpt"),plural(stats.placeholders,"placeholder token")));
    notes.push(format!("K2: {} checked, {} skipped; K3: {} constructor calls checked, {} skipped; {} member accesses checked, {} skipped",
        stats.k2_checked,stats.k2_skipped,stats.ctor_checked,stats.ctor_skipped,stats.member_checked,stats.member_skipped));
    Report {
        name: "declarations".into(),
        summary,
        failures: items.iter().map(|item| item.message.clone()).collect(),
        findings: Vec::new(),
        notes,
    }
}
