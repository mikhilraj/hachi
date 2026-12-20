//! Read Swift import declarations without evaluating a package or any source code.
use boundaries_domain::{Finding, mobile::swift_violation};

/// Check all branches, including conditional imports, in a tracked Swift file.
pub fn check(path: &str, source: &str) -> Vec<Finding> {
    check_policy(path, source, false)
}

pub(crate) fn check_policy(path: &str, source: &str, current: bool) -> Vec<Finding> {
    imports(source)
        .into_iter()
        .filter_map(|(line, module)| {
            let reason = swift_violation(path, module).or_else(|| {
                current
                    .then(|| boundaries_domain::mobile::swift_product_problem(path, module))
                    .flatten()
            })?;
            Some(Finding {
                line,
                message: format!("import {module}: {reason}"),
            })
        })
        .collect()
}

pub(crate) fn imports(source: &str) -> Vec<(usize, &str)> {
    let mut findings = Vec::new();
    let mut input = source;
    let mut line = 1;
    let mut import_line = None;
    while !input.is_empty() {
        let (token, rest) = next(input);
        match token {
            Token::Trivia => {}
            Token::Word("import") => import_line = Some(line),
            Token::Word(
                "typealias" | "struct" | "class" | "enum" | "protocol" | "let" | "var" | "func",
            ) => {}
            Token::Word(name) => {
                if let Some(start) = import_line.take() {
                    findings.push((start, name.trim_matches('`')));
                }
            }
            Token::Other => import_line = None,
        }
        let consumed = &input[..input.len() - rest.len()];
        line += consumed.bytes().filter(|b| *b == b'\n').count();
        input = rest;
    }
    findings
}

pub(crate) enum Token<'a> {
    Trivia,
    Word(&'a str),
    Other,
}

pub(crate) fn next(input: &str) -> (Token<'_>, &str) {
    if let Some(rest) = input.strip_prefix("//") {
        return (
            Token::Trivia,
            rest.trim_start_matches(|c| c != '\n' && c != '\r'),
        );
    }
    if let Some(rest) = input.strip_prefix("/*") {
        return (Token::Trivia, block_comment(rest));
    }
    let first = input.chars().next().unwrap();
    if first.is_whitespace() {
        return (Token::Trivia, input.trim_start());
    }
    if matches!(first, '"' | '#') {
        let body = input.trim_start_matches('#');
        if body.starts_with('"') {
            return (Token::Other, string_literal(body, input.len() - body.len()));
        }
        return (Token::Other, body);
    }
    if let Some(rest) = input.strip_prefix('`') {
        if let Some(end) = rest.find(['`', '\n', '\r'])
            && rest.as_bytes()[end] == b'`'
        {
            return (Token::Word(&input[..end + 2]), &rest[end + 1..]);
        }
        return (Token::Other, rest);
    }
    if first == '_' || first.is_alphanumeric() {
        let rest = input.trim_start_matches(|c: char| c == '_' || c.is_alphanumeric());
        return (Token::Word(&input[..input.len() - rest.len()]), rest);
    }
    (Token::Other, &input[first.len_utf8()..])
}

// Swift block comments nest. Only ASCII delimiter offsets are used to slice UTF-8.
fn block_comment(rest: &str) -> &str {
    let mut depth = 1;
    let bytes = rest.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        match &bytes[i..i + 2] {
            b"/*" => depth += 1,
            b"*/" => {
                depth -= 1;
                if depth == 0 {
                    return &rest[i + 2..];
                }
            }
            _ => {
                i += 1;
                continue;
            }
        }
        i += 2;
    }
    ""
}

// Interpolations can contain further quoted strings. Keep the outer delimiter
// and parenthesis depth on a stack, avoiding recursion on arbitrary source text.
fn string_literal(input: &str, mut hashes: usize) -> &str {
    let mut quotes = if input.starts_with("\"\"\"") { 3 } else { 1 };
    let mut outer = Vec::new();
    let mut depth = 0;
    let bytes = input.as_bytes();
    let mut i = quotes;
    while i < bytes.len() {
        if depth > 0 {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                b'/' if bytes[i..].starts_with(b"/*") => {
                    i = input.len() - block_comment(&input[i + 2..]).len();
                    continue;
                }
                b'/' if bytes[i..].starts_with(b"//") => {
                    i += input[i..].find(['\r', '\n']).unwrap_or(input.len() - i);
                    continue;
                }
                b'"' | b'#' => {
                    let body = input[i..].trim_start_matches('#');
                    let start = input.len() - body.len();
                    if body.starts_with('"') {
                        outer.push((quotes, hashes, depth));
                        depth = 0;
                        hashes = start - i;
                        quotes = if body.starts_with("\"\"\"") { 3 } else { 1 };
                        i = start + quotes;
                    } else {
                        i = start;
                    }
                    continue;
                }
                _ => {}
            }
            i += 1;
            continue;
        }
        let width = match bytes[i] {
            b'\\' => 1,
            b'"' if quotes == 1 || bytes[i..].starts_with(b"\"\"\"") => quotes,
            _ => {
                i += 1;
                continue;
            }
        };
        let end = i + width + hashes;
        if end <= bytes.len() && bytes[i + width..end].iter().all(|&b| b == b'#') {
            if bytes[i] == b'"' {
                let Some(parent) = outer.pop() else {
                    return &input[end..];
                };
                (quotes, hashes, depth) = parent;
                i = end;
                continue;
            }
            if bytes.get(end) == Some(&b'(') {
                depth = 1;
            }
            i = end; // skip the escaped byte
        }
        i += 1;
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_imports_are_checked_at_the_declaration_line() {
        for (path, good, bad) in [
            (
                "ios/swift-sdk/Sources/DemoSdkBooksApi/Get.swift",
                "DemoSdkBooksApplication",
                "DemoSdkBooksDomain",
            ),
            (
                "ios/swift-app/Sources/DemoFeatureBooks/Details.swift",
                "DemoCoreCommon",
                "DemoFeatureLoans",
            ),
            (
                "macos/macos-app/Sources/DemoFeatureBooks/Details.swift",
                "DemoCoreCommon",
                "DemoFeatureLoans",
            ),
            (
                "ios/watchos-app/Sources/DemoWatchRelay/Model.swift",
                "Foundation",
                "WatchConnectivity",
            ),
        ] {
            let source = format!("import {good}\n@_exported import /* adapter */\n{bad}\n");
            let findings = check(path, &source);
            assert_eq!(findings.len(), 1, "{path}: {findings:?}");
            assert_eq!(findings[0].line, 2);
            assert!(findings[0].message.contains(bad));
        }
    }

    #[test]
    fn nested_interpolation_stays_inside_the_literal() {
        let path = "ios/swift-app/Sources/DemoFeatureBooks/Details.swift";
        let source = r###"let text = "\("import DemoFeatureLoans")"
let raw = #"\#(f(/* ) */ "😀 \("import DemoFeatureLoans")"))"#
import DemoFeatureLoans
"###;
        let findings = check(path, source);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line, 3);
    }

    #[test]
    fn ignores_nested_comments_and_literals_and_reads_scoped_imports() {
        let path = "ios/swift-app/Sources/DemoFeatureBooks/Details.swift";
        let source = r####"// import DemoFeatureLoans
/* nested /* comment */ import DemoFeatureLoans */
let text = "😀 \" import DemoFeatureLoans"
let raw = ##"import DemoFeatureLoans "# still a string"##
let example = #"""
import DemoFeatureLoans
"""#
#if canImport(DemoFeatureLoans)
public import struct `DemoFeatureLoans`.Model; import DemoFeatureReturns
#endif
@testable import DemoFeatureLoans
"####;
        let findings = check(path, source);
        let lines = findings.iter().map(|f| f.line).collect::<Vec<_>>();
        assert_eq!(lines, [9, 9, 11]);
    }
}
