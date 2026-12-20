//! Goose literals are inert except in foreign declarations and build sidecars.
use std::borrow::Cow;

pub(super) struct Token<'a> {
    pub line: usize,
    pub code: &'a str,
    pub literal: Option<Cow<'a, str>>,
}

fn decode(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return Cow::Borrowed(text);
    }
    let mut iter = text.chars();
    let mut out = String::new();
    while let Some(c) = iter.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match iter.next() {
            Some('x') => {
                let Some(hi) = iter.next().and_then(|c| c.to_digit(16)) else {
                    return text.into();
                };
                let Some(lo) = iter.next().and_then(|c| c.to_digit(16)) else {
                    return text.into();
                };
                out.push((hi * 16 + lo) as u8 as char);
            }
            Some(c) => out.push(c),
            _ => break,
        }
    }
    out.into()
}

pub(super) fn lex(mut input: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut line = 1;
    let mut comment = 0usize;
    while !input.is_empty() {
        let mut literal = None;
        let mut skip = false;
        let first = input.chars().next().unwrap();
        let len = if input.starts_with("/*") {
            comment += 1;
            skip = true;
            2
        } else if comment > 0 {
            skip = true;
            if input.starts_with("*/") {
                comment -= 1;
                2
            } else {
                first.len_utf8()
            }
        } else if input.starts_with("//") {
            skip = true;
            input.find('\n').unwrap_or(input.len())
        } else if first.is_whitespace() {
            skip = true;
            first.len_utf8()
        } else if let Some(rest) = input.strip_prefix("\"\"\"") {
            if let Some((body, _)) = rest.split_once("\"\"\"") {
                literal = Some(Cow::Borrowed(body.trim()));
                body.len() + 6
            } else {
                skip = true;
                input.len()
            }
        } else if matches!(first, '"' | '\'') {
            let mut escaped = false;
            let mut end = input.len();
            skip = true;
            for (i, c) in input.char_indices().skip(1) {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == first {
                    if c == '"' {
                        literal = Some(decode(&input[1..i]));
                        skip = false;
                    }
                    end = i + 1;
                    break;
                }
            }
            end
        } else if first.is_alphanumeric() || first == '_' {
            input
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(input.len())
        } else {
            first.len_utf8()
        };
        let raw = &input[..len];
        if !skip {
            tokens.push(Token {
                line,
                code: if literal.is_some() { "" } else { raw },
                literal,
            });
        }
        line += raw.bytes().filter(|c| *c == b'\n').count();
        input = &input[len..];
    }
    tokens
}
