use crate::{index::Scope, scan::Sample};
use declarations_domain::model::{Finding, Language, Member, Stats};
use std::collections::BTreeSet;
type Pair = (String, Language, String, String);
pub fn check(
    sample: &Sample<'_>,
    scope: &Scope<'_>,
    structured: Option<&BTreeSet<Member>>,
    checked: &mut BTreeSet<Pair>,
    stats: &mut Stats,
    errors: &mut Vec<Finding>,
) {
    let s = sample.tokens.source;
    if s.excerpt {
        return;
    }
    for d in &sample.decls {
        if d.abstract_type
            || d.bases.is_empty()
            || !matches!(
                d.kind,
                "class" | "struct" | "actor" | "object" | "extension"
            )
        {
            continue;
        }
        let name = d.qualified();
        let conformer = if s.language == "typescript" {
            d
        } else {
            scope.lookup(&name).unwrap_or(d)
        };
        let mut provided = structured.cloned().unwrap_or_default();
        let parents = scope.ancestors(conformer);
        for parent in std::iter::once(conformer).chain(parents.iter().copied()) {
            if parent.protocol() {
                provided.extend(
                    parent
                        .defaults
                        .iter()
                        .filter(|m| {
                            !parents.iter().any(|child| {
                                child.required.contains(m)
                                    && scope
                                        .ancestors(child)
                                        .iter()
                                        .any(|ancestor| std::ptr::eq(*ancestor, parent))
                            })
                        })
                        .cloned(),
                );
            } else {
                provided.extend(parent.provided.iter().cloned());
            }
        }
        for protocol in scope.ancestors(d).into_iter().filter(|p| p.protocol()) {
            let label = protocol.qualified();
            let key = if s.language == "typescript" {
                format!("{}:{}:{name}", s.file, d.line)
            } else {
                name.clone()
            };
            if !checked.insert((s.target.clone(), s.language, key, label.clone())) {
                continue;
            }
            if !protocol.complete || protocol.required.is_empty() {
                stats.k2_skipped += 1;
                continue;
            }
            let context = format!("{name} conforms to {label}");
            let mut missing = protocol.required.difference(&provided).peekable();
            if conformer.members.is_empty()
                && conformer.provided.is_empty()
                && missing.peek().is_some()
            {
                if !conformer.complete {
                    stats.k2_skipped += 1;
                    continue;
                }
                errors.push(Finding::at(
                    s,
                    d.line,
                    "K2",
                    &name,
                    format!("{context} but declares none of its required members"),
                ));
            } else {
                for (member, kind) in missing {
                    errors.push(Finding::at(
                        s,
                        d.line,
                        "K2",
                        member,
                        format!("{context} does not implement {kind} `{member}`"),
                    ));
                }
            }
            stats.k2_checked += 1;
        }
    }
}
