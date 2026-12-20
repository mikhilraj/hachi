//! Recognize explicit settings includes and the two nested moduleLayers loops.
//! Literal text found in an unrelated call or a shadowed variable grants no access.
use super::lexer::{Kind, Tokens};
use std::collections::BTreeSet;

fn after_types(t: &Tokens<'_>, mut i: usize) -> Option<usize> {
    if t.word(i) != "<" {
        return Some(i);
    }
    let mut depth = 0;
    while let Some(token) = t.items.get(i) {
        match t.word(i) {
            "<" => depth += 1,
            ">" => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            "," | "." | "?" | "*" => {}
            _ if token.kind == Kind::Word => {}
            _ => return None,
        }
        i += 1;
    }
    None
}

fn map(t: &Tokens<'_>, mut i: usize) -> Option<usize> {
    if t.word(i) == ":" {
        i += 1;
        while t.word(i + 1) == "." {
            i += 2
        }
        i = after_types(t, i + 1)?;
    }
    if t.word(i) != "=" || t.word(i + 1) != "mapOf" {
        return None;
    }
    let open = after_types(t, i + 2)?;
    let next = t.pair(open)? + 1;
    (t.word(open) == "(" && !matches!(t.word(next), "." | "?." | "?" | "+" | "-")).then_some(open)
}

fn list(t: &Tokens<'_>, i: usize, end: usize) -> Option<usize> {
    if t.word(i) != "listOf" {
        return None;
    }
    let open = after_types(t, i + 1)?;
    (t.word(open) == "(" && t.next(open) == end).then_some(open)
}

fn read_map(t: &Tokens<'_>, open: usize, apis: &mut BTreeSet<String>) {
    for (i, end) in t.args(open) {
        let Some(key) = t
            .literal(i)
            .filter(|k| !k.is_empty() && !k.contains(['$', ':', '\\']))
        else {
            continue;
        };
        if t.word(i + 1) != "to" {
            continue;
        }
        let project = format!(":sdk:{key}:api");
        if list(t, i + 2, end).is_some_and(|args| {
            t.args(args)
                .any(|(j, last)| last == j + 1 && t.literal(j) == Some("api"))
        }) {
            apis.insert(project);
        } else {
            apis.remove(&project);
        }
    }
}

fn shadows(t: &Tokens<'_>, scope: usize, at: usize, name: &str) -> bool {
    t.top(scope + 1, at).any(|i| {
        matches!(t.word(i), "val" | "var")
            && (t.word(i + 1) == name
                || (t.word(i + 1) == "(" && t.top(i + 2, t.next(i + 1)).any(|j| t.word(j) == name)))
    })
}

fn for_each(t: &Tokens<'_>, scope: usize, name: &str) -> bool {
    scope >= 3
        && t.word(scope) == "{"
        && t.word(scope - 1) == "forEach"
        && t.word(scope - 2) == "."
        && t.word(scope - 3) == name
        && (scope == 3 || t.word(scope - 4) != ".")
}

fn expands(t: &Tokens<'_>, at: usize) -> bool {
    let Some(inner) = t.parent(at) else {
        return false;
    };
    let Some(outer) = t.parent(inner) else {
        return false;
    };
    let layers = t.word(outer + 4);
    t.parent(outer).is_none()
        && for_each(t, outer, "moduleLayers")
        && t.word(outer + 1) == "("
        && t.word(outer + 2) == "module"
        && t.word(outer + 3) == ","
        && t.word(outer + 5) == ")"
        && t.word(outer + 6) == "->"
        && for_each(t, inner, layers)
        && t.word(inner + 1) == "layer"
        && t.word(inner + 2) == "->"
        && !shadows(t, outer, inner, layers)
        && !shadows(t, outer, inner, "module")
        && !shadows(t, inner, at, "module")
        && !shadows(t, inner, at, "layer")
}

fn settings_receiver(t: &Tokens<'_>, at: usize) -> bool {
    if at > 0 && matches!(t.word(at - 1), "." | "?.") {
        if at < 2 || (at >= 3 && t.word(at - 3) == ".") {
            return false;
        }
        match t.word(at - 2) {
            "settings" => return true,
            "this" => {}
            _ => return false,
        }
    }
    let mut group = t.parent(at);
    while let Some(open) = group {
        if t.word(open) == "{" && open > 0 {
            let mut head = open - 1;
            if t.word(head) == ")" {
                head = t.pair(head).unwrap_or(0).saturating_sub(1);
            }
            if matches!(
                t.word(head),
                "fileTree"
                    | "zipTree"
                    | "tarTree"
                    | "copy"
                    | "copySpec"
                    | "from"
                    | "patternSet"
                    | "matching"
            ) {
                return false;
            }
        }
        group = t.parent(open);
    }
    true
}

pub(super) fn includes(t: &Tokens<'_>) -> Vec<(usize, String)> {
    let mut projects = Vec::new();
    let mut apis = BTreeSet::new();
    for (at, token) in t.items.iter().enumerate() {
        if token.parent.is_none()
            && matches!(t.word(at), "val" | "var")
            && t.word(at + 1) == "moduleLayers"
            && let Some(open) = map(t, at + 2)
        {
            read_map(t, open, &mut apis);
        }
        if t.word(at) != "include" || !settings_receiver(t, at) {
            continue;
        }
        let mut pending = Vec::new();
        if t.word(at + 1) == "(" {
            pending.extend(t.args(at + 1));
        } else if !t.kotlin {
            let mut i = at + 1;
            while t.literal(i).is_some() {
                pending.push((i, i + 1));
                if t.word(i + 1) != "," {
                    break;
                }
                i += 2;
            }
        }
        while let Some((start, end)) = pending.pop() {
            let (i, end) = t.strip(start, end);
            if let Some(args) = list(t, i, end) {
                pending.extend(t.args(args));
                continue;
            }
            if end != i + 1 {
                continue;
            }
            let Some(text) = t.literal(i) else { continue };
            let path = text.strip_prefix(':').unwrap_or(text);
            if path.is_empty() || path.contains(['*', '\\']) {
                continue;
            }
            if path.contains('$') {
                let Kind::String(prefix) = t.items[i].kind else {
                    continue;
                };
                let d = "$".repeat(prefix);
                if path
                    .replace("{module}", "module")
                    .replace("{layer}", "layer")
                    == format!("sdk:{d}module:{d}layer")
                    && expands(t, at)
                {
                    projects.extend(apis.iter().map(|p| (token.line, p.clone())));
                }
            } else {
                projects.push((token.line, format!(":{path}")));
            }
        }
    }
    projects
}
