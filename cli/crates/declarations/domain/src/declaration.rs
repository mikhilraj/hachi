//! Recognize declaration headers separately from their bodies. The index keeps
//! the owning type so equal leaf names in different scopes do not merge.
use crate::{
    lexer::{Tokens, identifier, upper},
    model::{Member, Names},
};
use std::collections::BTreeSet;

#[derive(Default, Clone)]
pub struct Declaration {
    pub name: String,
    pub kind: &'static str,
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub namespace: String,
    pub bases: Names,
    pub base_sites: Vec<usize>,
    pub members: Names,
    pub cases: Names,
    pub provided: BTreeSet<Member>,
    pub required: BTreeSet<Member>,
    pub defaults: BTreeSet<Member>,
    pub labels: Names,
    pub constructor: bool,
    pub exported: bool,
    pub abstract_type: bool,
    pub concrete: bool,
    pub complete: bool,
    pub receiver: String,
}

impl Declaration {
    pub fn qualified(&self) -> String {
        if self.namespace.is_empty() {
            self.name.clone()
        } else {
            format!("{}.{}", self.namespace, self.name)
        }
    }
    pub fn protocol(&self) -> bool {
        matches!(self.kind, "protocol" | "interface")
    }
    pub fn merge(&mut self, other: &Self) {
        if other.kind != "extension" {
            if self.kind == "extension" {
                self.kind = other.kind;
                self.exported = other.exported;
                self.line = other.line;
            }
            self.exported |= other.exported;
        }
        self.complete |= other.complete;
        self.concrete |= other.concrete;
        self.constructor |= other.constructor;
        self.bases.extend(other.bases.iter().cloned());
        self.members.extend(other.members.iter().cloned());
        self.cases.extend(other.cases.iter().cloned());
        self.provided.extend(other.provided.iter().cloned());
        self.required.extend(other.required.iter().cloned());
        self.defaults.extend(other.defaults.iter().cloned());
        self.labels.extend(other.labels.iter().cloned());
    }
}

pub fn path(t: &Tokens<'_>, i: usize) -> (String, usize) {
    let mut name = t[i].to_owned();
    let mut end = i;
    while &t[end + 1] == "." && upper(&t[end + 2]) {
        end += 2;
        name.push('.');
        name.push_str(&t[end]);
    }
    (name, end)
}

fn modifier(t: &Tokens<'_>, i: usize, wanted: &[&str]) -> bool {
    let mut j = i - 1;
    while j > 0 {
        let word = &t[j];
        if wanted.contains(&word) {
            return true;
        }
        if matches!(word, ")" | "]" | ">") && t.pair(j) > 0 {
            j = t.pair(j) - 1;
            continue;
        }
        if word == "@" {
            j -= 1;
            continue;
        }
        if j >= 2 && matches!(&t[j - 1], "." | ":") {
            j -= 2;
            continue;
        }
        if &t[j - 1] == "@" {
            j -= 2;
            continue;
        }
        if !matches!(
            word,
            "private"
                | "fileprivate"
                | "public"
                | "package"
                | "open"
                | "protected"
                | "internal"
                | "final"
                | "abstract"
                | "sealed"
                | "data"
                | "enum"
                | "annotation"
                | "value"
                | "inline"
                | "infix"
                | "operator"
                | "suspend"
                | "tailrec"
                | "external"
                | "override"
                | "expect"
                | "actual"
                | "fun"
                | "companion"
                | "inner"
                | "indirect"
                | "distributed"
                | "nonisolated"
                | "mutating"
                | "weak"
                | "lazy"
                | "readonly"
                | "async"
                | "export"
                | "default"
                | "static"
        ) {
            break;
        }
        j -= 1;
    }
    false
}

pub fn annotation_end(t: &Tokens<'_>, mut j: usize) -> usize {
    while &t[j] == "@" {
        j += 1;
        if &t[j + 1] == ":" {
            j += 2;
        }
        if &t[j] == "[" {
            j = t.after(j);
            continue;
        }
        while &t[j + 1] == "." {
            j += 2;
        }
        j += 1;
        if &t[j] == "<" {
            j = t.after(j)
        }
        if &t[j] == "(" && !matches!(&t[t.after(j)], "." | "?") {
            j = t.after(j)
        }
    }
    j
}

pub fn callable(t: &Tokens<'_>, i: usize) -> (usize, usize) {
    let mut j = i + 1;
    if &t[j] == "<" {
        j = t.after(j)
    }
    j = annotation_end(t, j);
    let mut receiver = 0;
    if &t[j] == "(" {
        let mut k = t.after(j);
        if &t[k] == "?" {
            k += 1;
        }
        if &t[k] == "." {
            j = k + 1;
        }
    }
    while identifier(&t[j]) {
        let mut next = j + 1;
        if &t[next] == "<" {
            next = t.after(next)
        }
        if &t[next] == "?" {
            next += 1
        }
        if &t[next] != "." {
            break;
        }
        receiver = j;
        j = next + 1;
    }
    (j, receiver)
}

fn params(t: &Tokens<'_>, d: &mut Declaration, open: usize, primary: bool) {
    d.constructor = true;
    for range in t.args(open) {
        let Some(colon) = t.top(range.start, range.end).find(|&j| &t[j] == ":") else {
            continue;
        };
        let name = &t[colon - 1];
        if !identifier(name) {
            continue;
        }
        if t.lang == "swift" {
            let label =
                if colon >= range.start + 2 && identifier(&t[colon - 2]) && t.prev(colon, 3) != "@"
                {
                    &t[colon - 2]
                } else {
                    name
                };
            if label != "_" {
                d.labels.insert(label.into());
            }
        } else {
            if (range.start..colon).any(|k| &t[k] == "open") {
                continue;
            }
            d.labels.insert(name.into());
            if primary && (range.start..colon).any(|k| matches!(&t[k], "val" | "var")) {
                d.members.insert(name.into());
                d.provided.insert((name.into(), "property"));
            }
        }
    }
}

fn header(t: &Tokens<'_>, d: &mut Declaration, mut j: usize) {
    if matches!(d.kind, "typealias" | "type") {
        if &t[j] == "=" && upper(&t[j + 1]) {
            d.bases.insert(path(t, j + 1).0);
        }
        return;
    }
    let mut inheritance = false;
    let mut want_base = false;
    while j < t.len() {
        let word = &t[j];
        if word == "{" {
            d.start = j;
            d.end = t.pair(j);
            if d.end == 0 {
                d.end = t.len()
            }
            break;
        }
        if matches!(word, ";" | "}" | ")" | "=") {
            break;
        }
        if t.lang == "kotlin"
            && t.line(j) > t.line(j - 1)
            && !matches!(word, ":" | "," | "where" | "constructor" | "@")
            && !matches!(&t[j - 1], ":" | "," | "where")
        {
            break;
        }
        if t.lang == "kotlin" && word == "@" {
            j = annotation_end(t, j);
            continue;
        }
        if t.lang == "kotlin"
            && word == "("
            && !inheritance
            && !d.constructor
            && t.prev(j, 2) != "@"
        {
            params(t, d, j, true)
        }
        if word == "where" {
            want_base = false;
        }
        if matches!(word, "extends" | "implements") || word == ":" || word == "," && inheritance {
            inheritance = true;
            want_base = true;
        } else if want_base && matches!(t.lang, "swift" | "kotlin") && !upper(word) {
            want_base = false
        } else if want_base && upper(word) {
            let (base, last) = path(t, j);
            if base != d.name {
                d.bases.insert(base);
                d.base_sites.push(j);
            }
            want_base = false;
            j = last;
        }
        j = t.after(j);
    }
}

fn swift_kotlin_members(t: &Tokens<'_>, d: &mut Declaration) {
    let swift = t.lang == "swift";
    let mut implicit = Names::new();
    for i in t.top(d.start + 1, d.end) {
        let word = &t[i];
        if word == "case" && d.kind == "enum" {
            for j in t
                .top(i + 1, d.end)
                .take_while(|&j| t.line(j) == t.line(i) && &t[j] != ";")
            {
                if (&t[j - 1] == "," || j == i + 1) && identifier(&t[j]) {
                    d.members.insert(t[j].into());
                    d.cases.insert(t[j].into());
                }
            }
        }
        if matches!(word, "init" | "constructor") && &t[i - 1] != "." {
            let mut j = i + 1;
            if matches!(&t[j], "!" | "?") {
                j += 1
            }
            if &t[j] == "<" {
                j = t.after(j)
            }
            if &t[j] == "(" {
                params(t, d, j, false);
                if swift {
                    d.members.insert("init".into());
                    let member = ("init".to_owned(), "method");
                    if d.protocol() {
                        d.required.insert(member.clone());
                    }
                    d.provided.insert(member);
                }
            }
        }
        let method = matches!(word, "func" | "fun");
        if !method && !matches!(word, "var" | "val" | "let") {
            continue;
        }
        let key = if method && &t[i + 1] == "<" {
            t.after(i + 1)
        } else {
            i + 1
        };
        if !identifier(&t[key]) {
            continue;
        }
        let name = &t[key];
        let static_member = swift && modifier(t, i, &["static", "class"]);
        let kind = match (static_member, method) {
            (true, true) => "static method",
            (true, false) => "static property",
            (false, true) => "method",
            (false, false) => "property",
        };
        let member = (name.to_owned(), kind);
        let mut defaulted = false;
        let mut computed = false;
        for j in t.top(key + 1, d.end) {
            if t.line(j) > t.line(j - 1) && &t[j - 1] != ":" && !matches!(&t[j], "{" | "=" | "get")
            {
                break;
            }
            match &t[j] {
                ";" => break,
                "=" | "get" => {
                    defaulted = true;
                    break;
                }
                "{" => {
                    computed = !matches!(&t[j + 1], "willSet" | "didSet");
                    break;
                }
                _ => {}
            }
        }
        if !static_member {
            d.members.insert(name.into());
        }
        if d.protocol() || !swift && modifier(t, i, &["abstract"]) {
            d.required.insert(member.clone());
            if !swift && (defaulted || computed) {
                d.defaults.insert(member.clone());
            }
        }
        if !modifier(t, i, &["abstract"]) {
            d.provided.insert(member);
        }
        if !static_member && !method && !computed && (!defaulted || word == "var") {
            implicit.insert(name.into());
        }
    }
    if swift && d.kind == "extension" {
        d.defaults = d.provided.clone();
    }
    if swift && d.kind == "struct" && !d.constructor {
        d.labels = implicit;
        d.constructor = true;
        d.members.insert("init".into());
        d.provided.insert(("init".into(), "method"));
    }
}

fn kind(t: &Tokens<'_>, i: usize) -> Option<&'static str> {
    Some(match (t.lang, &t[i]) {
        ("swift" | "kotlin" | "cpp" | "python" | "c", "class") => "class",
        ("swift" | "rust" | "cpp" | "c" | "goose", "struct") => "struct",
        ("swift" | "rust" | "cpp" | "c" | "goose", "enum") => "enum",
        ("swift", "actor") => "actor",
        ("swift", "protocol") => "protocol",
        ("swift", "extension") => "extension",
        ("kotlin", "interface") => "interface",
        ("kotlin", "object") => "object",
        ("kotlin", "fun") => "fun",
        ("swift" | "kotlin", "typealias") => "typealias",
        ("rust" | "goose" | "python", "type") | ("cpp", "using") => "type",
        ("rust", "trait") => "trait",
        ("c" | "cpp" | "rust", "union") => "union",
        _ => return None,
    })
}

pub fn declarations(t: &Tokens<'_>) -> Vec<Declaration> {
    let mut out = Vec::<Declaration>::new();
    for i in 1..t.len() {
        let alias = t.lang == "python"
            && upper(&t[i])
            && (&t[i + 1] == ":" && &t[i + 2] == "TypeAlias"
                || &t[i + 1] == "="
                    && (matches!(
                        &t[i + 2],
                        "TypeVar" | "ParamSpec" | "TypeVarTuple" | "NewType"
                    ) || &t[i + 3] == "["));
        let mut j = i + 1;
        let kind = if alias {
            j = i;
            "type"
        } else if let Some(kind) = kind(t, i) {
            kind
        } else {
            continue;
        };
        if &t[i - 1] == "." || t.lang == "swift" && t.prev(i, 1) == "import" {
            continue;
        }
        if t.lang == "cpp" && kind == "class" && matches!(&t[i - 1], "enum" | "<" | ",") {
            continue;
        }
        if t.lang == "cpp"
            && identifier(&t[j + 1])
            && (&t[j] == "class"
                || t[j].ends_with("_API")
                || t[j].ends_with("_EXPORT")
                || t[j].ends_with("_PUBLIC"))
        {
            j += 1
        }
        let mut receiver = 0;
        if kind == "fun" {
            (j, receiver) = callable(t, i);
        }
        if !upper(&t[j])
            && receiver == 0
            && !(t.lang == "kotlin" && t.source.text[t.pos(j)..].starts_with('`'))
        {
            continue;
        }
        if t[j].contains("Placeholder") && t.lang != "kotlin" {
            continue;
        }
        let (name, end) = if t.lang == "swift" {
            path(t, j)
        } else {
            (t[j].into(), j)
        };
        let mut d = Declaration {
            name,
            kind,
            line: if t.lang == "python" {
                t.source.line
            } else {
                t.physical(i)
            },
            exported: !matches!(t.lang, "swift" | "kotlin")
                || !modifier(t, i, &["private", "fileprivate"]),
            complete: !t.source.excerpt,
            concrete: !t.source.body,
            abstract_type: modifier(t, i, &["abstract", "sealed"]),
            ..Declaration::default()
        };
        if matches!(t.lang, "swift" | "kotlin")
            && kind != "fun"
            && let Some(outer) = out.iter().rev().find(|v| v.start < i && i < v.end)
        {
            d.namespace = outer.qualified();
        }
        if kind == "fun" {
            if receiver != 0 {
                d.receiver = t[receiver].into();
                d.start = t.block(i);
                d.end = t.pair(d.start);
            }
        } else if !matches!(kind, "const" | "function") && t.lang != "python" {
            header(t, &mut d, end + 1);
            if matches!(t.lang, "swift" | "kotlin") {
                swift_kotlin_members(t, &mut d)
            }
            if t.lang == "rust" && kind == "enum" {
                for k in t.top(d.start + 1, d.end) {
                    if upper(&t[k]) && matches!(&t[k - 1], "{" | "," | "]") {
                        d.cases.insert(t[k].into());
                    }
                }
            }
        }
        out.push(d);
    }
    out.retain(|v| !v.name.contains("Placeholder"));
    out
}
