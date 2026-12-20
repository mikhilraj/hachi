use super::lexer::{Kind, Tokens};
use super::receiver;
use boundaries_domain::android::config;

pub(super) struct Edge<'a> {
    pub line: usize,
    pub cfg: &'a str,
    pub project: String,
    pub constraint: bool,
}

// A complete literal, optionally grouped. A project target must never come
// from a fragment of a conditional, string concatenation, or function call.
fn path<'a>(t: &Tokens<'a>, mut open: usize) -> Option<&'a str> {
    let mut args = t.args(open);
    if let Some((first, end)) = args.next()
        && args.next().is_none()
    {
        if t.word(first) == "mapOf" && t.word(first + 1) == "(" && t.next(first + 1) == end {
            open = first + 1;
        } else if t.word(first) == "[" && t.next(first) == end {
            open = first;
        }
    }
    let mut path = None;
    let mut configuration = false;
    for (mut start, end) in t.args(open) {
        let key = if matches!(t.text(start), "path" | "configuration")
            && matches!(t.word(start + 1), "=" | ":" | "to")
        {
            start += 2;
            t.text(start - 2)
        } else if path.is_some() {
            "configuration"
        } else {
            "path"
        };
        let (i, stop) = t.strip(start, end);
        if stop != i + 1 {
            return None;
        }
        if key == "configuration" {
            if configuration || t.items[i].kind == Kind::Symbol {
                return None;
            }
            configuration = true;
        } else {
            let name = t.literal(i)?;
            if path.is_some()
                || !name.starts_with(':')
                || name[1..].split(':').any(str::is_empty)
                || name.contains(['$', '\\'])
                || name.chars().any(char::is_control)
            {
                return None;
            }
            path = Some(name);
        }
    }
    path
}

// Gradle turns a hyphenated project name into a camel-case accessor. Only
// resolve project roots owned by the Android registry, never library aliases.
fn accessor(t: &Tokens<'_>, i: usize) -> Option<String> {
    if !matches!(
        t.word(i + 2),
        "app" | "feature" | "core" | "sdk" | "wear" | "graphics" | "baselineprofile"
    ) {
        return None;
    }
    let mut name = String::new();
    let mut j = i;
    while t.word(j + 1) == "." && t.items.get(j + 2).is_some_and(|x| x.kind == Kind::Word) {
        let segment = t.word(j + 2);
        if matches!(
            segment,
            "dependencyProject" | "get" | "map" | "also" | "apply" | "let"
        ) || t.word(j + 3) == "("
        {
            break;
        }
        name.push(':');
        for c in segment.chars() {
            if c.is_ascii_uppercase() {
                name.push('-');
            }
            name.push(c.to_ascii_lowercase());
        }
        j += 2;
    }
    (!name.is_empty()).then_some(name)
}

fn statement_start(t: &Tokens<'_>, end: usize) -> usize {
    let mut i = end;
    while i > 0 {
        let before = t.word(i - 1);
        if matches!(before, "{" | "}" | ";") {
            break;
        }
        if t.newline(i)
            && !matches!(before, "," | "." | "?." | "=")
            && !matches!(t.word(i), "," | "." | "?.")
        {
            break;
        }
        i = t.pair(i - 1).unwrap_or(i - 1).min(i - 1);
    }
    i
}

fn outer_config<'a>(t: &Tokens<'a>, open: usize, at: usize) -> Option<&'a str> {
    let mut i = statement_start(t, open);
    if i >= open {
        return None;
    }
    if matches!(t.word(i), "project" | "this") && t.word(i + 1) == "." {
        i += 2;
    }
    if t.word(i) == "dependencies" && t.word(i + 1) == "." && t.word(i + 2) == "add" {
        i += 2;
    }
    let cfg = t.text(i);
    if cfg == "add" {
        let j = if t.word(i + 1) == "(" { i + 2 } else { i + 1 };
        if j + 1 >= at || t.word(j + 1) != "," {
            return None;
        }
        if !t.kotlin && j + 2 < at && config::configuration(t.text(j + 2)) {
            return None;
        }
        return t.literal(j);
    }
    if !config::configuration(cfg) || i >= open {
        return None;
    }
    // Parenthesis-free Groovy calls can have an intervening modifier.
    if i + 1 != open
        && (t.kotlin
            || t.top(i + 1, open).any(|k| {
                (t.items[k].kind == Kind::Symbol && !matches!(t.word(k), "." | "?." | "!!" | "("))
                    || config::configuration(t.text(k))
            }))
    {
        return None;
    }
    Some(cfg)
}

pub(super) fn scope<'a>(t: &Tokens<'a>, at: usize) -> (&'a str, bool) {
    let mut group = t.parent(at);
    let mut opens = Vec::new();
    let mut constraint = false;
    while let Some(open) = group {
        match t.word(open) {
            "(" => opens.push(open),
            "{" if open > 0 => {
                let mut head = open - 1;
                if t.word(head) == ")" {
                    head = t.pair(head).unwrap_or(0).saturating_sub(1);
                }
                constraint |= t.word(head) == "constraints";
            }
            _ => {}
        }
        group = t.parent(open);
    }
    let first = opens.pop().unwrap_or(at);
    let cfg = outer_config(t, first, at).unwrap_or("?");
    if cfg != "?" {
        let nested = opens
            .into_iter()
            .any(|open| receiver::invokes(t, first + 1, open));
        let command = !t.kotlin
            && (first + 1..at).any(|i| {
                config::configuration(t.text(i))
                    && (matches!(t.word(i + 1), "project" | "projects")
                        || (t.word(i) == "add" && t.literal(i + 1).is_some()))
            });
        if nested || command {
            return ("?", constraint);
        }
    }
    (cfg, constraint)
}

pub(super) fn extract<'a>(t: &Tokens<'a>, report: &mut impl FnMut(usize, String)) -> Vec<Edge<'a>> {
    let mut result = Vec::new();
    for (i, token) in t.items.iter().enumerate() {
        if token.kind != Kind::Word {
            continue;
        }
        let project = match (token.text, t.word(i + 1)) {
            ("project", "(") => {
                if t.pair(i + 1).is_none() {
                    report(token.line,"cannot parse project(...): the call has no closing parenthesis (fail closed)".to_owned());
                    continue;
                }
                let Some(p) = path(t, i + 1) else {
                    report(
                        token.line,
                        "cannot derive the project(...) target; fail closed".to_owned(),
                    );
                    continue;
                };
                p.to_owned()
            }
            ("projects", ".") => {
                let Some(p) = accessor(t, i) else { continue };
                p
            }
            _ => continue,
        };
        let (cfg, constraint) = scope(t, i);
        result.push(Edge {
            line: token.line,
            cfg,
            project,
            constraint,
        });
    }
    result
}
