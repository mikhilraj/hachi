//! Preprocessor directive lexer. Preserve physical line numbers while
//! splicing continuations and masking comments and C++ raw strings.
pub(super) struct Include {
    pub line: usize,
    pub quoted: bool,
    pub header: String,
}

fn raw_end(source: &str) -> Option<String> {
    let suffix = source.strip_prefix("R\"")?;
    let (tag, _) = suffix.split_once('(')?;
    (tag.len() <= 16
        && !tag
            .bytes()
            .any(|b| b.is_ascii_whitespace() || matches!(b, b')' | b'\\')))
    .then(|| format!("){tag}\""))
}

fn directive_prefix(s: &str) -> bool {
    s.trim_start()
        .strip_prefix('#')
        .is_some_and(|label| label.trim() == "include")
}

#[derive(Default)]
struct Mask {
    block: bool,
    raw: Option<String>,
}

impl Mask {
    fn next(&mut self, text: &str, line: usize) -> Option<Include> {
        let mut prefix = String::new();
        let mut result = None;
        let mut i = 0;
        let bytes = text.as_bytes();
        while i < bytes.len() {
            if let Some(end) = &self.raw {
                prefix.push('_');
                let offset = text[i..].find(end)?;
                i += offset + end.len();
                self.raw = None;
            } else if self.block {
                let Some(offset) = text[i..].find("*/") else {
                    break;
                };
                self.block = false;
                i += offset + 2;
            } else if bytes[i..].starts_with(b"//") {
                break;
            } else if bytes[i..].starts_with(b"/*") {
                prefix.push(' ');
                self.block = true;
                i += 2;
            } else if matches!(bytes[i], b'<' | b'"') && directive_prefix(&prefix) {
                let quoted = bytes[i] == b'"';
                let end = if quoted { '"' } else { '>' };
                i += 1;
                let length = text[i..].find(end)?;
                if length > 0 {
                    result = Some(Include {
                        line,
                        quoted,
                        header: text[i..i + length].to_owned(),
                    });
                }
                prefix.push('_');
                i += length + 1;
            } else if bytes[i] == b'R'
                && let Some(end) = raw_end(&text[i..])
            {
                i += end.len() + 1;
                self.raw = Some(end);
            } else if bytes[i] == b'\''
                && i > 0
                && bytes[i - 1].is_ascii_hexdigit()
                && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
            {
                i += 1;
            } else if matches!(bytes[i], b'\'' | b'"') {
                let quote = bytes[i];
                prefix.push('_');
                i += 1;
                while i < bytes.len() {
                    let c = bytes[i];
                    i += 1;
                    if c == quote {
                        break;
                    }
                    if c == b'\\' {
                        i += 1;
                    }
                }
            } else {
                prefix.push(bytes[i] as char);
                i += 1;
            }
        }
        result
    }
}

pub(super) fn parse(source: &str) -> Vec<Include> {
    let mut out = Vec::new();
    let mut mask = Mask::default();
    let mut logical = String::new();
    let mut first = 1;
    for (i, text) in source.trim_start_matches('\u{feff}').lines().enumerate() {
        if let Some(part) = text.strip_suffix('\\') {
            logical.push_str(part);
            continue;
        }
        logical.push_str(text);
        logical.retain(|c| c != '\0');
        if let Some(inc) = mask.next(&logical, first) {
            out.push(inc);
        }
        first = i + 2;
        logical.clear();
    }
    out
}
