//! A lexical declaration reader. Mask literals and comments without changing
//! byte offsets, then balance signatures independently of language keywords.
use super::*;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Serialize, Debug)]
pub(super) struct Symbol {
    pub name: String,
    pub kind: String,
    pub parameters: Vec<String>,
    pub return_type: Option<String>,
    pub throws: bool,
    pub line: usize,
    #[serde(skip)]
    pub start: usize,
    #[serde(skip)]
    pub docs: usize,
    #[serde(skip)]
    pub doc_end: usize,
}

pub(super) fn language(path: &str) -> Option<&'static str> {
    Some(match path.rsplit_once('.')?.1 {
        "rs" => "rust",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "py" | "pyi" => "python",
        "ts" | "tsx" => "typescript",
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" => "c",
        _ => return None,
    })
}

static DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:pub(?:\([^)]*\))?|public|protected|private|internal|export|default|open|final|sealed|data|abstract|async|unsafe|static|inline|override|suspend|extern|const|mutating|readonly|virtual|fileprivate|nonisolated)\s+)*(?P<kind>package|namespace|mod|struct|class|enum(?: class)?|trait|interface|protocol|object|fn|fun|func|function|def)\s+(?:<[^>]*>\s*)?(?P<name>[\w.]+)").unwrap()
});
static C_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:template\s*<[^>]+>\s*)?(?:static\s+|inline\s+|virtual\s+|extern\s+)*(?P<ret>[\w:<>]+(?:\s+[\w:<>]+)*[\s*&]+)(?P<name>[\w:]+)\s*\(").unwrap()
});
static TS_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:export|abstract|static|async|public|private|protected|readonly)\s+)*(?:(?:const|let|var)\s+)?(?P<name>\w+)\s*(?:=\s*(?:async\s+)?)?(?:<[^>]*>)?\(").unwrap()
});

pub(super) fn mask(text: &str, lang: &str) -> Result<String> {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    while i < bytes.len() {
        if i % 8192 == 0 {
            check_cancelled()?;
        }
        let start = i;
        let rest = &bytes[i..];
        if (lang == "python" && bytes[i] == b'#') || (lang != "python" && rest.starts_with(b"//")) {
            i += rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
        } else if lang != "python" && rest.starts_with(b"/*") {
            i += 2;
            let mut depth = 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else if matches!(lang, "rust" | "swift" | "kotlin")
                    && bytes[i..].starts_with(b"/*")
                {
                    depth += 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if lang == "rust" && bytes[i] == b'r' && rest.get(1) == Some(&b'#') {
            let hashes = rest[1..].iter().take_while(|b| **b == b'#').count();
            if rest.get(1 + hashes) != Some(&b'"') {
                i += 1;
                continue;
            }
            i += 2 + hashes;
            while i < bytes.len() {
                let quote = bytes[i] == b'"';
                i += 1;
                if quote && bytes[i..].starts_with(&rest[1..1 + hashes]) {
                    i += hashes;
                    break;
                }
            }
        } else if matches!(bytes[i], b'"' | b'\'' | 96) {
            if lang == "rust"
                && bytes[i] == b'\''
                && rest.get(2) != Some(&b'\'')
                && rest.get(1) != Some(&b'\\')
            {
                i += 1;
                continue;
            }
            let len = if rest.starts_with(b"\"\"\"") || rest.starts_with(b"'''") {
                3
            } else {
                1
            };
            i += len;
            while i < bytes.len() {
                if bytes[i..].starts_with(&rest[..len]) {
                    i += len;
                    break;
                }
                i = (i + if bytes[i] == b'\\' { 2 } else { 1 }).min(bytes.len());
            }
        } else {
            i += 1;
            continue;
        }
        for b in &mut out[start..i] {
            if *b != b'\n' && *b != b'\r' {
                *b = b' ';
            }
        }
    }
    Ok(String::from_utf8(out).unwrap())
}

fn parameters(sig: &str, lang: &str) -> Option<(Vec<String>, usize)> {
    let open = sig.find(['(', '{', ';'])?;
    if sig.as_bytes()[open] != b'(' {
        return None;
    }
    let mut depth = 0usize;
    let mut start = open + 1;
    let mut names = vec![];
    for (i, c) in sig.char_indices().skip_while(|(i, _)| *i <= open) {
        match c {
            ')' | ',' if depth == 0 => {
                let param = sig[start..i].split('=').next()?.trim();
                let name = if lang == "c" {
                    param
                        .split_whitespace()
                        .next_back()
                        .unwrap_or("")
                        .trim_start_matches(['*', '&'])
                        .split('[')
                        .next()?
                } else {
                    param
                        .split(':')
                        .next()?
                        .split_whitespace()
                        .next_back()
                        .unwrap_or("")
                        .trim_matches(['&', '*', '?', '.'])
                };
                if !matches!(name, "" | "void" | "self" | "cls" | "_" | "/") {
                    names.push(name.to_string());
                }
                if c == ')' {
                    return Some((names, i + 1));
                }
                start = i + 1;
            }
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

fn preceding(text: &str, masked: &str, offset: usize, lang: &str) -> usize {
    let before = &text[..offset];
    let end = before.trim_end().len();
    if end == 0 {
        return offset;
    }
    let mut start = offset;
    if before[..end].ends_with("*/") && lang != "python" {
        if let Some(i) = before[..end - 2].rfind("/*") {
            let line = before[..i].rfind('\n').map_or(0, |p| p + 1);
            if before[line..i].trim().is_empty()
                && masked[line..offset].trim().is_empty()
                && !before[i + 2..end - 2].contains("*/")
            {
                return line;
            }
        }
    } else {
        let mut pos = offset;
        for line in before.split_inclusive('\n').rev() {
            pos -= line.len();
            let l = line.trim_start();
            if l.starts_with("///")
                || (lang == "python"
                    && l.starts_with('#')
                    && !l.starts_with("#!")
                    && !l.contains("coding:"))
            {
                start = pos;
            } else if !l.is_empty() || start != offset {
                break;
            }
        }
    }
    start
}

// Keep the delimiters of a Python docstring outside its replacement range.
fn docstring(text: &str, after: usize) -> Option<(usize, usize)> {
    let (signature, rest) = text[after..].split_once('\n')?;
    if !signature.trim_end().ends_with(':') {
        return None;
    }
    let body = rest.trim_start();
    let quote = ["\"\"\"", "\'\'\'"]
        .into_iter()
        .find(|q| body.starts_with(q))?;
    let start = text.len() - body.len() + quote.len();
    let end = start + text[start..].find(quote)?;
    if !text[end + quote.len()..]
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .is_empty()
    {
        return None;
    }
    Some((start, end))
}

pub(super) fn scan(text: &str, lang: &str) -> Result<Vec<Symbol>> {
    let masked = mask(text, lang)?;
    let mut out = vec![];
    let mut offset = 0;
    let mut attr = None;
    let mut depth = 0usize;
    let mut parents: Vec<(usize, String)> = vec![];
    let mut skip = 0;
    for (line_no, line) in masked.split_inclusive('\n').enumerate() {
        check_cancelled()?;
        let line_start = offset;
        offset += line.len();
        let code = line.trim_start();
        let indent = line.len() - code.len();
        let at = line_start + indent;
        let enclosing = depth;
        for b in line.bytes() {
            match b {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        if code.is_empty() {
            continue;
        }
        if code.starts_with("#[") || code.starts_with('@') {
            attr.get_or_insert(line_start);
            continue;
        }
        let start = attr.take().unwrap_or(line_start);
        if at < skip {
            continue;
        }
        parents.retain(|(level, _)| {
            if lang == "python" {
                indent > *level
            } else {
                enclosing > *level
            }
        });
        if code.starts_with("impl ") || code.starts_with("impl<") {
            parents.push((enclosing, "impl".into()));
            continue;
        }
        let mut ret = None;
        let (mut kind, name, after) = if let Some(c) = DECL.captures(code) {
            let kind = match c.name("kind").unwrap().as_str() {
                "fn" | "fun" | "def" | "func" => "function",
                "mod" | "namespace" => "module",
                "enum class" => "enum",
                s => s,
            };
            (
                kind,
                &code[c.name("name").unwrap().range()],
                c.get(0).unwrap().end(),
            )
        } else if lang == "c"
            && let Some(c) = C_FN.captures(code)
        {
            if matches!(
                c["ret"].trim(),
                "return" | "if" | "while" | "switch" | "for" | "new" | "throw"
            ) {
                continue;
            }
            ret = Some(c["ret"].trim().into());
            (
                "function",
                &code[c.name("name").unwrap().range()],
                c.get(0).unwrap().end() - 1,
            )
        } else if lang == "typescript"
            && let Some(c) = TS_FN.captures(code)
            && (code.contains("=>")
                || parents
                    .last()
                    .is_some_and(|(level, _)| enclosing == *level + 1))
            && !matches!(&c["name"], "if" | "while" | "switch" | "for" | "catch")
        {
            (
                "function",
                &code[c.name("name").unwrap().range()],
                c.get(0).unwrap().end() - 1,
            )
        } else {
            continue;
        };
        let mut throws = false;
        if kind == "function" {
            if parents.last().is_some_and(|(_, k)| k != "module") {
                kind = "method";
            }
        } else if matches!(
            kind,
            "struct" | "class" | "enum" | "trait" | "interface" | "protocol" | "object" | "module"
        ) && (lang == "python" || code.contains('{'))
        {
            parents.push((
                if lang == "python" { indent } else { enclosing },
                kind.into(),
            ));
        }
        let parameters = if matches!(kind, "function" | "method") {
            let sig = &masked[at + after..];
            let end = (0..=sig.len().min(16384))
                .rev()
                .find(|&n| sig.is_char_boundary(n))
                .unwrap();
            let sig = &sig[..end];
            let Some((names, end)) = parameters(sig, lang) else {
                continue;
            };
            skip = at + after + end;
            let tail = sig[end..].trim_start();
            throws = tail.starts_with("throws") || tail.starts_with("rethrows");
            let tail = tail
                .trim_start_matches("rethrows")
                .trim_start_matches("throws")
                .trim_start();
            if let Some(t) = tail.strip_prefix("->").or_else(|| tail.strip_prefix(':')) {
                let ty = t
                    .split(['{', ';', '=', '\n'])
                    .next()
                    .unwrap()
                    .trim()
                    .trim_end_matches(':')
                    .trim();
                if !ty.is_empty() {
                    ret = Some(ty.into());
                }
            }
            names
        } else {
            vec![]
        };
        let (docs, doc_end) = if lang == "python" {
            docstring(text, skip.max(at + after))
        } else {
            None
        }
        .unwrap_or_else(|| (preceding(text, &masked, start, lang), start));
        out.push(Symbol {
            name: name.to_string(),
            kind: kind.to_string(),
            parameters,
            return_type: ret,
            throws,
            line: line_no + 1,
            start,
            docs,
            doc_end,
        });
        if out.len() > 4096 {
            return Err(invalid("too many declarations in one file"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signatures_and_literals() {
        for (lang, text, ty) in [
            (
                "rust",
                "/* pub fn fake() {} */\npub async fn lend(\n item: Map<A,B>,\n) -> Result<(), E> {}",
                "Result<(), E>",
            ),
            (
                "kotlin",
                "suspend fun lend(item: Item): Boolean = true",
                "Boolean",
            ),
            (
                "swift",
                "public func lend(_ item: Item) throws -> Bool {}",
                "Bool",
            ),
            (
                "typescript",
                "export function lend(item: Item): boolean {}",
                "boolean",
            ),
            (
                "typescript",
                "export const lend = (item: Item): boolean => true",
                "boolean",
            ),
            (
                "python",
                "async def lend(item: Item) -> bool:\n    pass",
                "bool",
            ),
            ("c", "int lend(const Item *item);", "int"),
            ("c", "bool lend(const Item& item) {}", "bool"),
        ] {
            let symbols = scan(text, lang).unwrap();
            assert_eq!(symbols.len(), 1, "{text}");
            assert_eq!(symbols[0].name, "lend");
            assert_eq!(symbols[0].parameters, ["item"]);
            assert_eq!(symbols[0].return_type.as_deref(), Some(ty));
        }
    }
}
