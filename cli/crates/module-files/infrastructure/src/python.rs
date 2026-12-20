//! RustPython preserves literal prefixes and physical source positions even
//! when a statement is unfinished or contains invalid adjacent expressions.
use module_files_domain::Finding;
use shared_syntax_infrastructure::python::{
    ast::Stmt,
    parser::{
        Mode, Tok,
        lexer::{self, Spanned},
    },
    suite,
};

fn plain(token: &Tok) -> bool {
    matches!(token,Tok::String{kind,..} if !kind.is_any_bytes() && !kind.is_any_fstring())
}

fn failure(text: &str, at: usize) -> Finding {
    let line = text[..at].bytes().filter(|b| *b == b'\n').count() + 1;
    let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
    let source = text[start..].lines().next().unwrap_or("");
    let mut end = source.len();
    // Only trim comments outside string literals.
    for token in lexer::lex(source, Mode::Module).map_while(Result::ok) {
        if !matches!(token.0, Tok::Newline | Tok::Dedent | Tok::Indent) {
            end = token.1.end().to_usize().min(source.len());
        }
    }
    // A closing delimiter may belong to a previous physical line and
    // stop a per-line lexer early. Drop only an actual comment suffix.
    let source = if source[end..].trim_start().starts_with('#') {
        &source[..end]
    } else {
        source
    };
    Finding::new(line, source.trim())
}

fn docstring(tokens: &[Spanned]) -> Result<(), usize> {
    let mut depth = 0;
    let mut seen = false;
    let mut closing = false;
    for (token, span) in tokens {
        match token {
            Tok::Lpar if !seen => depth += 1,
            Tok::Rpar if seen && depth > 0 => {
                depth -= 1;
                closing = true;
            }
            literal if plain(literal) && !closing => seen = true,
            _ => return Err(span.start().to_usize()),
        }
    }
    Ok(())
}

fn statement(text: &str, tokens: &[Spanned], first: bool) -> Option<Finding> {
    let (head, start) = tokens.first()?;
    let begin = start.start().to_usize();
    let end = tokens.last()?.1.end().to_usize();
    if first && (matches!(head, Tok::Lpar) || plain(head)) {
        return docstring(tokens).err().map(|at| failure(text, at));
    }
    if matches!(head, Tok::Import | Tok::From) {
        if matches!(
            suite("__init__.py", &text[begin..end]).as_deref(),
            Ok([Stmt::Import(_) | Stmt::ImportFrom(_)])
        ) {
            return None;
        }
    } else if let [
        (Tok::Name { name }, _),
        (Tok::Equal, _),
        (Tok::Lsqb, _),
        items @ ..,
        (Tok::Rsqb, _),
    ] = tokens
        && name == "__all__"
    {
        for (item, span) in items {
            if !plain(item) && !matches!(item, Tok::Comma) {
                return Some(failure(text, span.start().to_usize()));
            }
        }
        if suite("__init__.py", &text[begin..end]).is_ok() {
            return None;
        }
    }
    let mut finding = failure(text, begin);
    if text[..begin]
        .rsplit('\n')
        .next()
        .is_some_and(|prefix| prefix.contains(';'))
    {
        finding.message = text[begin..].lines().next().unwrap_or("").trim().into();
    }
    Some(finding)
}

fn unfinished(text: &str, tokens: &[Spanned], first: bool) -> Option<Finding> {
    let reason = match tokens.first().map(|pair| &pair.0) {
        Some(Tok::Import | Tok::From) if tokens.iter().any(|(t, _)| matches!(t, Tok::Lpar)) => {
            "unclosed parenthesized import"
        }
        Some(Tok::Import | Tok::From) if text.trim_end().ends_with('\\') => {
            "unfinished import continuation"
        }
        Some(Tok::Name { name })
            if name == "__all__" && tokens.iter().any(|(t, _)| matches!(t, Tok::Lsqb)) =>
        {
            "unclosed __all__ list"
        }
        Some(Tok::Lpar) if first => "unclosed parenthesized docstring",
        Some(Tok::String { .. }) | None if first => "unclosed docstring",
        _ => return None,
    };
    Some(Finding::new(0, reason))
}

pub(super) fn read(text: &str) -> Option<Finding> {
    let mut tokens = Vec::new();
    let mut first = true;
    for item in lexer::lex(text, Mode::Module) {
        let (token, span) = match item {
            Ok(pair) => pair,
            Err(error) => {
                if (error.error == lexer::LexicalErrorType::Eof
                    || (error.error == lexer::LexicalErrorType::LineContinuationError
                        && error.location.to_usize() == text.len()))
                    && let Some(f) = unfinished(text, &tokens, first)
                {
                    return Some(f);
                }
                return Some(failure(text, error.location.to_usize().min(text.len())));
            }
        };
        match token {
            Tok::Semi | Tok::Newline | Tok::EndOfFile => {
                if !tokens.is_empty() {
                    if matches!(token, Tok::Semi) && !matches!(tokens[0].0, Tok::From | Tok::Import)
                    {
                        return Some(failure(text, tokens[0].1.start().to_usize()));
                    }
                    if let Some(f) = statement(text, &tokens, first) {
                        return Some(f);
                    }
                    first = false;
                    tokens.clear();
                }
            }
            Tok::Indent | Tok::Dedent => {}
            _ => tokens.push((token, span)),
        }
    }
    statement(text, &tokens, first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_first_docstring_imports_and_literal_exports_are_accepted() {
        assert_eq!(
            read(
                "((\n r\"Doc \" u'''strings'''\n))\nfrom .import(x); import os\n__all__ = [u'x', 'a#b', 'c]d']"
            ),
            None
        );
        for (source, line, message) in [
            ("(\n f'{call()}'\n)", 2, "f'{call()}'"),
            ("(\n 'ok'\n) + 1", 3, ") + 1"),
            ("(\n)", 2, ")"),
            ("('a'\n call())", 2, "call())"),
            ("import x\n'doc'", 2, "'doc'"),
            ("__all__=[\n 'a',\n fn(), # comment\n]", 3, "fn(),"),
            ("import x; print(1)", 1, "print(1)"),
            ("import x \\\n# note\nprint(1)", 3, "print(1)"),
            ("'hello' \\\n call()", 2, "call()"),
        ] {
            assert_eq!(read(source), Some(Finding::new(line, message)), "{source}");
        }
    }

    #[test]
    fn unfinished_constructs_report_at_file_scope() {
        for (source, message) in [
            ("((r'doc')", "unclosed parenthesized docstring"),
            ("'''unclosed\n", "unclosed docstring"),
            ("__all__=['x]', # ]\n", "unclosed __all__ list"),
            (
                "from .a import (\n x, # )\n",
                "unclosed parenthesized import",
            ),
            ("import os, \\\n", "unfinished import continuation"),
            (
                "from .m import x, \\\n y, \\",
                "unfinished import continuation",
            ),
        ] {
            assert_eq!(read(source), Some(Finding::new(0, message)), "{source}");
        }
    }
}
