//! Tokens carry matching delimiters and enclosing groups so DSL readers can
//! distinguish direct arguments from strings, nested calls and lambda bodies.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Word,
    String(usize),
    Symbol,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Token<'a> {
    pub text: &'a str,
    pub kind: Kind,
    pub line: usize,
    pub parent: Option<usize>,
    pub pair: Option<usize>,
}

pub(super) struct Tokens<'a> {
    pub items: Vec<Token<'a>>,
    pub kotlin: bool,
    pub errors: Vec<(usize, &'static str)>,
}

impl<'a> Tokens<'a> {
    pub fn text(&self, i: usize) -> &'a str {
        self.items.get(i).map_or("", |t| t.text)
    }
    pub fn word(&self, i: usize) -> &'a str {
        self.items.get(i).map_or("", |t| match t.kind {
            Kind::String(_) => "\"",
            Kind::Word | Kind::Symbol => t.text,
        })
    }
    pub fn literal(&self, i: usize) -> Option<&'a str> {
        self.items
            .get(i)
            .and_then(|t| matches!(t.kind, Kind::String(_)).then_some(t.text))
    }
    pub fn parent(&self, i: usize) -> Option<usize> {
        self.items.get(i)?.parent
    }
    pub fn pair(&self, i: usize) -> Option<usize> {
        self.items.get(i)?.pair
    }
    pub fn next(&self, i: usize) -> usize {
        self.pair(i).unwrap_or(i).max(i) + 1
    }
    pub fn top(&self, start: usize, end: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors((start < end).then_some(start), move |&i| {
            let next = self.next(i);
            (next < end).then_some(next)
        })
    }
    pub fn args(&self, open: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
        let stop = self.pair(open).unwrap_or(open);
        let mut start = open + 1;
        self.top(start, stop)
            .filter(|&i| self.word(i) == ",")
            .chain([stop])
            .map(move |end| {
                let i = start;
                start = end + 1;
                (i, end)
            })
            .filter(move |&(i, _)| i < stop)
    }
    pub fn strip(&self, mut start: usize, mut end: usize) -> (usize, usize) {
        while start < end && self.word(start) == "(" && self.pair(start) == Some(end - 1) {
            start += 1;
            end -= 1;
        }
        (start, end)
    }
    pub fn newline(&self, i: usize) -> bool {
        i > 0 && i < self.items.len() && self.items[i].line > self.items[i - 1].line
    }
}

fn comment(mut s: &str, kotlin: bool) -> Option<&str> {
    let mut depth = 1;
    while let Some(i) = s.find(['/', '*']) {
        s = &s[i..];
        if s.starts_with("*/") {
            depth -= 1;
            if depth == 0 {
                return Some(&s[2..]);
            }
            s = &s[2..];
        } else if kotlin && s.starts_with("/*") {
            depth += 1;
            s = &s[2..];
        } else {
            s = &s[1..];
        }
    }
    None
}

fn delimiter(s: &str, kotlin: bool) -> Option<(&str, usize)> {
    let body = s.trim_start_matches('$');
    let dollars = s.len() - body.len();
    let quote = match body.as_bytes().first()? {
        b'"' if body.starts_with("\"\"\"") => "\"\"\"",
        b'"' => "\"",
        b'\'' if dollars == 0 && !kotlin && body.starts_with("'''") => "'''",
        b'\'' if dollars == 0 => "'",
        b'`' if dollars == 0 => "`",
        _ => return None,
    };
    Some((quote, dollars))
}

// Interpolation bodies can contain nested literals, comments, and balanced braces.
// Keep the stack on the heap and never treat contents as project declarations.
fn quoted<'a>(s: &'a str, kotlin: bool, delim: &str, prefix: usize) -> Option<(&'a str, &'a str)> {
    let body = &s[delim.len() + prefix..];
    let mut rest = body;
    let mut quote = delim;
    let mut threshold = prefix.max(1);
    let mut braces = 0;
    let mut stack = Vec::new();
    while !rest.is_empty() {
        if braces > 0 {
            if rest.starts_with("//") {
                rest = &rest[rest.find(['\n', '\r'])?..];
                continue;
            }
            if let Some(next) = rest.strip_prefix("/*") {
                rest = comment(next, kotlin)?;
                continue;
            }
            if let Some((inner, dollars)) = delimiter(rest, kotlin) {
                stack.push((quote, threshold, braces));
                quote = inner;
                threshold = dollars.max(1);
                braces = 0;
                rest = &rest[inner.len() + dollars..];
                continue;
            }
            if rest.starts_with('{') {
                braces += 1;
            }
            if rest.starts_with('}') {
                braces -= 1;
            }
        } else if rest.starts_with(quote) {
            if kotlin && quote.len() == 3 {
                rest = &rest[rest.len() - rest.trim_start_matches('"').len() - 3..];
            }
            let after = &rest[quote.len()..];
            if let Some(saved) = stack.pop() {
                (quote, threshold, braces) = saved;
                rest = after;
                continue;
            }
            return Some((&body[..body.len() - rest.len()], after));
        } else if rest.starts_with('\\') && quote != "`" && !(kotlin && quote.len() == 3) {
            rest = &rest[1..];
        } else if rest.starts_with('$') && quote.starts_with('"') {
            let tail = rest.trim_start_matches('$');
            if rest.len() - tail.len() >= threshold && tail.starts_with('{') {
                braces = 1;
                rest = &tail[1..];
            } else {
                rest = tail;
            }
            continue;
        }
        rest = &rest[rest.chars().next()?.len_utf8()..];
    }
    None
}

pub(super) fn lex(mut s: &str, kotlin: bool) -> Tokens<'_> {
    let mut t = Tokens {
        items: Vec::new(),
        kotlin,
        errors: Vec::new(),
    };
    let mut line = 1;
    let mut stack = Vec::new();
    while let Some(c) = s.chars().next() {
        let input = s;
        let mut token = None;
        if c.is_whitespace() {
            s = s.trim_start();
        } else if s.starts_with("//") {
            s = s.trim_start_matches(|c| c != '\n' && c != '\r');
        } else if let Some(rest) = s.strip_prefix("/*") {
            let Some(after) = comment(rest, kotlin) else {
                t.errors.push((line, "unclosed Gradle comment"));
                break;
            };
            s = after;
        } else if let Some((quote, dollars)) = delimiter(s, kotlin) {
            let Some((text, rest)) = quoted(s, kotlin, quote, dollars) else {
                t.errors
                    .push((line, "unclosed Gradle string or identifier"));
                break;
            };
            let kind = if quote == "`" {
                Kind::Word
            } else {
                Kind::String(dollars.max(1))
            };
            token = Some((kind, text));
            s = rest;
        } else if c.is_alphanumeric() || c == '_' || c == '$' {
            s = s.trim_start_matches(|ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$');
            token = Some((Kind::Word, &input[..input.len() - s.len()]));
        } else {
            let op = [
                "===", "!==", "->", "?:", "?.", "!!", "::", "&&", "||", "==", "!=", "<=", ">=",
            ]
            .into_iter()
            .find(|op| s.starts_with(op))
            .unwrap_or(&s[..c.len_utf8()]);
            s = &s[op.len()..];
            token = Some((Kind::Symbol, op));
        }
        if let Some((kind, text)) = token {
            let idx = t.items.len();
            t.items.push(Token {
                text,
                kind,
                line,
                parent: stack.last().copied(),
                pair: None,
            });
            if kind == Kind::Symbol {
                match text {
                    "(" | "[" | "{" => stack.push(idx),
                    ")" | "]" | "}" => {
                        if let Some(&open) = stack.last()
                            && matches!((t.word(open), text), ("(", ")") | ("[", "]") | ("{", "}"))
                        {
                            stack.pop();
                            t.items[open].pair = Some(idx);
                            t.items[idx].pair = Some(open);
                        } else {
                            t.errors
                                .push((line, "mismatched delimiter in Gradle script"));
                        }
                    }
                    _ => {}
                }
            }
        }
        line += input.as_bytes()[..input.len() - s.len()]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
    }
    if let Some(&i) = stack.last() {
        t.errors
            .push((t.items[i].line, "unclosed delimiter in Gradle script"));
    }
    t
}
