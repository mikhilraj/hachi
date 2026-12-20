//! Source-preserving lexical pass. Offsets are bytes into a decoded snippet.
//! Index zero denotes an absent token, including an unmatched delimiter.
use crate::model::{Language, Snippet};
use std::ops::Index;

#[derive(Default, Clone, Copy)]
struct Token<'a, N = usize> {
    word: &'a str,
    at: N,
    line: N,
    pair: N,
    parent: N,
}

/// The cross-file index retains every sample until references are checked.
/// Use short coordinates only where the whole snippet fits. Large snippets
/// retain native-width offsets and the lexer never has to split an input.
enum Storage<'a> {
    Small(Box<[Token<'a, u16>]>),
    Wide(Box<[Token<'a>]>),
}

impl<'a> Storage<'a> {
    fn new(items: Vec<Token<'a>>, bytes: usize) -> Self {
        // Each token consumes at least one byte. Line numbers start at one
        // and cannot exceed the number of bytes plus one.
        if bytes >= u16::MAX as usize {
            return Self::Wide(items.into_boxed_slice());
        }
        Self::Small(
            items
                .into_iter()
                .map(|token| Token {
                    word: token.word,
                    at: token.at as u16,
                    line: token.line as u16,
                    pair: token.pair as u16,
                    parent: token.parent as u16,
                })
                .collect(),
        )
    }

    fn len(&self) -> usize {
        match self {
            Self::Small(items) => items.len(),
            Self::Wide(items) => items.len(),
        }
    }

    #[inline]
    fn get(&self, i: usize) -> Option<Token<'a>> {
        match self {
            Self::Small(items) => items.get(i).map(|token| Token {
                word: token.word,
                at: token.at.into(),
                line: token.line.into(),
                pair: token.pair.into(),
                parent: token.parent.into(),
            }),
            Self::Wide(items) => items.get(i).copied(),
        }
    }
}

/// Unicode character properties supplied by the syntax adapter.
#[derive(Clone, Copy)]
pub struct IdentifierRules {
    pub start: fn(char) -> bool,
    pub continuation: fn(char) -> bool,
}
pub struct Tokens<'a> {
    unicode: IdentifierRules,
    pub source: &'a Snippet,
    pub lang: Language,
    items: Storage<'a>,
}

impl Index<usize> for Tokens<'_> {
    type Output = str;
    #[inline]
    fn index(&self, i: usize) -> &str {
        self.items.get(i).map_or("", |t| t.word)
    }
}

pub fn identifier(word: &str) -> bool {
    word.starts_with(|c: char| c == '_' || c == '$' || c.is_alphabetic())
}
pub fn upper(word: &str) -> bool {
    word.trim_start_matches('$').starts_with(char::is_uppercase)
}

fn prose(text: &str) -> bool {
    if let Some(text) = text.strip_prefix('#') {
        let line = text.trim_start();
        ["Created_", "Updated_", "Reviewed_"]
            .iter()
            .any(|prefix| line.starts_with(prefix))
            || matches!(
                line.split(|c: char| !c.is_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or(""),
                "Created"
                    | "Updated"
                    | "Reviewed"
                    | "Domain_expert"
                    | "Related_tickets"
                    | "Architecture"
                    | "Bounded"
                    | "Team"
            )
    } else {
        let bytes = text.as_bytes();
        text.starts_with("Pre: ")
            || text.starts_with("Post: ")
            || (bytes[0].is_ascii_uppercase()
                && bytes.get(1).is_some_and(u8::is_ascii_digit)
                && text[1..]
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .starts_with(": "))
    }
}

fn skip_quote(text: &str, delimiter: &str, escapes: bool, interpolate: &str) -> (usize, bool) {
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if rest.starts_with(delimiter) {
            return (i + delimiter.len(), false);
        }
        if !interpolate.is_empty() && rest.starts_with(interpolate) {
            return (i + interpolate.len() - 1, true);
        }
        if escapes && rest.starts_with('\\') {
            i += 1;
        }
        i += text[i..].chars().next().map_or(0, char::len_utf8);
    }
    (i, false)
}

fn literal(text: &str, lang: &str) -> Option<(usize, bool)> {
    let bytes = text.as_bytes();
    if lang == "rust" && text.starts_with('r') {
        let hashes = bytes[1..].iter().take_while(|&&b| b == b'#').count();
        if bytes.get(1 + hashes) == Some(&b'"') {
            let end = format!("\"{}", &text[1..1 + hashes]);
            let inner = &text[hashes + 2..];
            return Some((
                inner
                    .find(&end)
                    .map_or(text.len(), |p| p + hashes + 2 + end.len()),
                false,
            ));
        }
    }
    if lang == "cpp"
        && let Some(raw) = text.strip_prefix("R\"")
        && let Some((marker, body)) = raw.split_once('(')
        && marker.len() <= 16
    {
        let end = format!("){marker}\"");
        return Some((
            body.find(&end)
                .map_or(text.len(), |p| marker.len() + 3 + p + end.len()),
            false,
        ));
    }
    if matches!(lang, "rust" | "kotlin") && bytes[0] == b'\'' {
        let inner = &text[1..];
        let width = if let Some(value) = inner.strip_prefix('\\') {
            if value.starts_with("u{") {
                value.find('}')? + 2
            } else if value.starts_with('x') {
                4
            } else if value.starts_with('u') {
                6
            } else {
                1 + value.chars().next()?.len_utf8()
            }
        } else {
            inner.chars().next()?.len_utf8()
        };
        return (inner.as_bytes().get(width) == Some(&b'\'')).then_some((width + 2, false));
    }
    if bytes[0] == b'`' && lang != "typescript"
        || bytes[0] == b'\'' && matches!(lang, "swift" | "kotlin")
    {
        return None;
    }
    if !matches!(bytes[0], b'"' | b'\'' | b'`') {
        return None;
    }
    let triple = (text.starts_with("\"\"\"") || text.starts_with("'''"))
        && matches!(lang, "swift" | "kotlin" | "goose" | "python");
    let width = if triple { 3 } else { 1 };
    let interpolation = match (lang, bytes[0]) {
        ("typescript", b'`') | ("kotlin", b'"') => "${",
        ("swift", b'"') => "\\(",
        _ => "",
    };
    let (end, more) = skip_quote(
        &text[width..],
        &text[..width],
        !(triple && matches!(lang, "kotlin" | "goose")),
        interpolation,
    );
    Some((end + width, more))
}

fn skip_block(text: &str, nested: bool) -> usize {
    let mut depth = 1;
    let mut i = 2;
    let bytes = text.as_bytes();
    while i + 1 < bytes.len() {
        if bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return i;
            }
        } else if nested && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2
        } else {
            i += 1
        }
    }
    text.len()
}

// At a statement boundary a slash can start a literal even after a type,
// a closing brace or a parenthesized control header. At a value boundary
// the same spelling denotes division. Never let a candidate span a line.
fn regexp(text: &str, tokens: &[Token<'_>], line: usize) -> usize {
    // A JSX self-closing tag followed by a closing tag can otherwise
    // look like one regular expression spanning both tags.
    if text.starts_with("/>") && tokens.last().is_some_and(|t| t.word == "}") {
        return 1;
    }
    let mut escaped = false;
    let mut class = false;
    let mut depth = 0usize;
    for (i, c) in text.bytes().enumerate().skip(1) {
        if matches!(c, b'\n' | b'\r') {
            break;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            b'\\' => escaped = true,
            b'[' => class = true,
            b']' => class = false,
            b'(' if !class => depth += 1,
            b')' if !class => {
                if depth == 0 {
                    return 1;
                }
                depth -= 1;
            }
            b'/' if !class => {
                let end = i
                    + 1
                    + text[i + 1..]
                        .bytes()
                        .take_while(u8::is_ascii_alphabetic)
                        .count();
                if depth == 0 && operand(tokens, line, &text[1..i], &text[end..]) {
                    return end;
                }
                break;
            }
            _ => {}
        }
    }
    1
}

fn operand(tokens: &[Token<'_>], line: usize, body: &str, after: &str) -> bool {
    let last = tokens.last().unwrap();
    let prev = tokens[tokens.len().saturating_sub(2)].word;
    let at = |i: usize| tokens[i.saturating_sub(1)].word;
    match last.word {
        "" | "=" | "(" | "," | ":" | "[" | "!" | "{" | "=>" | "|" | "&" | ";" | "+" | "-" | "*"
        | "%" | "^" | "~" | "?" => return true,
        "return" | "case" | "throw" | "delete" | "typeof" | "instanceof" | "new" | "else"
        | "do" | "in"
            if !matches!(prev, "." | "#") =>
        {
            return true;
        }
        ")" if matches!(
            at(last.pair),
            "if" | "while" | "for" | "with" | "catch" | "switch" | "await"
        ) =>
        {
            return true;
        }
        _ => {}
    }
    // Reject a division continuing through another expression or a quote
    // in a subsequent statement. An adjacent operand cannot follow a literal.
    if body.trim_start().starts_with(|c: char| c.is_ascii_digit())
        && body.contains([';', '?', '=', '"', '\''])
        || after
            .trim_start()
            .starts_with(|c: char| c.is_ascii_digit() || c.is_alphabetic())
    {
        return false;
    }
    match last.word {
        "await" | "yield" | "void" | "of" => {
            !matches!(prev, "." | "#")
                && (tokens[tokens.len().saturating_sub(2)].line < last.line
                    || !matches!(
                        prev,
                        "as" | "satisfies" | "is" | "asserts" | "keyof" | "typeof"
                    ))
        }
        ">" => {
            last.pair == 0
                || matches!(at(last.pair), "=" | "(" | "," | ";" | "return")
                || after.starts_with('.')
        }
        "}" => {
            line > last.line
                && (at(last.pair) == ":"
                    || tokens[last.pair].line > tokens[last.pair.saturating_sub(1)].line
                    || tokens[..last.pair]
                        .iter()
                        .rev()
                        .take_while(|t| t.line == tokens[last.pair].line && t.word != ";")
                        .any(|t| t.word == "type"))
                || !matches!(
                    at(last.pair),
                    "=" | "return" | "(" | "," | "=>" | "+" | "-" | "!" | "void"
                ) && !tokens[..last.pair]
                    .iter()
                    .rev()
                    .take_while(|t| !matches!(t.word, ";" | "{" | "}"))
                    .any(|t| t.word == "=")
        }
        _ => line > last.line,
    }
}

impl<'a> Tokens<'a> {
    pub fn identifier(&self, i: usize) -> bool {
        self[i].starts_with(|c: char| {
            c == '_'
                || c == '$'
                || (self.unicode.start)(c)
                || self.lang == "typescript" && matches!(c, '\u{309b}' | '\u{309c}')
        })
    }
    pub fn new(source: &'a Snippet, unicode: IdentifierRules) -> Self {
        let lang = source.language;
        let text = &source.text;
        let mut items = vec![Token::default()];
        let mut parent = 0;
        let mut angles = Vec::<usize>::new();
        let mut interpolations = Vec::<(usize, String, String, usize, usize)>::new();
        let mut at = 0;
        let mut line = 1;
        let mut first = true;
        while at < text.len() {
            let tail = &text[at..];
            let b = tail.as_bytes()[0];
            if b.is_ascii_whitespace() {
                if b == b'\n' {
                    line += 1;
                    first = true
                }
                at += 1;
                continue;
            }
            let skip_line = (first && prose(tail))
                || if lang == "python" {
                    b == b'#'
                } else {
                    tail.starts_with("//")
                };
            first = false;
            if skip_line {
                at += tail.find('\n').unwrap_or(tail.len());
                continue;
            }
            if lang != "python" && tail.starts_with("/*") {
                let end = skip_block(tail, matches!(lang, "swift" | "kotlin" | "goose" | "rust"));
                line += tail[..end].matches('\n').count();
                at += end;
                continue;
            }
            let i = items.len();
            let mut word;
            if lang == "swift" && b == b'#' {
                let hashes = tail.bytes().take_while(|&c| c == b'#').count();
                let raw = &tail[hashes..];
                if raw.starts_with(['"', '/']) {
                    let width = if raw.starts_with("\"\"\"") { 3 } else { 1 };
                    let delimiter = format!("{}{}", &raw[..width], &tail[..hashes]);
                    let marker = if raw.starts_with('/') {
                        String::new()
                    } else {
                        format!("\\{}(", &tail[..hashes])
                    };
                    let (n, more) =
                        skip_quote(&raw[width..], &delimiter, raw.starts_with('/'), &marker);
                    if more {
                        interpolations.push((i, delimiter, marker, i, at));
                    }
                    let len = n + hashes + width;
                    line += tail[..len].matches('\n').count();
                    at += len;
                    continue;
                }
            }
            if let Some((len, more)) = literal(tail, lang) {
                let raw = &tail[..len];
                if more {
                    let delimiter = if raw.starts_with("\"\"\"") {
                        &raw[..3]
                    } else {
                        &raw[..1]
                    };
                    interpolations.push((
                        i,
                        delimiter.into(),
                        if lang == "swift" { "\\(" } else { "${" }.into(),
                        i,
                        at,
                    ));
                }
                line += raw.matches('\n').count();
                if matches!(lang, "typescript" | "python") && !more {
                    items.push(Token {
                        word: raw,
                        at,
                        line,
                        parent,
                        pair: 0,
                    });
                }
                at += len;
                continue;
            } else if lang == "kotlin"
                && b == b'`'
                && let Some(end) = tail[1..].find('`')
            {
                word = &tail[1..1 + end];
                at += end + 2;
                items.push(Token {
                    word,
                    at: at - end - 2,
                    line,
                    parent,
                    pair: 0,
                });
                continue;
            } else if lang == "typescript"
                && b == b'/'
                && let len = regexp(tail, &items, line)
                && len > 1
            {
                items.push(Token {
                    word: &tail[..len],
                    at,
                    line,
                    parent,
                    pair: 0,
                });
                at += len;
                continue;
            } else if lang == "typescript"
                && b == b'.'
                && tail.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
            {
                word = &tail[..1 + tail[1..].bytes().take_while(u8::is_ascii_digit).count()];
            } else if b.is_ascii_alphanumeric()
                || b == b'_'
                || b >= 128
                || lang == "typescript" && b == b'$'
            {
                let n = tail
                    .find(|c: char| {
                        !((unicode.continuation)(c)
                            || lang == "typescript"
                                && matches!(
                                    c,
                                    '$' | '\u{200c}' | '\u{200d}' | '\u{309b}' | '\u{309c}'
                                ))
                    })
                    .unwrap_or(tail.len());
                let n = if lang == "typescript"
                    && b.is_ascii_digit()
                    && tail[n..].starts_with('.')
                    && tail.as_bytes().get(n + 1).is_some_and(u8::is_ascii_digit)
                {
                    n + 1
                        + tail[n + 1..]
                            .bytes()
                            .take_while(|b| b.is_ascii_digit() || *b == b'_')
                            .count()
                } else {
                    n
                };
                word = if n == 0 {
                    &tail[..tail.chars().next().unwrap().len_utf8()]
                } else {
                    &tail[..n]
                };
            } else {
                word = &tail[..1];
                if matches!(tail.get(..2), Some("::" | "->" | "=>" | "==" | "!=")) {
                    word = &tail[..2]
                }
                if lang == "typescript" && matches!(tail.get(..2), Some("++" | "--")) {
                    word = &tail[..2]
                }
                if tail.starts_with("...") {
                    word = "..."
                }
            }
            let mut token = Token {
                word,
                at,
                line,
                parent,
                pair: 0,
            };
            at += word.len();
            match word {
                "(" | "[" | "{" => parent = i,
                ")" | "]" | "}"
                    if parent != 0
                        && matches!(
                            (items[parent].word, word),
                            ("(", ")") | ("[", "]") | ("{", "}")
                        ) =>
                {
                    items[parent].pair = i;
                    token.pair = parent;
                    parent = items[parent].parent;
                    token.parent = parent;
                    if let Some((_, delimiter, marker, start, offset)) =
                        interpolations.pop_if(|t| t.0 == token.pair)
                    {
                        let (len, more) = skip_quote(&text[at..], &delimiter, true, &marker);
                        if more {
                            interpolations.push((i + 1, delimiter, marker, start, offset))
                        }
                        line += text[at..at + len].matches('\n').count();
                        at += len;
                        if !more {
                            items.truncate(start);
                            while angles.last().is_some_and(|&open| open >= start) {
                                angles.pop();
                            }
                            if lang == "typescript" {
                                items.push(Token {
                                    word: &text[offset..at],
                                    at: offset,
                                    line,
                                    parent,
                                    pair: 0,
                                });
                            }
                            continue;
                        }
                    }
                }
                "<" if !(lang == "typescript"
                    && i > 1
                    && items[i - 1].word.starts_with(char::is_lowercase)
                    && at > items[i - 1].at + items[i - 1].word.len() + 1
                    && tail[1..].starts_with(char::is_whitespace)) =>
                {
                    angles.push(i)
                }
                ">" => {
                    while let Some(&open) = angles.last() {
                        if items[open].parent < parent {
                            break;
                        }
                        angles.pop();
                        if items[open].parent == parent {
                            items[open].pair = i;
                            token.pair = open;
                            break;
                        }
                    }
                }
                ";" => {
                    while angles.last().is_some_and(|&i| items[i].parent >= parent) {
                        angles.pop();
                    }
                }
                _ => {}
            }
            items.push(token);
        }
        Self {
            source,
            lang,
            unicode,
            items: Storage::new(items, text.len()),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.items.len() == 1
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.items.len()
    }
    #[inline]
    pub fn pos(&self, i: usize) -> usize {
        self.items.get(i).map_or(self.source.text.len(), |t| t.at)
    }
    #[inline]
    pub fn pair(&self, i: usize) -> usize {
        self.items.get(i).map_or(0, |t| t.pair)
    }
    pub fn after(&self, i: usize) -> usize {
        self.pair(i).max(i) + 1
    }
    #[inline]
    pub fn parent(&self, i: usize) -> usize {
        self.items.get(i).map_or(0, |t| t.parent)
    }
    #[inline]
    pub fn line(&self, i: usize) -> usize {
        self.items.get(i).map_or(0, |t| t.line)
    }
    pub fn physical(&self, i: usize) -> usize {
        self.source.line_at(self.pos(i))
    }
    pub fn prev(&self, i: usize, n: usize) -> &str {
        &self[i.saturating_sub(n)]
    }
    pub fn call(&self, i: usize) -> usize {
        let open = if &self[i + 1] == "<" && self.pair(i + 1) != 0 {
            self.after(i + 1)
        } else {
            i + 1
        };
        if &self[open] == "(" { open } else { 0 }
    }
    pub fn block(&self, i: usize) -> usize {
        let mut p = self.parent(i);
        while p != 0 && &self[p] != "{" {
            p = self.parent(p)
        }
        p
    }
    pub fn top(&self, start: usize, end: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors((start < end).then_some(start), move |&i| {
            let next = self.after(i);
            (next < end).then_some(next)
        })
    }
    pub fn args(&self, open: usize) -> Vec<std::ops::Range<usize>> {
        let mut parts = Vec::new();
        let mut start = open + 1;
        let mut i = start;
        while i < self.pair(open) {
            let comparison = &self[i] == "<"
                && self.pair(i) > i
                && (i + 1..self.pair(i)).any(|j| &self[j] == "=");
            if &self[i] == "," {
                parts.push(start..i);
                start = i + 1;
            }
            i = if comparison { i + 1 } else { self.after(i) };
        }
        if start < self.pair(open) {
            parts.push(start..self.pair(open));
        }
        parts
    }
}
