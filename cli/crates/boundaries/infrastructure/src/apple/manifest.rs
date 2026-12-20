//! A bounded reader for the SwiftPM manifest data forms in package_manifest.toml.
//! Permit literals, file-scope constants, concatenation and array map/flatMap.
//! Unsupported Swift expressions never invoke the package or any project code.
use crate::swift;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default)]
pub(super) struct Row {
    pub name: String,
    pub line: usize,
    pub kind: String,
    pub dependencies: Vec<Row>,
}

#[derive(Default)]
pub(super) struct Manifest {
    pub declares_package: bool,
    pub targets: Vec<Row>,
    pub products: Vec<Row>,
    pub paths: Vec<Row>,
    pub external_dependencies: bool,
    pub unresolved: bool,
}

struct Token<'a> {
    raw: &'a str,
    line: usize,
}

fn lex(mut input: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut line = 1;
    while !input.is_empty() {
        let (token, rest) = swift::next(input);
        let raw = &input[..input.len() - rest.len()];
        if !matches!(token, swift::Token::Trivia) {
            out.push(Token { raw, line });
        }
        line += raw.bytes().filter(|&b| b == b'\n').count();
        input = rest;
    }
    out
}

type Expr<'a> = &'a [Token<'a>];

/// Search only among sibling arguments or operators.
fn position(expr: Expr<'_>, matches: impl Fn(&str) -> bool) -> Option<usize> {
    let mut nesting = 0usize;
    for (i, t) in expr.iter().enumerate() {
        if nesting == 0 && matches(t.raw) {
            return Some(i);
        }
        match t.raw {
            "(" | "[" | "{" => nesting += 1,
            ")" | "]" | "}" => nesting = nesting.checked_sub(1)?,
            _ => {}
        }
    }
    None
}
fn split<'a>(mut expr: Expr<'a>, separator: &'static str) -> impl Iterator<Item = Expr<'a>> {
    std::iter::from_fn(move || {
        if expr.is_empty() {
            return None;
        }
        let end = position(expr, |s| s == separator).unwrap_or(expr.len());
        let part = &expr[..end];
        expr = expr.get(end + 1..).unwrap_or_default();
        Some(part)
    })
}
fn argument<'a>(args: Expr<'a>, label: &str) -> Option<Expr<'a>> {
    split(args, ",").find_map(|part| match part {
        [key, colon, rest @ ..] if key.raw == label && colon.raw == ":" => Some(rest),
        _ => None,
    })
}

fn literal(raw: &str) -> Option<String> {
    let raw = raw.trim_matches('#');
    let value = raw.strip_prefix('"')?.strip_suffix('"')?;
    let mut result = String::new();
    let mut rest = value;
    while let Some((plain, after)) = rest.split_once('\\') {
        result.push_str(plain);
        if let Some(unicode) = after.strip_prefix("u{") {
            let (hex, tail) = unicode.split_once('}')?;
            result.push(char::from_u32(u32::from_str_radix(hex, 16).ok()?)?);
            rest = tail;
        } else {
            let c = after.chars().next()?;
            if !matches!(c, '"' | '\\' | '/') {
                return None;
            }
            result.push(c);
            rest = &after[1..];
        }
    }
    result.push_str(rest);
    Some(result)
}

#[derive(Default)]
struct Reader<'a> {
    constants: BTreeMap<&'a str, Expr<'a>>,
    variables: Vec<(&'a str, String)>,
    remaining: usize,
}

impl<'a> Reader<'a> {
    fn name(&mut self, expr: Expr<'a>, depth: usize) -> Option<Row> {
        let mut name = String::new();
        for operand in split(expr, "+") {
            if depth >= 48 {
                return None;
            }
            self.remaining = self.remaining.checked_sub(1)?;
            let value = match operand {
                [t] if t.raw.starts_with(['"', '#']) => literal(t.raw)?,
                [t] if self.constants.contains_key(t.raw) => {
                    self.name(self.constants[t.raw], depth + 1)?.name
                }
                [t] => self
                    .variables
                    .iter()
                    .rev()
                    .find(|(s, _)| *s == t.raw)?
                    .1
                    .clone(),
                [dollar, zero] if dollar.raw == "$" && zero.raw == "0" => {
                    self.variables.last()?.1.clone()
                }
                _ => return None,
            };
            if name.len() + value.len() > 4096 {
                return None;
            }
            name.push_str(&value);
        }
        Some(Row {
            name,
            line: expr.first()?.line,
            ..Row::default()
        })
    }

    fn item(&mut self, expr: Expr<'a>, depth: usize) -> Option<Row> {
        if let [dot, kind, open, args @ .., close] = expr
            && dot.raw == "."
            && open.raw == "("
            && close.raw == ")"
        {
            let mut row = self.name(argument(args, "name")?, depth)?;
            row.kind = kind.raw.to_owned();
            if let Some(deps) = argument(args, "dependencies").or_else(|| argument(args, "targets"))
            {
                row.dependencies = self.list(deps, depth + 1)?;
            }
            return Some(row);
        }
        self.name(expr, depth)
    }

    fn list(&mut self, expr: Expr<'a>, depth: usize) -> Option<Vec<Row>> {
        if depth >= 48 || expr.is_empty() {
            return None;
        }
        self.remaining = self.remaining.checked_sub(1)?;
        let mut rows = Vec::new();
        for part in split(expr, "+") {
            match part {
                [open, items @ .., close] if open.raw == "[" && close.raw == "]" => {
                    for item in split(items, ",") {
                        rows.push(self.item(item, depth + 1)?);
                    }
                }
                [key] => rows.extend(self.list(self.constants.get(key.raw)?, depth + 1)?),
                [open, inner @ .., close] if open.raw == "(" && close.raw == ")" => {
                    rows.extend(self.list(inner, depth + 1)?)
                }
                _ => {
                    let dot = position(part, |s| s == ".")?;
                    let [op, open, closure @ .., close] = &part[dot + 1..] else {
                        return None;
                    };
                    if open.raw != "{" || close.raw != "}" || !matches!(op.raw, "map" | "flatMap") {
                        return None;
                    }
                    let (binding, body) = if let Some(end) = position(closure, |s| s == "in") {
                        (closure.first()?.raw, &closure[end + 1..])
                    } else {
                        ("$0", closure)
                    };
                    let values = self.list(&part[..dot], depth + 1)?;
                    for value in values {
                        self.variables.push((binding, value.name));
                        let expanded = if op.raw == "map" {
                            self.item(body, depth + 1).map(|item| vec![item])
                        } else {
                            self.list(body, depth + 1)
                        };
                        self.variables.pop();
                        rows.extend(expanded?);
                    }
                }
            }
        }
        Some(rows)
    }
}

pub(super) fn parse(source: &str) -> Manifest {
    let tokens = lex(source);
    let mut doc = Manifest::default();
    let mut reader = Reader {
        remaining: 100_000,
        ..Reader::default()
    };
    for (i, t) in tokens.iter().enumerate() {
        if t.raw == "let"
            && let [name, equal, rest @ ..] = &tokens[i + 1..]
            && equal.raw == "="
        {
            let end = position(rest, |s| matches!(s, "let" | "var" | ";")).unwrap_or(rest.len());
            reader.constants.insert(name.raw, &rest[..end]);
        }
    }
    let mut package = false;
    for (i, t) in tokens.iter().enumerate() {
        if matches!(t.raw, "let" | "var") && tokens.get(i + 1).is_some_and(|t| t.raw == "package") {
            doc.declares_package = true;
        }
        if t.raw == "path" && tokens.get(i + 1).is_some_and(|t| t.raw == ":") {
            let rest = &tokens[i + 2..];
            let end = position(rest, |s| matches!(s, "," | ")")).unwrap_or(rest.len());
            if let Some(path) = reader.name(&rest[..end], 0) {
                doc.paths.push(path);
            }
        }
        if t.raw == "package" && i > 0 && tokens[i - 1].raw == "." {
            doc.external_dependencies = true;
        }
        if t.raw != "Package" || tokens.get(i + 1).is_none_or(|t| t.raw != "(") {
            continue;
        }
        doc.declares_package = true;
        let rest = &tokens[i + 2..];
        let Some(end) = position(rest, |s| s == ")") else {
            doc.unresolved = true;
            continue;
        };
        let args = &rest[..end];
        if package {
            doc.unresolved = true;
        }
        package = true;
        if let Some(deps) = argument(args, "dependencies") {
            doc.external_dependencies |= reader.list(deps, 0).is_none_or(|v| !v.is_empty());
        }
        for (label, rows) in [
            ("targets", &mut doc.targets),
            ("products", &mut doc.products),
        ] {
            if let Some(expr) = argument(args, label) {
                if let Some(values) = reader.list(expr, 0) {
                    *rows = values;
                } else {
                    doc.unresolved = true;
                }
            }
        }
    }
    doc
}
