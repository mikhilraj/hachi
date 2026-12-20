//! Extract literal target_link_libraries operands. No expansion of variables,
//! generator expressions, or user commands.
use boundaries_domain::Finding;
use boundaries_domain::native::{self, Unit};
use std::borrow::Cow;

fn bracket(rest: &str) -> Option<usize> {
    let suffix = rest.strip_prefix('[')?;
    let padding = suffix.bytes().take_while(|b| *b == b'=').count();
    let body = suffix[padding..].strip_prefix('[')?;
    let end = format!("]{}]", "=".repeat(padding));
    Some(body.find(&end).map_or(rest.len(), |i| i + 2 * end.len()))
}

fn module(raw: &str) -> (Cow<'_, str>, &str) {
    let (name, layer) = raw
        .rsplit_once('_')
        .filter(|(_, s)| native::is_layer(s))
        .unwrap_or((raw, ""));
    let owner = if let Some(shared) = name.strip_prefix("shared_") {
        Cow::Owned(format!("shared/{shared}"))
    } else {
        Cow::Borrowed(name)
    };
    (owner, layer)
}

fn problem(target: &str, src: &str, name: &str) -> Option<String> {
    let ident = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    if !src.bytes().all(ident)
        || !name.bytes().all(|b| ident(b) || b == b':')
        || matches!(name, "PRIVATE" | "PUBLIC" | "INTERFACE")
    {
        return None;
    }
    let (from, layer) = module(src);
    let source = Unit {
        module: &from,
        layer,
    };
    let (to, dep) = module(name);
    if !dep.is_empty() && !name.contains("::") && name != "shared_api_presentation" {
        native::module_problem(
            target,
            source,
            Unit {
                module: &to,
                layer: dep,
            },
            name,
        )
    } else {
        native::owner_problem(target, source, name)
    }
}

pub(super) fn check(target: &str, mut text: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut link = false;
    let mut owner = None;
    let mut depth = 0usize;
    let mut line = 1;
    while !text.is_empty() {
        let mut word = None;
        let len = match text.as_bytes()[0] {
            b'#' => {
                bracket(&text[1..]).map_or_else(|| text.find('\n').unwrap_or(text.len()), |n| n + 1)
            }
            b'[' if bracket(text).is_some() => {
                word = Some("?");
                bracket(text).unwrap()
            }
            b'(' => {
                depth += 1;
                1
            }
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    link = false;
                    owner = None;
                }
                1
            }
            b'"' => {
                let mut escaped = false;
                let mut end = text.len();
                for (i, c) in text.bytes().enumerate().skip(1) {
                    if escaped {
                        escaped = false;
                    } else if c == b'\\' {
                        escaped = true;
                    } else if c == b'"' {
                        word = Some(&text[1..i]);
                        end = i + 1;
                        break;
                    }
                }
                end
            }
            b if b.is_ascii_whitespace() => 1,
            _ => {
                let end = text
                    .find(|c: char| c.is_ascii_whitespace() || matches!(c, '(' | ')' | '#' | '"'))
                    .unwrap_or(text.len());
                word = Some(&text[..end]);
                end
            }
        };
        if let Some(token) = word {
            if depth == 0 {
                link = token.eq_ignore_ascii_case("target_link_libraries");
            } else if depth == 1 && link {
                if let Some(src) = owner {
                    if let Some(message) = problem(target, src, token) {
                        out.push(Finding { line, message });
                    }
                } else {
                    owner = Some(token);
                }
            }
        }
        line += text[..len].bytes().filter(|&c| c == b'\n').count();
        text = &text[len..];
    }
    out
}
