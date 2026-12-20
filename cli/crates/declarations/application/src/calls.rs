//! K3 checks only statically known receivers. A binding belongs to its lexical
//! body, so sibling functions can reuse a parameter name with different types.
use crate::{index::Scope, scan::Sample};
use declarations_domain::{
    declaration::{annotation_end, callable, path},
    lexer::{Tokens, identifier, upper},
    model::{Finding, Stats},
    rules::UNIVERSAL_MEMBERS,
    uses::{dotted, skip_call},
};

struct Binding {
    name: String,
    typ: String,
    at: usize,
    range: std::ops::Range<usize>,
    priority: usize,
}

fn body(t: &Tokens<'_>, params: usize) -> Option<std::ops::Range<usize>> {
    for i in t.top(t.after(params), t.len()) {
        if t.line(i) > t.line(i - 1)
            && !matches!(&t[i - 1], "," | ":" | "->" | "where")
            && !matches!(
                &t[i],
                "{" | "=" | "->" | ":" | "," | "where" | "throws" | "rethrows" | "async"
            )
        {
            return None;
        }
        match &t[i] {
            "{" => return Some(i..t.pair(i)),
            "=" if t.lang == "kotlin" => {
                let end = t
                    .top(i + 1, t.len())
                    .find(|&j| {
                        j > i + 1
                            && t.line(j) > t.line(j - 1)
                            && !matches!(
                                &t[j],
                                "." | "?" | "else" | "+" | "-" | "*" | "/" | "|" | "&"
                            )
                    })
                    .unwrap_or(t.len());
                return Some(i..end);
            }
            ";" | "}" | "fun" | "func" | "class" | "val" | "var" | "let" | "init" | "override" => {
                return None;
            }
            _ => {}
        }
    }
    None
}

fn binding_type(t: &Tokens<'_>, mut i: usize) -> Option<String> {
    if t.lang == "swift" {
        while matches!(
            &t[i],
            "inout" | "some" | "any" | "weak" | "unowned" | "consuming" | "borrowing" | "@"
        ) {
            i += if &t[i] == "@" { 2 } else { 1 }
        }
    }
    if !upper(&t[i]) {
        return None;
    }
    let (typ, last) = path(t, i);
    let mut j = last + 1;
    if &t[j] == "<" {
        j = t.after(j)
    }
    if &t[j] == "?" {
        j += 1
    }
    if &t[j] == "..." || &t[j] == "." && &t[j + 1] == "(" {
        return None;
    }
    Some(typ)
}

fn bindings(t: &Tokens<'_>) -> Vec<Binding> {
    let mut result = Vec::new();
    for i in 1..t.len() {
        let word = &t[i];
        if matches!(
            (t.lang, word),
            ("swift", "func" | "init") | ("kotlin", "fun" | "class")
        ) && &t[i - 1] != "."
        {
            let name = match word {
                "init" => i + usize::from(matches!(&t[i + 1], "!" | "?")),
                "fun" => callable(t, i).0,
                _ => i + 1,
            };
            if word == "func" && !identifier(&t[name])
                || word == "fun" && t[i + 1].starts_with(char::is_lowercase) && &t[i + 2] == "."
            {
                continue;
            }
            let open = if word == "class" {
                let mut j = name + 1;
                if &t[j] == "<" {
                    j = t.after(j)
                }
                j = annotation_end(t, j);
                if matches!(&t[j], "private" | "public" | "internal" | "protected") {
                    j += 1
                }
                if &t[j] == "constructor" {
                    j += 1
                }
                if &t[j] != "(" {
                    continue;
                }
                j
            } else {
                t.call(name)
            };
            if open == 0 {
                continue;
            }
            let Some(range) = body(t, open) else { continue };
            for part in t.args(open) {
                if !identifier(&t[part.start]) && &t[part.start] != "@" {
                    continue;
                }
                let Some(colon) = t.top(part.start, part.end).find(|&j| &t[j] == ":") else {
                    continue;
                };
                if !identifier(&t[colon - 1])
                    || (part.start..colon).any(|j| &t[j] == "vararg")
                    || word == "class"
                        && !(part.start..colon).any(|j| matches!(&t[j], "val" | "var"))
                {
                    continue;
                }
                if let Some(typ) = binding_type(t, colon + 1) {
                    result.push(Binding {
                        name: t[colon - 1].into(),
                        typ,
                        at: i,
                        range: range.clone(),
                        priority: 1,
                    });
                }
            }
        } else if matches!(word, "val" | "let" | "var")
            && matches!(&t[t.parent(i)], "" | "{")
            && matches!(&t[i + 2], ":" | "=")
        {
            let inferred = &t[i + 2] == "=";
            let Some(typ) = binding_type(t, i + 3) else {
                continue;
            };
            if inferred && &t[path(t, i + 3).1 + 1] != "(" {
                continue;
            }
            let open = t.block(i);
            result.push(Binding {
                name: t[i + 1].into(),
                typ,
                at: i,
                range: open..if open == 0 { t.len() } else { t.pair(open) },
                priority: usize::from(!inferred),
            });
        } else if t.lang == "kotlin" && word == "is" && upper(&t[i + 1]) {
            let (typ, last) = path(t, i + 1);
            if &t[last + 1] == ")" && &t[last + 2] == "{" && t.prev(i, 3) == "if" {
                result.push(Binding {
                    name: t[i - 1].into(),
                    typ,
                    at: i,
                    range: last + 2..t.pair(last + 2),
                    priority: 2,
                });
            } else if &t[last + 1] == "->" && (t.line(i) > t.line(i - 1) || &t[i - 1] == ";") {
                let block = t.block(i);
                if block < 2 {
                    continue;
                }
                let open = t.pair(block - 1);
                if t.prev(open, 1) != "when" {
                    continue;
                }
                if &t[open + 1] != "val" && t.pair(open) != open + 2 {
                    continue;
                }
                let subject = if &t[open + 1] == "val" {
                    open + 2
                } else {
                    open + 1
                };
                let limit = t
                    .top(last + 2, t.pair(block))
                    .find(|&j| matches!(&t[j], "is" | "else") && t.line(j) > t.line(j - 1))
                    .unwrap_or(t.pair(block));
                result.push(Binding {
                    name: t[subject].into(),
                    typ,
                    at: i,
                    range: last + 2..limit,
                    priority: 2,
                });
            }
        }
    }
    result
}

fn constructor(
    sample: &Sample<'_>,
    scope: &Scope<'_>,
    i: usize,
    stats: &mut Stats,
    errors: &mut Vec<Finding>,
) {
    let t = &sample.tokens;
    let s = t.source;
    let (name, end) = path(t, i);
    if (i..=end)
        .step_by(2)
        .any(|k| !t[k].starts_with(|c: char| c.is_ascii_uppercase()))
    {
        return;
    }
    if (i + 1..=end).any(|k| t.pos(k) != t.pos(k - 1) + t[k - 1].len()) {
        return;
    }
    let open = t.call(end);
    if open == 0 {
        return;
    }
    let Some(d) = scope.scoped(&name, &sample.namespace(i)).filter(|d| {
        d.concrete
            && d.kind != "variant"
            && d.constructor
            && (s.language == "swift" || !d.labels.is_empty())
    }) else {
        stats.ctor_skipped += 1;
        return;
    };
    let display = if s.language == "kotlin" && s.text[t.pos(i)..].starts_with('`') {
        format!("`{name}`")
    } else {
        name
    };
    let mut ok = true;
    let separator = if s.language == "swift" { ":" } else { "=" };
    for part in t.args(open) {
        let label = &t[part.start];
        if identifier(label) && &t[part.start + 1] == separator && !d.labels.contains(label) {
            ok = false;
            errors.push(Finding::at(
                s,
                t.physical(i),
                "K3",
                label,
                format!("{display}({label}:) does not name `{label}`"),
            ));
        }
    }
    stats.ctor_checked += usize::from(ok);
}

pub fn check(sample: &Sample<'_>, scope: &Scope<'_>, stats: &mut Stats, errors: &mut Vec<Finding>) {
    let t = &sample.tokens;
    let s = t.source;
    if !matches!(s.language, "swift" | "kotlin") {
        return;
    }
    let variables = bindings(t);
    for i in 1..t.len() {
        let word = &t[i];
        if upper(word) && (!skip_call(t, i) || &t[i - 1] == "#") && &t[i - 1] != "`" {
            constructor(sample, scope, i, stats, errors)
        }
        if !word.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            || matches!(word, "this" | "self")
            || &t[i - 1] == "." && t.pos(i) == t.pos(i - 1) + 1
        {
            continue;
        }
        let j = dotted(t, i);
        if j == 0
            || !t[j].starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || s.text[t.pos(j)..].starts_with('`')
            || &t[i + 1] == "?" && t.pos(i + 2) > t.pos(i + 1) + 1
        {
            continue;
        }
        let Some(binding) = variables
            .iter()
            .filter(|b| b.name == word && b.range.contains(&i))
            .max_by_key(|b| {
                (
                    usize::MAX - b.range.len(),
                    b.priority,
                    b.at <= i,
                    usize::MAX - b.at.abs_diff(i),
                )
            })
        else {
            stats.member_skipped += 1;
            continue;
        };
        let (owner, typ) = binding.typ.rsplit_once('.').unwrap_or(("", &binding.typ));
        let decl = scope
            .scoped(&binding.typ, &sample.namespace(i))
            .or_else(|| scope.lookup(typ).filter(|d| d.bases.contains(owner)));
        let Some(d) = decl.filter(|d| !d.members.is_empty() || d.kind == "class") else {
            stats.member_skipped += 1;
            continue;
        };
        let member = &t[j];
        let static_member = d.provided.contains(&(member.into(), "static property"));
        let parents = scope.ancestors(d);
        let mut valid = d.members.contains(member)
            || d.cases.contains(member)
            || !static_member && UNIVERSAL_MEMBERS.contains(&member)
            || parents.iter().any(|p| {
                (!static_member || p.kind != "protocol") && p.members.contains(member)
                    || p.defaults.iter().any(|(name, _)| name == member)
            });
        if !valid && s.language == "kotlin" && (t.call(j) != 0 || &t[j + 1] == "{") {
            valid = scope.extension(typ, member, &s.file)
                || sample.decls.iter().any(|d| {
                    d.receiver == typ
                        && d.name == member
                        && (d.start == 0 || d.start < i && i < d.end)
                });
        }
        if !valid && s.language == "swift" && member == "environment" && &t[j + 1] == "(" {
            valid = d.bases.contains("View") || parents.iter().any(|p| p.bases.contains("View"));
        }
        if !valid {
            if member.contains("Placeholder") || d.namespace.is_empty() && !d.concrete {
                stats.member_skipped += 1;
                continue;
            }
            errors.push(Finding::at(
                s,
                t.physical(j),
                "K3",
                member,
                format!("{word}.{member} ({typ}) does not name `{member}`"),
            ));
        }
        stats.member_checked += 1;
    }
}
