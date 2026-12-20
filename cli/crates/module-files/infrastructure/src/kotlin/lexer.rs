//! Hide nested comments and literals, including nested Kotlin templates.
//! Keep escaped identifiers as a single opaque token even when they contain braces.
#[derive(Clone, Copy)]
pub(super) struct Token<'a> {
    pub word: &'a str,
    pub line: usize,
}

enum Frame {
    String { raw: bool, dollars: usize },
    Expression(usize),
}

#[derive(Default)]
struct Scanner {
    stack: Vec<Frame>,
    block: usize,
}

impl Scanner {
    fn string(&mut self, text: &str, raw: bool, dollars: usize) -> usize {
        if raw && text.starts_with("\"\"\"") {
            self.stack.pop();
            return text.bytes().take_while(|&c| c == b'"').count();
        }
        if !raw && text.starts_with('"') {
            self.stack.pop();
            return 1;
        }
        if !raw && text.starts_with('\\') {
            return 1 + text[1..].chars().next().map_or(0, char::len_utf8);
        }
        if text.starts_with('$') {
            let run = text.bytes().take_while(|&c| c == b'$').count();
            if run >= dollars && text[run..].starts_with('{') {
                self.stack.push(Frame::Expression(1));
                return run + 1;
            }
            return run;
        }
        text.chars().next().unwrap().len_utf8()
    }

    fn line<'a>(&mut self, mut text: &'a str, line: usize, out: &mut Vec<Token<'a>>) {
        while !text.is_empty() {
            if self.block > 0 {
                if text.starts_with("*/") {
                    self.block -= 1;
                    text = &text[2..];
                } else if text.starts_with("/*") {
                    self.block += 1;
                    text = &text[2..];
                } else {
                    text = &text[text.chars().next().unwrap().len_utf8()..];
                }
                continue;
            }
            if let Some(&Frame::String { raw, dollars }) = self.stack.last() {
                text = &text[self.string(text, raw, dollars)..];
                continue;
            }
            if text.starts_with("//") {
                break;
            }
            if text.starts_with("/*") {
                self.block = 1;
                text = &text[2..];
                continue;
            }
            let dollars = text.bytes().take_while(|&c| c == b'$').count();
            if text[dollars..].starts_with('"') {
                let raw = text[dollars..].starts_with("\"\"\"");
                self.stack.push(Frame::String {
                    raw,
                    dollars: dollars.max(1),
                });
                text = &text[dollars + if raw { 3 } else { 1 }..];
                continue;
            }
            let c = text.chars().next().unwrap();
            if c == '\'' {
                let mut chars = text[1..].chars();
                while let Some(x) = chars.next() {
                    if x == '\\' {
                        chars.next();
                    } else if x == '\'' {
                        break;
                    }
                }
                text = chars.as_str();
                continue;
            }
            let width = if c == '`' {
                text[1..].find('`').map_or(text.len(), |at| at + 2)
            } else if c.is_alphanumeric() || c == '_' {
                text.find(|x: char| x != '_' && !x.is_alphanumeric())
                    .unwrap_or(text.len())
            } else if text.starts_with("->") || text.starts_with("::") {
                2
            } else {
                dollars.max(c.len_utf8())
            };
            let (word, remaining) = text.split_at(width);
            text = remaining;
            if let Some(Frame::Expression(depth)) = self.stack.last_mut() {
                if word == "{" {
                    *depth += 1;
                }
                if word == "}" {
                    *depth -= 1;
                    if *depth == 0 {
                        self.stack.pop();
                    }
                }
            } else if !c.is_whitespace() {
                out.push(Token { word, line });
            }
        }
        if matches!(self.stack.last(), Some(Frame::String { raw: false, .. })) {
            self.stack.pop();
        }
    }
}

pub(super) fn tokens(text: &str) -> Vec<Token<'_>> {
    let mut scanner = Scanner::default();
    let mut result = Vec::new();
    for (i, line) in text.lines().enumerate() {
        scanner.line(line, i + 1, &mut result);
    }
    result
}
