//! Validate FormatJS catalogs, then retain exact source offsets so a second
//! occurrence on the same physical line remains visible to the scanner.
use shared_serialization_infrastructure::serde_json::{self, Value};
use shared_text_infrastructure::regex::Regex;
use std::{ops::Range, sync::LazyLock};

pub(super) fn blank(text: &str, spans: Vec<Range<usize>>) -> Option<String> {
    if spans.is_empty() {
        return None;
    }
    let mut bytes = text.as_bytes().to_owned();
    for span in spans {
        for b in &mut bytes[span] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    }
    String::from_utf8(bytes).ok()
}

static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(?:\\.|[^"\\])*"|[\[\]{}:,]|[^ \t\r\n\[\]{}":,]+"#).unwrap());

pub(super) fn mask(source: &str, display: &str) -> Option<String> {
    let doc = serde_json::from_str::<Value>(source).ok()?;
    doc.as_object()?;
    let mut tokens = TOKEN.find_iter(source).peekable();
    let mut depth = 0usize;
    let mut app_name = false;
    let mut spans = Vec::new();
    while let Some(token) = tokens.next() {
        match token.as_str() {
            "{" | "[" => depth += 1,
            "}" | "]" => {
                depth -= 1;
                if depth < 2 {
                    app_name = false;
                }
            }
            raw if raw.starts_with('"')
                && depth <= 2
                && tokens.peek().is_some_and(|t| t.as_str() == ":") =>
            {
                tokens.next();
                let key = serde_json::from_str::<String>(raw).ok()?;
                let next = tokens.peek()?;
                if depth == 1 {
                    app_name = key == "app.name" && next.as_str() == "{";
                } else if app_name
                    && key == "defaultMessage"
                    && next.as_str().starts_with('"')
                    && serde_json::from_str::<String>(next.as_str()).ok()? == display
                {
                    spans.push(next.start() + 1..next.end() - 1);
                }
            }
            _ => {}
        }
    }
    blank(source, spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_direct_message_values_are_allowed() {
        let text = r#"{"app\u002ename":{"defaultMessage":"Acme","description":"Acme","nested":{"defaultMessage":"Acme"}}}"#;
        let result = mask(text, "Acme").unwrap();
        assert_eq!(result.matches("Acme").count(), 2);
        assert_eq!(mask(&format!("{text}()"), "Acme"), None);
    }
}
