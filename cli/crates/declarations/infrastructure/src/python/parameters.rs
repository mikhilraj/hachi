//! RustPython 0.4 understands PEP 695 bounds but not PEP 696 defaults.
//! An unbounded parameter's default has the same deferred type references
//! as a bound. On parse failure retry only those headers, preserving every
//! byte offset. Nested expressions and comments are never text-replaced.
use super::*;
use shared_syntax_infrastructure::python::parser::{Mode, Tok, lexer::lex};

pub(super) fn defaults(snippet: &Snippet) -> Option<ast::Suite> {
    let source = &snippet.text;
    if !source.contains('=') || !source.contains('[') {
        return None;
    }
    let mut output = source.as_bytes().to_vec();
    let mut changed = false;
    let mut stage = 0;
    let mut depth = 0usize;
    let mut prefix = None;
    let mut bound = false;
    let mut unpack = false;
    for item in lex(source, Mode::Module) {
        let (token, range) = item.ok()?;
        let start = usize::from(range.start());
        if depth == 0 {
            stage = match (stage, token) {
                (_, Tok::Type | Tok::Class | Tok::Def) => 1,
                (1, Tok::Name { .. }) => 2,
                (2, Tok::Lsqb) => {
                    depth = 1;
                    prefix = None;
                    bound = false;
                    unpack = false;
                    0
                }
                _ => 0,
            };
            continue;
        }
        if unpack && matches!(token, Tok::Star) {
            output[start] = b' ';
        }
        unpack = false;
        match token {
            Tok::Lpar | Tok::Lsqb | Tok::Lbrace => depth += 1,
            Tok::Rpar | Tok::Rsqb | Tok::Rbrace => depth -= 1,
            Tok::Comma if depth == 1 => {
                prefix = None;
                bound = false;
            }
            Tok::Colon if depth == 1 => bound = true,
            Tok::Star | Tok::DoubleStar if depth == 1 && !bound => {
                prefix = Some(start..usize::from(range.end()))
            }
            Tok::Equal if depth == 1 && !bound => {
                if let Some(stars) = prefix.take() {
                    output[stars].fill(b' ');
                }
                output[start] = b':';
                unpack = true;
                bound = true;
                changed = true;
            }
            _ => {}
        }
    }
    if !changed {
        return None;
    }
    suite(&snippet.file, std::str::from_utf8(&output).ok()?).ok()
}
