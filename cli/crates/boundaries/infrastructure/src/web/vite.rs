//! Vite literal aliases. Keep runtime expressions inside nested calls and
//! interpolations, while skipping TypeScript arguments and assertions.
use super::lexer::{Kind, Token};

fn angles(tokens: &[Token<'_>], start: usize) -> Option<usize> {
    let mut depth = 1;
    let mut i = start + 1;
    while let Some(t) = tokens.get(i) {
        match t.code() {
            "<" => depth += 1,
            ">" => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            "{" | "[" | "(" | "${" => i = t.pair?,
            "}" | "]" | ")" | ";" | "&&" | "||" => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

/// A comparison can also be followed by a call or a parenthesized value.
/// Runtime operators, calls and statement bodies disqualify a type argument.
fn possible_type(tokens: &[Token<'_>], start: usize, end: usize) -> bool {
    let mut i = start + 1;
    while i < end {
        let prev = tokens[i - 1].code();
        let code = tokens[i].code();
        let next = tokens[i + 1].code();
        if tokens[i].kind == Kind::Regex
            || (tokens[i].kind == Kind::Template && tokens[i - 1].kind == Kind::Word)
        {
            return false;
        }
        match code {
            "import" if next == "(" => {
                let close = tokens[i + 1].pair.unwrap_or(end);
                if close >= end || tokens[i + 2].kind != Kind::String {
                    return false;
                }
                if close > i + 3 {
                    if tokens[i + 3].code() != "," {
                        return false;
                    }
                    if close > i + 4 {
                        let options = &tokens[i + 4];
                        if options.code() != "{"
                            || options.pair != Some(close - 1)
                            || tokens[i + 5].code() != "with"
                            || tokens[i + 6].code() != ":"
                            || tokens[i + 7].code() != "{"
                        {
                            return false;
                        }
                        let Some(value_end) = tokens[i + 7].pair else {
                            return false;
                        };
                        if value_end + 2 != close
                            && !(value_end + 3 == close && tokens[value_end + 1].code() == ",")
                        {
                            return false;
                        }
                    }
                }
                i = if tokens[close + 1].code() == "." {
                    close + 1
                } else {
                    close
                };
            }
            "=>" if prev != ")" => return false,
            ":" if prev == ")" => return false,
            "," if prev != "}" => return false,
            ">" if tokens[i + 1].kind == Kind::Word || tokens[i + 1].literal() || next == "${" => {
                return false;
            }
            "<" if next == "<" => return false,
            "${" if tokens[i]
                .pair
                .is_some_and(|j| tokens[i + 1..j].iter().any(|t| t.code() == "<")) =>
            {
                return false;
            }
            "-" if matches!(prev, "}" | "]" | ")") => return false,
            "[" if tokens[i - 1].line < tokens[i].line => return false,
            "." if tokens[i - 1].literal() || matches!(prev, ")" | ".") => return false,
            "void" | "typeof"
                if next == "{" || (code == "void" && tokens[i + 1].kind == Kind::Word) =>
            {
                return false;
            }
            "satisfies" | "instanceof" | "in" => return false,
            "(" if matches!(prev, "]" | ")" | "!" | ">")
                || tokens[i - 1].kind == Kind::Word
                    && !matches!(prev, "typeof" | "keyof" | "readonly" | "is" | "new") =>
            {
                return false;
            }
            "." if matches!(prev, "]" | "import" | "new" | ">" | "super") || next == "#" => {
                return false;
            }
            "{" if matches!(prev, ")" | "=>" | "return" | "yield") => return false,
            "as" if prev != "in" => return false,
            "new"
                if next != "("
                    || tokens[i + 1]
                        .pair
                        .is_none_or(|j| tokens.get(j + 1).is_none_or(|t| t.code() != "=>")) =>
            {
                return false;
            }
            "?" if !tokens[start + 1..i].iter().any(|t| t.code() == "extends") => return false,
            "!" | "~" | "+" | "*" | "^" | "/" | "%" | "&&" | "||" | "=" | "++" | "--"
            | "delete" | "return" | "super" | "yield" | "await" | "function" | "class" => {
                return false;
            }
            _ => {}
        }
        i += 1;
    }
    true
}

fn type_end(tokens: &[Token<'_>], start: usize) -> Option<usize> {
    let end = angles(tokens, start)?;
    let prev = tokens.get(start.checked_sub(1)?)?;
    let after = tokens.get(end + 1);
    let prefix = matches!(
        prev.code(),
        ":" | "="
            | "!"
            | "("
            | "["
            | "{"
            | ","
            | "?"
            | "+"
            | "-"
            | "~"
            | "return"
            | "throw"
            | "as"
            | "satisfies"
            | "|"
            | "&"
            | "||"
            | "&&"
            | "<"
            | ">"
            | "else"
            | "do"
            | ";"
            | "void"
            | "typeof"
            | "await"
            | "delete"
            | "yield"
            | "..."
            | "${"
    );
    if prefix {
        return Some(end);
    }
    if prev.code() == "}"
        || (prev.code() == ")"
            && prev
                .pair
                .is_some_and(|j| j > 0 && matches!(tokens[j - 1].code(), "if" | "while" | "for")))
    {
        return Some(end);
    }
    // A comma in the angle list itself cannot be an operand in a
    // comparison. Commas inside nested expressions do not establish this.
    let mut j = start + 1;
    while j < end {
        match tokens[j].code() {
            "," => return Some(end),
            "{" | "[" | "(" | "${" => j = tokens[j].pair?,
            _ => {}
        }
        j += 1;
    }
    let first = &tokens[start + 1];
    if first.code() == "{" && first.pair == Some(end - 1) && !after.is_some_and(|t| t.code() == "[")
    {
        return Some(end);
    }
    if after.is_some_and(|t| {
        matches!(t.code(), "[" | "{" | "+" | "-") || t.kind == Kind::Word || t.literal()
    }) || !possible_type(tokens, start, end)
    {
        return None;
    }
    Some(end)
}

/// A literal replacement is checked even if the selector is computed.
/// Retain simple object and array aliases for subsequent source imports.
pub(super) fn aliases<'a>(
    tokens: &'a [Token<'_>],
    ts: bool,
) -> Vec<(Option<&'a str>, &'a Token<'a>)> {
    let mut paths: Vec<(Option<&str>, &Token<'_>)> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let key = &tokens[i];
        let prev = i.checked_sub(1).map_or("", |j| tokens[j].code());
        i += 1;
        if key.value != "alias" || prev == "." {
            continue;
        }
        if prev == "["
            && key.literal()
            && i >= 3
            && matches!(tokens[i - 3].code(), "{" | "," | ";")
            && tokens.get(i).is_some_and(|t| t.code() == "]")
        {
            i += 1;
        }
        if tokens.get(i).is_none_or(|t| t.code() != ":") {
            continue;
        }
        i += 1;
        let start = i;
        let mut depth = 0;
        let mut find = None;
        let mut replacement: Option<usize> = None;
        while let Some(t) = tokens.get(i) {
            let prev = tokens[i - 1].code();
            match t.code() {
                "<" if ts => {
                    if let Some(end) = type_end(tokens, i) {
                        i = end;
                    }
                }
                "as" | "satisfies" if ts && prev != "." => {
                    if let Some(next) = tokens.get(i + 1) {
                        match next.code() {
                            "import" if tokens.get(i + 2).is_some_and(|t| t.code() == "(") => {
                                i = tokens[i + 2].pair.unwrap_or(i)
                            }
                            "{" | "[" | "(" => i = next.pair.unwrap_or(i),
                            _ if next.literal() => i += 1,
                            _ => {}
                        }
                    }
                }
                "{" | "[" | "(" | "${" => depth += 1,
                "," | ";" | ")" | "]" | "}" if depth == 0 => break,
                ")" | "]" | "}" => {
                    if t.code() == "}" && depth == 2 && tokens[start].code() == "[" {
                        if let Some(index) = replacement.take() {
                            paths[index] = (find, paths[index].1);
                        }
                        find = None;
                    }
                    depth -= 1;
                }
                _ if t.literal() => {
                    let selector = prev == ":" && tokens[i - 2].value == "find";
                    let key = matches!(prev, "{" | ",")
                        && tokens.get(i + 1).is_some_and(|t| t.code() == ":");
                    let direct = prev == ":"
                        && matches!(tokens[i - 3].code(), "{" | ",")
                        && tokens
                            .get(i + 1)
                            .is_some_and(|next| matches!(next.code(), "," | "}"));
                    if direct && depth == 2 && tokens[start].code() == "[" {
                        if selector {
                            find = Some(t.value.as_ref());
                        }
                        if tokens[i - 2].value == "replacement" {
                            replacement = Some(paths.len());
                        }
                    }
                    if !selector && !key {
                        let name = (direct && depth == 1 && tokens[start].code() == "{")
                            .then(|| tokens[i - 2].value.as_ref());
                        paths.push((name, t));
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    paths
}
