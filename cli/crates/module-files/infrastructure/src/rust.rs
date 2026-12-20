//! Token groups keep nested attributes, strings and macro arguments opaque.
use module_files_domain::Finding;
use shared_syntax_infrastructure::{
    proc_macro2::{Delimiter, TokenStream, TokenTree},
    syn,
};

fn punct(token: &TokenTree, ch: char) -> bool {
    matches!(token,TokenTree::Punct(p) if p.as_char()==ch)
}

fn skip_attributes(mut items: &[TokenTree]) -> &[TokenTree] {
    while let Some((hash, rest)) = items.split_first()
        && punct(hash, '#')
    {
        let rest = if rest.first().is_some_and(|t| punct(t, '!')) {
            &rest[1..]
        } else {
            rest
        };
        let Some((TokenTree::Group(group), tail)) = rest.split_first() else {
            break;
        };
        if group.delimiter() != Delimiter::Bracket {
            break;
        }
        items = tail;
    }
    items
}

fn setup(tokens: &[TokenTree]) -> bool {
    matches!(tokens,[TokenTree::Ident(module),a,b,TokenTree::Ident(name),bang,TokenTree::Group(group),semi]
        if module=="uniffi" && punct(a,':') && punct(b,':') && name=="setup_scaffolding"
        && punct(bang,'!') && group.delimiter()==Delimiter::Parenthesis && punct(semi,';'))
}

fn fragment(text: &str, items: &[TokenTree]) -> Finding {
    let first = items[0].span();
    let mut at = first;
    let mut prefix = String::new();
    if let TokenTree::Ident(vis) = &items[0]
        && vis == "pub"
    {
        let offset = if matches!(items.get(1),Some(TokenTree::Group(g)) if g.delimiter()==Delimiter::Parenthesis)
        {
            2
        } else {
            1
        };
        if let Some(token) = items.get(offset)
            && token.span().start().line != first.start().line
        {
            prefix.push_str(
                &text[first.byte_range().start..items[offset - 1].span().byte_range().end],
            );
            prefix.push(' ');
            at = token.span();
        }
    }
    let line = at.start().line;
    let raw = text[at.byte_range().start..].lines().next().unwrap_or("");
    prefix.push_str(raw.trim());
    Finding::new(line, prefix)
}

pub(super) fn read(text: &str, library: bool) -> Vec<Finding> {
    let tokens = match text.parse::<TokenStream>() {
        Ok(tokens) => tokens.into_iter().collect::<Vec<_>>(),
        Err(error) => {
            let span = error.span();
            let at = span.byte_range().start;
            if text[at..].starts_with('[') && text[..at].trim_end_matches('!').ends_with('#') {
                return vec![Finding::new(0, "unclosed Rust attribute")];
            }
            return vec![Finding::new(
                span.start().line,
                text.lines()
                    .nth(span.start().line.saturating_sub(1))
                    .unwrap_or("invalid Rust module")
                    .trim(),
            )];
        }
    };
    let mut result = Vec::new();
    let mut setups = 0;
    for chunk in tokens.split_inclusive(|t| punct(t, ';')) {
        let items = skip_attributes(chunk);
        if items.is_empty() {
            continue;
        }
        if library && setup(items) {
            setups += 1;
            continue;
        }
        if result.is_empty() {
            let stream = items.iter().cloned().collect();
            if !matches!(
                syn::parse2::<syn::Item>(stream),
                Ok(syn::Item::Use(_)
                    | syn::Item::Mod(syn::ItemMod {
                        content: None,
                        unsafety: None,
                        ..
                    }))
            ) {
                result.push(fragment(text, items));
            }
        }
    }
    if setups > 1 {
        result.push(Finding::new(0, "more than one uniffi::setup_scaffolding!"));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attributes_and_visibility_are_not_items() {
        let ok = r##"#![doc = r#"]"#]
            mod é; #[cfg(test)] pub (crate) mod
              r#type;
            pub // export
            use{std::io,std::fmt};"##;
        assert!(read(ok, false).is_empty());
        assert_eq!(
            read("pub\nuse x; fn bad() {}", false),
            [Finding::new(2, "fn bad() {}")]
        );
        assert_eq!(
            read("pub\nfn bad() {}", false),
            [Finding::new(2, "pub fn bad() {}")]
        );
        assert_eq!(
            read("#[cfg(test)\n", false),
            [Finding::new(0, "unclosed Rust attribute")]
        );
    }
    #[test]
    fn only_libraries_allow_one_setup() {
        let setup = "uniffi::setup_scaffolding!();";
        assert_eq!(read(setup, false).len(), 1);
        assert!(read(setup, true).is_empty());
        assert_eq!(
            read(&setup.repeat(2), true),
            [Finding::new(0, "more than one uniffi::setup_scaffolding!")]
        );
        assert_eq!(read("pub mod inline { fn f() {} }", true).len(), 1);
    }
}
