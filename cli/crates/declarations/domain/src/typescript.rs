//! Module-local TypeScript names and callable evidence. Keep the expression
//! behind a field until its imports and inherited members can be resolved.
mod evidence;
use crate::lexer::{Tokens, identifier};
use evidence::{expression, fields, statement_end};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

pub type Key = Vec<String>;

#[derive(Default, Clone, Debug)]
pub enum Value {
    #[default]
    Data,
    Callable,
    Ref(Key, bool),
    Object(BTreeMap<String, Value>),
    Annotated(Box<Value>, Box<Value>),
    Rest(Box<Value>, BTreeSet<String>),
    Class(usize),
}

#[derive(Default)]
pub struct Symbol {
    pub name: String,
    pub key: Key,
    pub kind: &'static str,
    pub at: usize,
    pub scope: Range<usize>,
    pub body: Range<usize>,
    pub bases: Vec<Key>,
    pub parent: Option<Key>,
    pub members: BTreeMap<String, Value>,
    pub optional: BTreeSet<String>,
    pub statics: BTreeMap<String, Value>,
    pub enumerable: BTreeSet<String>,
    pub value: Value,
    pub published: bool,
    pub abstract_type: bool,
    pub has_members: bool,
}

impl Symbol {
    pub fn qualified(&self) -> String {
        self.key.join(".")
    }
    pub fn runtime(&self) -> bool {
        !matches!(self.kind, "interface" | "type")
    }
}

#[derive(Default, Clone)]
pub struct Link {
    pub name: String,
    pub module: String,
    pub typed: bool,
}

#[derive(Default)]
pub struct Module {
    pub symbols: Vec<Symbol>,
    pub external: bool,
    pub imports: BTreeMap<String, Link>,
    pub exports: BTreeMap<String, Link>,
    pub method_names: BTreeSet<usize>,
    pub method_params: BTreeSet<usize>,
    pub signature_arrows: BTreeSet<usize>,
    pub ignored: BTreeSet<usize>,
    pub export_at: BTreeSet<usize>,
    pub default_at: BTreeSet<usize>,
    pub heritage: BTreeSet<usize>,
}

fn enclosing(t: &Tokens<'_>, i: usize) -> Range<usize> {
    let p = t.block(i);
    p..if p == 0 { t.len() } else { t.pair(p) }
}

pub fn literal(text: &str) -> Option<String> {
    if text.starts_with(['\'', '"', '\x60'])
        && text.len() > 1
        && text.ends_with(&text[..1])
        && !text.contains("${")
    {
        let mut out = String::new();
        let mut chars = text[1..text.len() - 1].chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            let escape = chars.next()?;
            if matches!(escape, 'x' | 'u') {
                let digits = if escape == 'u' && chars.clone().next() == Some('{') {
                    chars.next();
                    chars.by_ref().take_while(|&c| c != '}').collect::<String>()
                } else {
                    chars
                        .by_ref()
                        .take(if escape == 'x' { 2 } else { 4 })
                        .collect()
                };
                out.push(char::from_u32(u32::from_str_radix(&digits, 16).ok()?)?);
            } else {
                out.push(escape);
            }
        }
        return Some(out);
    }
    if text.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        let number = text.trim_end_matches('n').replace('_', "");
        let lower = number.to_ascii_lowercase();
        for (prefix, base) in [("0x", 16), ("0b", 2), ("0o", 8)] {
            if let Some(digits) = lower.strip_prefix(prefix) {
                return u128::from_str_radix(digits, base)
                    .ok()
                    .map(|v| v.to_string());
            }
        }
        return number.parse::<f64>().ok().map(|v| v.to_string());
    }
    None
}

pub fn path(t: &Tokens<'_>, i: usize) -> (Key, usize) {
    let mut key = vec![t[i].to_owned()];
    let mut j = i + 1;
    loop {
        if &t[j] == "?" && &t[j + 1] == "." {
            j += 1
        }
        if &t[j] == "." && identifier(&t[j + 1]) {
            key.push(t[j + 1].to_owned());
            j += 2;
        } else if &t[j] == "["
            && t.pair(j) == j + 2
            && let Some(name) = literal(&t[j + 1])
        {
            key.push(name);
            j += 3;
        } else {
            break;
        }
    }
    (key, j)
}

impl Module {
    pub fn lookup(&self, name: &str, pos: usize) -> Vec<&Symbol> {
        let mut selected = Vec::new();
        let mut width = usize::MAX;
        for sym in &self.symbols {
            if sym.name != name || !sym.scope.contains(&pos) || sym.scope.len() > width {
                continue;
            }
            if sym.scope.len() < width {
                selected.clear();
                width = sym.scope.len();
            }
            selected.push(sym);
        }
        selected
    }
    fn symbol(&self, t: &Tokens<'_>, i: usize, name: String, kind: &'static str) -> Symbol {
        let scope = enclosing(t, i);
        let mut key = self
            .symbols
            .iter()
            .rev()
            .find(|s| s.kind == "namespace" && s.body.contains(&i))
            .map_or_else(Vec::new, |s| s.key.clone());
        key.push(name.clone());
        let published = (1..i)
            .rev()
            .take_while(|&j| matches!(&t[j], "export" | "declare" | "abstract" | "async"))
            .any(|j| &t[j] == "export");
        Symbol {
            key,
            name,
            kind,
            at: i,
            scope,
            published,
            ..Symbol::default()
        }
    }
    fn add(&mut self, sym: Symbol) {
        if sym.published && sym.key.len() == 1 {
            self.exports.insert(
                sym.name.clone(),
                Link {
                    name: sym.name.clone(),
                    ..Link::default()
                },
            );
        }
        self.symbols.push(sym)
    }
    fn declaration(&mut self, t: &Tokens<'_>, i: usize, kind: &'static str) {
        let mut j = i + 1;
        let anonymous = kind == "class" && matches!(&t[j], "{" | "extends" | "implements" | "<");
        if !anonymous && !identifier(&t[j]) {
            return;
        }
        let name = if anonymous {
            "<anonymous class>".into()
        } else {
            t[j].into()
        };
        let mut sym = self.symbol(t, i, name, kind);
        if self
            .symbols
            .iter()
            .any(|s| s.kind == "namespace" && s.body.contains(&i) && t.prev(s.at, 1) == "declare")
        {
            sym.published = true
        }
        if !anonymous {
            j += 1
        }
        if kind == "namespace" {
            while &t[j] == "." {
                sym.key.push(t[j + 1].into());
                j += 2
            }
        }
        if &t[j] == "<" {
            j = t.after(j)
        }
        if kind == "type" {
            if &t[j] != "=" {
                return;
            }
            let end = statement_end(t, j + 1, t.len(), false);
            sym.value = expression(t, j + 1, end, true, 0);
            if let Value::Ref(key, _) = &sym.value {
                sym.bases.push(key.clone());
            }
        } else if kind == "function" {
            if &t[j] != "(" {
                return;
            }
            sym.value = Value::Callable;
        } else {
            sym.abstract_type = &t[i - 1] == "abstract";
            let mut base = false;
            let mut parent = false;
            while j < t.len() {
                match &t[j] {
                    "{" => {
                        sym.body = j..t.pair(j);
                        break;
                    }
                    ";" | "}" | "=" | ")" => return,
                    "extends" | "implements" => {
                        base = true;
                        parent = kind == "class" && &t[j] == "extends";
                    }
                    "," => base = true,
                    s if base && identifier(s) => {
                        let (key, next) = path(t, j);
                        self.heritage.insert(j);
                        if parent {
                            sym.parent = Some(key.clone());
                            parent = false;
                        }
                        sym.bases.push(key);
                        j = next;
                        base = false;
                        continue;
                    }
                    _ => {}
                }
                j = t.after(j);
            }
            if kind != "namespace" {
                fields(t, &mut sym, self, 0)
            }
            if kind == "class" {
                sym.value = Value::Class(i)
            }
        }
        if &t[i - 1] == "default" {
            self.exports.insert(
                "default".into(),
                Link {
                    name: sym.name.clone(),
                    ..Link::default()
                },
            );
        }
        if matches!(&t[i - 1], "=" | "(" | "," | ":" | "return")
            && matches!(kind, "class" | "function")
        {
            sym.scope = i..statement_end(t, i, t.len(), true);
        }
        self.add(sym);
    }
    fn links(&mut self, t: &Tokens<'_>, i: usize) {
        let export = &t[i] == "export";
        self.external |= t.block(i) == 0;
        let mut j = i + 1;
        let typed = &t[j] == "type";
        if typed {
            j += 1;
        }
        if export && &t[j] == "default" {
            j += 1;
            if !matches!(&t[j], "class" | "function" | "abstract" | "async")
                || &t[j] == "function" && &t[j + 1] == "("
            {
                let end = statement_end(t, j, t.len(), false);
                let mut sym = self.symbol(t, i, "default".into(), "const");
                sym.published = true;
                sym.value = expression(t, j, end, false, 0);
                let mut k = j;
                while matches!(&t[k], "(" | "<") {
                    k = if &t[k] == "<" { t.after(k) } else { k + 1 };
                }
                if identifier(&t[k])
                    && (&t[k + 1] == ")"
                        || t.top(j, end).any(|v| &t[v] == "satisfies")
                        || &t[k + 1] == "as"
                        || matches!(sym.value, Value::Ref(_, _) | Value::Annotated(_, _)))
                {
                    self.default_at.insert(k);
                }
                self.add(sym);
            }
            return;
        }
        let mut links = Vec::new();
        if !export && identifier(&t[j]) {
            links.push(("default".into(), t[j].to_owned(), typed));
            j += 1;
            if &t[j] == "," {
                j += 1;
            }
        }
        if &t[j] == "*" && &t[j + 1] == "as" {
            links.push(("*".into(), t[j + 2].into(), typed));
            j += 3;
        }
        if &t[j] == "{" {
            for part in t.args(j) {
                let is_type = &t[part.start] == "type" && part.len() > 1;
                let original = part.start + usize::from(is_type);
                let alias = if &t[original + 1] == "as" {
                    original + 2
                } else {
                    original
                };
                links.push((
                    t[original].to_owned(),
                    t[alias].to_owned(),
                    typed || is_type,
                ));
                if export && &t[t.after(j)] != "from" {
                    self.export_at.insert(original);
                }
            }
            j = t.after(j);
        }
        let module = if &t[j] == "from" {
            literal(&t[j + 1]).unwrap_or_default()
        } else {
            String::new()
        };
        for (name, alias, typed) in links {
            let link = Link {
                name,
                module: module.clone(),
                typed,
            };
            if export {
                self.exports.insert(alias, link);
            } else {
                self.imports.insert(alias, link);
            }
        }
    }
    fn arguments(&mut self, t: &Tokens<'_>, open: usize) {
        let mut j = t.after(open);
        let signature = &t[j] == ":";
        if signature {
            j += 1;
            while &t[j] == "(" && &t[t.after(j)] == "=>" {
                j = t.after(j) + 1;
            }
            while j < t.len() && !matches!(&t[j], ";" | "{" | "=>" | "=" | "}" | "," | ")") {
                j = t.after(j)
            }
        }
        if &t[j] == "{" && &t[t.after(j)] == "=>" {
            j = t.after(j)
        }
        if &t[j] == "=>" {
            j += 1
        } else if !(&t[j] == "{" || signature && matches!(&t[j], ";" | "}"))
            || matches!(&t[open - 1], "if" | "for" | "while" | "switch" | "with")
        {
            return;
        }
        let end = if &t[j] == "{" {
            t.pair(j)
        } else {
            statement_end(t, j, t.len(), true)
        };
        for part in t.args(open) {
            self.binding(t, part.start, part.end, "parameter", Some(open..end));
        }
    }
    fn binding(
        &mut self,
        t: &Tokens<'_>,
        mut j: usize,
        end: usize,
        kind: &'static str,
        scope: Option<Range<usize>>,
    ) {
        while matches!(
            &t[j],
            "public" | "private" | "protected" | "readonly" | "..."
        ) {
            j += 1;
        }
        if j >= end {
            return;
        }
        let pattern = matches!(&t[j], "{" | "[");
        if !pattern && !identifier(&t[j]) {
            return;
        }
        let mut k = t.after(j);
        if matches!(&t[k], "!" | "?") {
            k += 1
        }
        let assign = t.top(k, end).find(|&i| &t[i] == "=").unwrap_or(end);
        let annotation = if &t[k] == ":" {
            expression(t, k + 1, assign, true, 0)
        } else {
            Value::Data
        };
        let value = if assign < end {
            expression(t, assign + 1, end, false, 0)
        } else {
            annotation
        };
        let mut names = Vec::new();
        if pattern {
            let mut stack = vec![(j, value)];
            while let Some((pattern, value)) = stack.pop() {
                let mut removed = BTreeSet::new();
                for (index, part) in t.args(pattern).into_iter().enumerate() {
                    let start = part.start;
                    let rest = &t[start] == "...";
                    let after = t.after(start);
                    let name = if rest {
                        start + 1
                    } else if &t[after] == ":" {
                        after + 1
                    } else {
                        start
                    };
                    let property = if &t[pattern] == "[" {
                        Some(index.to_string())
                    } else {
                        evidence::property(t, start)
                    };
                    self.ignored.insert(name);
                    let item = if rest {
                        Value::Rest(Box::new(value.clone()), removed.clone())
                    } else {
                        let key = property.unwrap_or_default();
                        removed.insert(key.clone());
                        match &value {
                            Value::Ref(path, typed) => {
                                let mut path = path.clone();
                                path.push(key);
                                Value::Ref(path, *typed)
                            }
                            Value::Object(items) => items.get(&key).cloned().unwrap_or_default(),
                            _ => Value::Data,
                        }
                    };
                    if matches!(&t[name], "{" | "[") {
                        stack.push((name, item))
                    } else if identifier(&t[name]) {
                        names.push((name, item))
                    }
                }
            }
        } else {
            names.push((j, value));
        }
        for (name, value) in names {
            let mut sym = self.symbol(t, j - 1, t[name].into(), kind);
            if &t[j - 1] == "," && kind == "const" {
                sym.published = self
                    .symbols
                    .last()
                    .is_some_and(|s| s.kind == "const" && s.published);
            }
            sym.value = value;
            if let Some(scope) = &scope {
                sym.scope = scope.clone()
            }
            self.add(sym);
        }
    }
}

// A loop-scoped binding includes the entire controlled statement. Return
// the first token outside it, including any dangling else or catch clause.
fn controlled_end(t: &Tokens<'_>, start: usize, depth: usize) -> usize {
    if depth == 64 || start >= t.len() {
        return start;
    }
    let nested = |i| controlled_end(t, i, depth + 1);
    match &t[start] {
        "{" => t.after(start),
        "for" | "while" | "if" | "with" | "switch" => {
            let header = start + 1 + usize::from(&t[start + 1] == "await");
            let end = nested(t.after(header));
            if &t[start] == "if" && &t[end] == "else" {
                nested(end + 1)
            } else {
                end
            }
        }
        "do" => {
            let end = nested(start + 1);
            if &t[end] != "while" {
                return end;
            }
            let after = t.after(end + 1);
            after + usize::from(&t[after] == ";")
        }
        "try" => {
            let mut end = t.after(start + 1);
            if &t[end] == "catch" {
                end += 1;
                if &t[end] == "(" {
                    end = t.after(end);
                }
                end = t.after(end);
            }
            if &t[end] == "finally" {
                end = t.after(end + 1);
            }
            end
        }
        _ => {
            let end = statement_end(t, start, t.len(), false);
            end + usize::from(&t[end] == ";")
        }
    }
}

pub fn parse(t: &Tokens<'_>) -> Module {
    let mut module = Module::default();
    for i in 1..t.len() {
        if &t[i - 1] == "." {
            continue;
        }
        match &t[i] {
            "import" | "export" => module.links(t, i),
            "class" => module.declaration(t, i, "class"),
            "interface" => module.declaration(t, i, "interface"),
            "enum" => module.declaration(t, i, "enum"),
            "namespace" | "module" => module.declaration(t, i, "namespace"),
            "function" => module.declaration(t, i, "function"),
            "type" => module.declaration(t, i, "type"),
            "const" | "let" | "var" if !matches!(&t[i - 1], "as" | "enum") => {
                let mut j = i + 1;
                while j < t.len() {
                    let end = statement_end(t, j, t.len(), true);
                    let p = t.parent(i);
                    let custom = if &t[i] == "var" {
                        let mut block = t.block(i);
                        while block > 0
                            && t.prev(block, 1) != "=>"
                            && !module.symbols.iter().any(|s| s.body.start == block)
                        {
                            if t.prev(block, 1) == ")"
                                && !matches!(
                                    t.prev(t.pair(block - 1), 1),
                                    "if" | "for" | "while" | "switch" | "catch"
                                )
                            {
                                break;
                            }
                            block = t.block(block);
                        }
                        Some(block..if block == 0 { t.len() } else { t.pair(block) })
                    } else if t.prev(p, 1) == "for"
                        || t.prev(p, 1) == "await" && t.prev(p, 2) == "for"
                    {
                        Some(p..controlled_end(t, t.after(p), 0))
                    } else {
                        None
                    };
                    module.binding(t, j, end, "const", custom);
                    if &t[end] != "," {
                        break;
                    }
                    j = end + 1;
                }
            }
            "=>" if identifier(&t[i - 1])
                && !(t.prev(i, 2) == ":" && t.prev(i, 3) == ")")
                && matches!(t.prev(i, 2), ":" | "async" | "=" | "," | "(" | "=>") =>
            {
                let end = if &t[i + 1] == "{" {
                    t.pair(i + 1)
                } else {
                    statement_end(t, i + 1, t.len(), true)
                };
                module.binding(t, i - 1, i, "parameter", Some(i - 1..end));
            }
            "(" if t.pair(i) > 0 => module.arguments(t, i),
            _ => {}
        }
    }
    module
}
