//! Significant JS tokens with decoded literals, delimiter pairs and source lines.
//! Template text stays opaque. Each interpolation is a separate balanced expression.
use std::borrow::Cow;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Kind {
    Word,
    Punct,
    String,
    Template,
    Regex,
}
#[derive(Debug)]
pub(super) struct Token<'a> {
    pub kind: Kind,
    pub value: Cow<'a, str>,
    pub line: usize,
    pub pair: Option<usize>,
}
impl Token<'_> {
    /// Return syntax only. Text inside a literal must never act as a keyword.
    pub fn code(&self) -> &str {
        if matches!(self.kind, Kind::Punct | Kind::Word) {
            &self.value
        } else {
            ""
        }
    }
    pub fn literal(&self) -> bool {
        matches!(self.kind, Kind::String | Kind::Template)
    }
}

fn hex_escape(s: &str, width: usize) -> Option<(u32, usize)> {
    let (digits, len) = if width == 4 && s.starts_with('{') {
        let n = s.find('}')?;
        (s.get(1..n)?, n + 1)
    } else {
        (s.get(..width)?, width)
    };
    Some((u32::from_str_radix(digits, 16).ok()?, len))
}

fn decode(raw: &str) -> Cow<'_, str> {
    if !raw.contains('\\') {
        return Cow::Borrowed(raw);
    }
    let mut out = String::new();
    let mut rest = raw;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        let Some(c) = after.chars().next() else {
            return raw.into();
        };
        rest = &after[c.len_utf8()..];
        out.push(match c {
            '\n' | '\u{2028}' | '\u{2029}' => continue,
            '\r' => {
                rest = rest.strip_prefix('\n').unwrap_or(rest);
                continue;
            }
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'v' => '\x0b',
            'b' => '\x08',
            'f' => '\x0c',
            '0' => '\0',
            'x' | 'u' => {
                let Some((mut cp, n)) = hex_escape(rest, if c == 'x' { 2 } else { 4 }) else {
                    return raw.into();
                };
                rest = &rest[n..];
                if (0xd800..=0xdbff).contains(&cp)
                    && let Some((low, n)) = rest
                        .strip_prefix("\\u")
                        .and_then(|s| hex_escape(s, 4))
                        .filter(|(cp, _)| (0xdc00..=0xdfff).contains(cp))
                {
                    cp = 0x10000 + ((cp - 0xd800) << 10) + (low - 0xdc00);
                    rest = &rest[n + 2..];
                }
                char::from_u32(cp).unwrap_or(char::REPLACEMENT_CHARACTER)
            }
            _ => c,
        });
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn regex_len(s: &str, tokens: &[Token<'_>], line: usize) -> Option<usize> {
    let mut class = false;
    let mut escaped = false;
    let mut groups = 0usize;
    for (i, c) in s.bytes().enumerate().skip(1) {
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
            b'(' if !class => groups += 1,
            b')' if !class => groups = groups.checked_sub(1)?,
            b'/' if !class => {
                if groups > 0 {
                    return None;
                }
                let body = &s[1..i];
                if !regex_operand(tokens, line, body) {
                    return None;
                }
                return Some(
                    i + 1
                        + s[i + 1..]
                            .bytes()
                            .take_while(u8::is_ascii_alphabetic)
                            .count(),
                );
            }
            _ => {}
        }
    }
    None
}

fn regex_operand(tokens: &[Token<'_>], line: usize, body: &str) -> bool {
    let Some(last) = tokens.last() else {
        return true;
    };
    let prev = tokens.iter().rev().nth(1).map_or("", Token::code);
    // At an ambiguous division site reject a candidate which consumes the
    // following statement up to the first slash of a string literal.
    let ambiguous = body.trim_start().starts_with(|c: char| c.is_ascii_digit())
        && body.contains([';', '?', '=', '"', '\'']);
    match last.code() {
        "}" => !ambiguous,
        ")" => {
            last.pair.and_then(|i| i.checked_sub(1)).is_some_and(|i| {
                matches!(
                    tokens[i].code(),
                    "if" | "for" | "while" | "with" | "catch" | "switch"
                )
            }) || (line > last.line && !ambiguous)
        }
        "<" if body.contains('>') => false,
        ">" => !ambiguous,
        "return" | "throw" | "case" | "delete" | "typeof" | "instanceof" | "new" | "else"
        | "do" | "yield" | "await" | "void" | "in" | "of" => {
            !matches!(prev, "." | "#" | "asserts") && !ambiguous
        }
        "]" | "++" | "--" | "." => line > last.line && !ambiguous,
        _ if last.kind == Kind::Punct => true,
        _ => line > last.line && !ambiguous,
    }
}

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || !b.is_ascii()
}

pub(super) fn lex(mut source: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut stack: Vec<(usize, &str)> = Vec::new();
    let mut line = 1;
    let mut resume_template = false;
    while !source.is_empty() {
        let bytes = source.as_bytes();
        let mut len = 1;
        let mut kind = Kind::Punct;
        let mut value = None;
        let mut pair = None;
        let mut skip = false;
        if resume_template || matches!(bytes[0], b'"' | b'\'' | b'`') {
            let quote = if resume_template { b'`' } else { bytes[0] };
            len = usize::from(!resume_template);
            let start = len;
            let mut interpolate = false;
            while len < bytes.len() {
                match bytes[len] {
                    b'\\' => len = (len + 2).min(bytes.len()),
                    c if c == quote => break,
                    b'$' if quote == b'`' && bytes.get(len + 1) == Some(&b'{') => {
                        interpolate = true;
                        break;
                    }
                    _ => len += 1,
                }
            }
            if interpolate {
                value = Some(Cow::Borrowed("${"));
                len += 2;
                stack.push((tokens.len(), "${"));
            } else {
                kind = if quote == b'`' {
                    Kind::Template
                } else {
                    Kind::String
                };
                value = Some(decode(&source[start..len]));
                skip = resume_template;
                len = (len + 1).min(bytes.len());
            }
            resume_template = false;
        } else if source.starts_with("//") || source.starts_with("#!") {
            len = source.find(['\r', '\n']).unwrap_or(source.len());
            skip = true;
        } else if let Some(rest) = source.strip_prefix("/*") {
            len = rest.find("*/").map_or(source.len(), |n| n + 4);
            skip = true;
        } else if bytes[0].is_ascii_whitespace() {
            skip = true;
            len = bytes.iter().take_while(|b| b.is_ascii_whitespace()).count();
        } else if word(bytes[0]) {
            kind = Kind::Word;
            len = bytes.iter().take_while(|&&b| word(b)).count();
        } else if bytes[0] == b'/' {
            if let Some(n) = regex_len(source, &tokens, line) {
                kind = Kind::Regex;
                len = n;
            }
        } else if matches!(bytes[0], b'(' | b'[' | b'{') {
            stack.push((tokens.len(), &source[..1]));
        } else if matches!(bytes[0], b')' | b']' | b'}') {
            if let Some((index, open)) = stack.pop() {
                resume_template = open == "${";
                tokens[index].pair = Some(tokens.len());
                pair = Some(index);
            }
        } else if source.starts_with("=>")
            || source.starts_with("++")
            || source.starts_with("--")
            || source.starts_with("||")
            || source.starts_with("&&")
        {
            len = 2;
        }
        let raw = &source[..len];
        if !skip {
            tokens.push(Token {
                kind,
                line,
                pair,
                value: value.unwrap_or(Cow::Borrowed(raw)),
            });
        }
        line += raw.bytes().filter(|&b| b == b'\n').count();
        source = &source[len..];
    }
    tokens
}

pub(super) fn imports<'a>(tokens: &'a [Token<'_>]) -> impl Iterator<Item = (usize, &'a Token<'a>)> {
    tokens.iter().enumerate().filter_map(|(i, t)| {
        if !matches!(t.code(), "import" | "require" | "from")
            || (t.code() == "import" && i > 0 && tokens[i - 1].code() == ".")
        {
            return None;
        }
        let mut j = i + 1;
        if t.code() != "from" {
            while tokens.get(j)?.code() == "(" {
                j += 1;
            }
        }
        let value = tokens.get(j)?;
        (value.kind == Kind::String || (j > i + 1 && value.kind == Kind::Template))
            .then_some((i, value))
    })
}

/// Direct RHS of a type alias, including a generic parameter list.
fn type_assignment(before: &[Token<'_>]) -> bool {
    let Some((equals, head)) = before.split_last() else {
        return false;
    };
    if equals.code() != "=" {
        return false;
    }
    let mut head = head.iter().rev().map(Token::code).peekable();
    if head.peek() == Some(&">") {
        let mut depth = 0;
        for code in head.by_ref() {
            match code {
                ">" => depth += 1,
                "<" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                ";" => return false,
                _ => {}
            }
        }
    }
    head.nth(1) == Some("type")
}

/// Type-only edges still undergo the regular local boundary checks. Only
/// runtime npm ownership depends on the form of the import or re-export.
pub(super) fn runtime_import(tokens: &[Token<'_>], i: usize) -> bool {
    let before = &tokens[..i];
    let prev = |n| before.iter().rev().nth(n).map_or("", Token::code);
    match tokens[i].code() {
        "import" | "require" => {
            if prev(0) == "." || type_assignment(before) {
                // A property call, import type X = require(...), or type X = import(...).T
                return false;
            }
            if tokens[i + 1].code() != "(" {
                return tokens[i].code() == "import";
            }
            let Some(close) = tokens[i + 1].pair else {
                return false;
            };
            // A string prefix of a computed argument is not a package identity.
            let mut first = i + 2;
            while first < close && tokens[first].code() == "(" {
                first += 1;
            }
            let mut end = first + 1;
            while end < close && tokens[end].code() == ")" {
                end += 1;
            }
            if end != close && tokens[end].code() != "," {
                return false;
            }
            // A colon can mark a type annotation, object property or ternary.
            // A subsequent method call, e.g. .then(...), needs a runtime value.
            if tokens[i].code() != "import" {
                return true;
            }
            match prev(0) {
                "as" | "satisfies" => false,
                "typeof" => prev(1) != ":" && !type_assignment(&before[..i - 1]),
                ":" if tokens.get(close + 1).is_some_and(|t| t.code() == ".") => {
                    tokens.get(close + 3).is_some_and(|t| t.code() == "(")
                }
                _ => true,
            }
        }
        "from" if prev(0) == "}" => {
            let Some(open) = tokens[i - 1].pair else {
                return true;
            };
            if open > 0 && tokens[open - 1].code() == "type" {
                return false;
            }
            // A default binding or an empty import still loads the module.
            if open == 0
                || !matches!(tokens[open - 1].code(), "import" | "export")
                || open + 1 == i - 1
            {
                return true;
            }
            tokens[open + 1..i - 1]
                .split(|t| t.code() == ",")
                .any(|item| {
                    // "type as local" imports a value named "type".
                    !item.is_empty()
                        && (item[0].code() != "type"
                            || item.len() == 1
                            || (item.len() == 3 && item[1].code() == "as"))
                })
        }
        // import type T from ..., export type * [as X] from ...
        "from" => {
            !(prev(1) == "type" && matches!(prev(2), "import" | "export")
                || prev(1) == "as" && prev(2) == "*" && prev(3) == "type")
        }
        _ => false,
    }
}

pub(super) fn dom_globals<'a>(tokens: &'a [Token<'_>]) -> impl Iterator<Item = usize> + 'a {
    tokens.iter().enumerate().filter_map(|(i, t)| {
        (matches!(
            t.code(),
            "document" | "window" | "sessionStorage" | "localStorage" | "cookieStore"
        ) && (i == 0 || tokens[i - 1].code() != "."))
            .then_some(t.line)
    })
}
