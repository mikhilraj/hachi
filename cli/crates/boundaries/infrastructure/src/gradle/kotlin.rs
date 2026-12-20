//! Kotlin package and import headers use the same lexical forms as Gradle KTS.
use super::lexer::{self, Kind, Tokens};
use boundaries_domain::{Finding, android};

fn qualified(tokens: &Tokens<'_>, mut i: usize) -> String {
    let mut name = String::new();
    while tokens.items.get(i).is_some_and(|t| t.kind == Kind::Word) {
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(tokens.text(i));
        if tokens.word(i + 1) != "." {
            break;
        }
        i += 2;
    }
    name
}

pub(crate) fn check(
    path: &str,
    source: &str,
    allowed: &impl Fn(&str, &str) -> bool,
) -> Vec<Finding> {
    let Some(project) = android::source_project(path) else {
        return Vec::new();
    };
    let tokens = lexer::lex(source, true);
    let mut package = String::new();
    let mut findings = Vec::new();
    for i in tokens.top(0, tokens.items.len()) {
        match tokens.word(i) {
            "package" => package = qualified(&tokens, i + 1),
            "import" if !package.is_empty() => {
                let name = qualified(&tokens, i + 1);
                if let Some(message) = android::source_problem(&project, &package, &name, allowed) {
                    findings.push(Finding {
                        line: tokens.items[i].line,
                        message: format!("import {name}: {message}"),
                    });
                }
            }
            "class" | "interface" | "object" | "fun" | "val" | "var" | "typealias" => break,
            _ => {}
        }
    }
    findings
}
