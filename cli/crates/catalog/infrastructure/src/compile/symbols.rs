//! A lexical declaration reader. Mask literals and comments without changing
//! byte offsets, then balance signatures independently of language keywords.
use super::*;
use shared_text_infrastructure::regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

#[derive(Serialize, Debug)]
#[serde(crate = "shared_serialization_infrastructure::serde")]
pub(super) struct Symbol {
    pub name: String,
    pub kind: String,
    pub annotations: Vec<String>,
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
    #[serde(skip)]
    pub body_indent: Option<String>,
    #[serde(skip)]
    pub short_kdoc: bool,
    #[serde(skip)]
    pub inferred_return: bool,
    #[serde(skip)]
    pub destructured: bool,
}

pub(super) fn language(path: &str) -> Option<&'static str> {
    Some(match path.rsplit_once('.')?.1 {
        "rs" => "rust",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "wgsl" => "wgsl",
        "py" | "pyi" => "python",
        "ts" | "tsx" => "typescript",
        "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh" => "c",
        "goose" => "goose",
        _ => return None,
    })
}

static DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:pub(?:\([^)]*\))?|public|protected|private|internal|export|default|open|final|abstract|async|unsafe|static|inline|override|extern|const|mutating|readonly|virtual|fileprivate|nonisolated)\s+)*(?P<kind>package|namespace|mod|struct|class|enum(?: class)?|trait|interface|protocol|object|actor|extension|typealias|type|fn|fun(?: interface)?|func|function|def)\b(?:\s+(?:<[^>]*>\s*)?(?P<name>[\w.]+))?").unwrap()
});
static KOTLIN_MODIFIER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:public|protected|private|internal|expect|actual|final|open|abstract|sealed|override|data|value|inner|annotation|companion|inline|infix|operator|tailrec|suspend|external|const|lateinit)\s+").unwrap()
});
static C_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:template\s*<[^>]+>\s*)?(?:static\s+|inline\s+|virtual\s+|extern\s+)*(?P<ret>[\w:<>]+(?:\s+[\w:<>]+)*[\s*&]+)(?P<name>[\w:]+)\s*\(").unwrap()
});
static TS_FN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)^
        (?:(?:export|abstract|static|async|public|private|protected|readonly)\s+)*
        (?:(?:const|let|var)\s+)?(?P<name>[\w$]+)\s*
        (?P<op>[:=(<])",
    )
    .unwrap()
});
static TS_ARROW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*=\s*(?:async\s+)?(?P<arrow>[(<]|[\w$]+\s*=>)").unwrap());
static C_CALLBACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\(\s*(?:\w+\s+)?[*&]+\s*(?:(?:const|volatile|restrict)\s+)*(\w+)\s*\)\s*\(")
        .unwrap()
});

fn c_raw_string_len(s: &[u8]) -> Option<usize> {
    let quote = if s.starts_with(b"R\"") {
        1
    } else if s.starts_with(b"u8R\"") {
        3
    } else if s.starts_with(b"uR\"") || s.starts_with(b"UR\"") || s.starts_with(b"LR\"") {
        2
    } else {
        return None;
    };
    let delim_start = quote + 1;
    let mut open = delim_start;
    while open < s.len() && open - delim_start <= 16 {
        let b = s[open];
        if b == b'(' {
            break;
        }
        if matches!(b, b')' | b'\\' | b' ' | b'\t' | b'\n' | b'\r') || !(0x21..=0x7e).contains(&b) {
            return None;
        }
        open += 1;
    }
    if open >= s.len() || s[open] != b'(' || open - delim_start > 16 {
        return None;
    }
    let delim = &s[delim_start..open];
    let mut i = open + 1;
    while i < s.len() {
        if s[i] == b')' && s[i + 1..].starts_with(delim) {
            let end = i + 1 + delim.len();
            if s.get(end) == Some(&b'"') {
                return Some(end + 1);
            }
        }
        i += 1;
    }
    Some(s.len())
}

fn literal_len(s: &[u8]) -> Option<usize> {
    let width = if s.starts_with(b"\"\"\"") || s.starts_with(b"'''") {
        3
    } else {
        1
    };
    let mut i = width;
    while i < s.len() {
        if s[i..].starts_with(&s[..width]) {
            return Some(i + width);
        }
        i += if s[i] == b'\\' { 2 } else { 1 };
    }
    None
}

pub(super) fn mask(text: &str, lang: &str) -> Result<String> {
    mask_source(text, lang, Some(b' '))
}

// Keep a token in place of a Kotlin string so a line ending in an assignment
// to a literal is complete, even when the value spans multiple lines.
pub(super) fn settings_code(text: &str) -> Result<String> {
    mask_source(text, "kotlin", Some(b'_'))
}

pub(super) fn without_comments<'a>(text: &'a str, lang: &str) -> Result<Cow<'a, str>> {
    if text.contains(if lang == "python" { '#' } else { '/' }) {
        Ok(Cow::Owned(mask_source(text, lang, None)?))
    } else {
        Ok(Cow::Borrowed(text))
    }
}

pub(super) struct JsxTag<'a> {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) closing: bool,
    pub(super) name: Option<&'a str>,
    pub(super) self_closing: bool,
}

fn skip_generic_arguments(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'<' => depth += 1,
            b'>' => {
                if i > 0 && matches!(bytes[i - 1], b'-' | b'=') {
                    i += 1;
                    continue;
                }
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            b'{' => {
                let len = group_len(&text[i..])?;
                i += len;
                continue;
            }
            b'"' | b'\'' => {
                let quote = bytes[i];
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] != quote {
                    if bytes[j] == b'\\' {
                        j += 1;
                    }
                    j += 1;
                }
                if j >= bytes.len() {
                    return None;
                }
                i = j + 1;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn jsx_name_end(input: &str, mut pos: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    if bytes.get(pos) == Some(&b'{') {
        let close = input[pos + 1..].find('}')?;
        let inner = &input[pos + 1..pos + 1 + close];
        if inner.is_empty()
            || !inner
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
        {
            return None;
        }
        pos = pos + 1 + close + 1;
    } else if bytes.get(pos).is_some_and(|b| b.is_ascii_alphabetic()) {
        while pos < bytes.len()
            && (bytes[pos].is_ascii_alphanumeric() || matches!(bytes[pos], b'_' | b'$'))
        {
            pos += 1;
        }
    } else {
        return None;
    }
    while pos < bytes.len()
        && (bytes[pos].is_ascii_alphanumeric()
            || matches!(bytes[pos], b'_' | b'$' | b'.' | b'-' | b':'))
    {
        pos += 1;
    }
    Some(pos)
}

pub(super) fn jsx_tags(input: &str) -> Vec<JsxTag<'_>> {
    let bytes = input.as_bytes();
    let mut tags = vec![];
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let start = i;
        let mut pos = i + 1;
        let closing = bytes.get(pos) == Some(&b'/');
        if closing {
            pos += 1;
        }
        if bytes.get(pos) == Some(&b'>') {
            tags.push(JsxTag {
                start,
                end: pos + 1,
                closing,
                name: None,
                self_closing: false,
            });
            i = pos + 1;
            continue;
        }
        let Some(name_end) = jsx_name_end(input, pos) else {
            i += 1;
            continue;
        };
        let name = &input[pos..name_end];
        pos = name_end;
        if bytes.get(pos) == Some(&b'<') {
            let Some(len) = skip_generic_arguments(&input[pos..]) else {
                i += 1;
                continue;
            };
            pos += len;
        }
        if closing {
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if bytes.get(pos) != Some(&b'>') {
                i += 1;
                continue;
            }
            tags.push(JsxTag {
                start,
                end: pos + 1,
                closing: true,
                name: Some(name),
                self_closing: false,
            });
            i = pos + 1;
            continue;
        }
        let mut self_closing = false;
        let mut end = None;
        while pos < bytes.len() {
            match bytes[pos] {
                b'>' => {
                    end = Some(pos + 1);
                    break;
                }
                b'/' if bytes.get(pos + 1) == Some(&b'>') => {
                    self_closing = true;
                    end = Some(pos + 2);
                    break;
                }
                // Outside an attribute expression or string, these are operators,
                // not part of a JSX tag (e.g. a <i && i> 0).
                b'<' | b'&' | b'|' | b'?' | b';' => break,
                b'"' | b'\'' => {
                    let quote = bytes[pos];
                    pos += 1;
                    while pos < bytes.len() && bytes[pos] != quote {
                        if bytes[pos] == b'\\' {
                            pos += 1;
                        }
                        pos += 1;
                    }
                    if pos < bytes.len() {
                        pos += 1;
                    } else {
                        break;
                    }
                }
                b'{' => {
                    let Some(len) = group_len(&input[pos..]) else {
                        break;
                    };
                    pos += len;
                }
                _ => pos += 1,
            }
        }
        let Some(end) = end else {
            i += 1;
            continue;
        };
        tags.push(JsxTag {
            start,
            end,
            closing: false,
            name: Some(name),
            self_closing,
        });
        i = end;
    }
    tags
}

// A slash or '<' following an operand is an operator. Both regex literals
// and JSX elements can begin an expression, including immediately after return.
pub(super) fn ts_expression_start(prefix: &str) -> bool {
    let prefix = prefix.trim_end();
    prefix.is_empty()
        || prefix.ends_with([
            '=', '(', '[', '{', ',', ':', ';', '!', '?', '&', '|', '>', '~', '+', '-', '*', '%',
            '^',
        ])
        || matches!(
            prefix
                .rsplit(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '$'))
                .next(),
            Some("return" | "throw" | "case" | "yield" | "typeof" | "await" | "default")
        )
}

fn ts_regex_len(prefix: &str, rest: &[u8]) -> Option<usize> {
    if !ts_expression_start(prefix) {
        return None;
    }
    let mut class = false;
    let mut escaped = false;
    for (i, &b) in rest.iter().enumerate().skip(1) {
        if matches!(b, b'\n' | b'\r') {
            break;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' => escaped = true,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return Some(i + 1),
            _ => {}
        }
    }
    None
}

fn mask_source(text: &str, lang: &str, literal_fill: Option<u8>) -> Result<String> {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    // Lex nested expressions until the matching brace resumes the literal.
    // Kotlin expressions stay visible for rendering. Mask whole TS templates.
    let mut interpolations = Vec::<(usize, usize)>::new();
    // A paired element introduces prose between tags, except inside {...}.
    // Keep the tags themselves visible to the template renderer.
    let tags = if lang == "typescript" && text.contains("</") {
        jsx_tags(text)
    } else {
        vec![]
    };
    let mut closes = BTreeMap::new();
    for tag in tags.iter().filter(|t| t.closing) {
        closes.insert(tag.name, tag.start);
    }
    let mut tags = tags.into_iter().peekable();
    let mut elements = Vec::new();
    let mut braces = 0usize;
    let mut tag_end = 0;
    let mut i = 0;
    while i < bytes.len() {
        if i % 8192 == 0 {
            check_cancelled()?;
        }
        let start = i;
        let rest = &bytes[i..];
        if lang == "typescript" && i >= tag_end {
            if bytes[i] == b'<' {
                while tags.peek().is_some_and(|t| t.start < i) {
                    tags.next();
                }
                if let Some(tag) = tags.next_if(|t| t.start == i) {
                    tag_end = tag.end;
                    if tag.closing {
                        if elements.last() == Some(&(tag.name, braces)) {
                            elements.pop();
                        }
                    } else if !tag.self_closing
                        && (elements.last().is_some_and(|&(_, level)| level == braces)
                            || ts_expression_start(&text[..i]))
                        && closes.get(&tag.name).is_some_and(|&end| end >= tag.end)
                    {
                        elements.push((tag.name, braces));
                    }
                }
            } else if bytes[i] != b'{' && elements.last().is_some_and(|&(_, level)| level == braces)
            {
                i += rest
                    .iter()
                    .position(|b| matches!(b, b'<' | b'{'))
                    .unwrap_or(rest.len());
                if let Some(fill) = literal_fill {
                    for b in &mut out[start..i] {
                        if !matches!(*b, b'\n' | b'\r') {
                            *b = fill;
                        }
                    }
                }
                continue;
            }
        }
        if (lang == "python" && bytes[i] == b'#') || (lang != "python" && rest.starts_with(b"//")) {
            loop {
                i += bytes[i..]
                    .iter()
                    .position(|b| *b == b'\n')
                    .unwrap_or(bytes.len() - i);
                if lang != "c"
                    || i == bytes.len()
                    || !text[..i]
                        .trim_end_matches(['\r', ' ', '\t'])
                        .ends_with('\\')
                {
                    break;
                }
                i += 1;
            }
        } else if lang != "python" && rest.starts_with(b"/*") {
            i += 2;
            let mut depth = 1;
            while i < bytes.len() && depth > 0 {
                if bytes[i..].starts_with(b"*/") {
                    depth -= 1;
                    i += 2;
                } else if matches!(lang, "rust" | "swift" | "kotlin" | "wgsl" | "goose")
                    && bytes[i..].starts_with(b"/*")
                {
                    depth += 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if lang == "goose" && rest.starts_with(b"\"\"\"") {
            // Backslashes are ordinary data inside Goose raw strings.
            i += rest[3..]
                .windows(3)
                .position(|part| part == b"\"\"\"")
                .map_or(rest.len(), |end| end + 6);
        } else if lang == "kotlin" && bytes[i] == b'`' {
            // Escaped identifiers are visible tokens, including spaces and apostrophes.
            i += 1 + rest[1..]
                .iter()
                .position(|b| matches!(b, b'`' | b'\n'))
                .map_or(rest.len() - 1, |n| n + 1);
            continue;
        } else if matches!(lang, "kotlin" | "typescript")
            && (bytes[i] == if lang == "typescript" { b'`' } else { b'"' }
                || bytes[i] == b'}' && interpolations.last().is_some_and(|&(_, depth)| depth == 0))
        {
            let width = if bytes[i] == b'}' {
                i += 1;
                interpolations.pop().unwrap().0
            } else {
                let width = if rest.starts_with(b"\"\"\"") { 3 } else { 1 };
                i += width;
                width
            };
            let delimiter = if lang == "typescript" {
                b"`".as_slice()
            } else {
                &b"\"\"\""[..width]
            };
            while i < bytes.len() {
                if bytes[i..].starts_with(delimiter) {
                    i += width;
                    break;
                }
                if bytes[i..].starts_with(b"${") {
                    interpolations.push((width, 0));
                    i += 2;
                    break;
                }
                i += if width == 1 && bytes[i] == b'\\' && i + 1 < bytes.len() {
                    2
                } else {
                    1
                };
            }
        } else if lang == "c"
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            && let Some(len) = c_raw_string_len(rest)
        {
            i += len;
        } else if lang == "rust" && bytes[i] == b'r' && matches!(rest.get(1), Some(b'#' | b'"')) {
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
        } else if lang == "python"
            && matches!(bytes[i], b'r' | b'R' | b'u' | b'U')
            && matches!(rest.get(1), Some(b'"' | b'\''))
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
        {
            i += 1 + literal_len(&rest[1..]).unwrap_or(rest.len() - 1);
        } else if lang == "typescript"
            && bytes[i] == b'/'
            && let Some(len) = ts_regex_len(&text[..i], rest)
        {
            i += len;
            if literal_fill.is_none() {
                continue;
            }
        } else if lang == "c"
            && bytes[i].is_ascii_digit()
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_')
        {
            // Consume digit separators as part of the numeric token. A
            // character literal with an encoding prefix (u8'a') stays intact.
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric()
                    || bytes[i] == b'\'' && bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit))
            {
                i += 1;
            }
            continue;
        } else if matches!(bytes[i], b'"' | b'\'' | b'`') {
            if lang == "rust"
                && bytes[i] == b'\''
                && rest.get(2) != Some(&b'\'')
                && rest.get(1) != Some(&b'\\')
            {
                i += 1;
                continue;
            }
            i += literal_len(rest).unwrap_or(rest.len());
        } else {
            if lang == "typescript" && interpolations.is_empty() {
                match bytes[i] {
                    b'{' => braces += 1,
                    b'}' => braces = braces.saturating_sub(1),
                    _ => {}
                }
            }
            if let Some((_, depth)) = interpolations.last_mut() {
                match bytes[i] {
                    b'{' => *depth += 1,
                    b'}' => *depth -= 1,
                    _ => {}
                }
            }
            if literal_fill.is_some()
                && lang == "typescript"
                && !interpolations.is_empty()
                && !matches!(bytes[i], b'\n' | b'\r')
            {
                out[i] = b' ';
            }
            i += 1;
            continue;
        }
        let fill = if matches!(bytes[start], b'#' | b'/') {
            b' '
        } else if let Some(fill) = literal_fill {
            fill
        } else {
            continue;
        };
        for b in &mut out[start..i] {
            if *b != b'\n' && *b != b'\r' {
                *b = fill;
            }
        }
    }
    Ok(String::from_utf8(out).unwrap())
}

// Count only the matching bracket. In a type bound, the '>' of a function
// arrow doesn't close a generic argument list.
pub(super) fn group_len(s: &str) -> Option<usize> {
    let open = *s.as_bytes().first()?;
    let close = match open {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        _ => return None,
    };
    let mut depth = 0usize;
    for (i, b) in s.bytes().enumerate() {
        if b == open {
            depth += 1;
        } else if b == close && !(b == b'>' && matches!(s.as_bytes()[i - 1], b'-' | b'=')) {
            depth -= 1;
            if depth == 0 {
                return Some(i + 1);
            }
        }
    }
    None
}

fn before_type_annotation(param: &str) -> &str {
    let bytes = param.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'(' | b'[' | b'{' | b'<')
            && let Some(len) = group_len(&param[i..])
        {
            i += len;
            continue;
        }
        if bytes[i] == b'`'
            && let Some(end) = param[i + 1..].find('`')
        {
            i += end + 2;
            continue;
        }
        if bytes[i] == b'=' {
            return &param[..i];
        }
        if bytes[i] == b':' {
            let prev = i > 0 && bytes[i - 1] == b':';
            let next = i + 1 < bytes.len() && bytes[i + 1] == b':';
            if !prev && !next {
                return &param[..i];
            }
            if next {
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    param
}

fn parameter_name(param: &str, lang: &str) -> Option<String> {
    let param = param.trim();
    if lang == "c" {
        let param = param.split('=').next()?.trim();
        let name = if let Some(c) = C_CALLBACK.captures(param) {
            return Some(c[1].to_string());
        } else {
            param
                .split('[')
                .next()?
                .rsplit(['*', '&'])
                .next()?
                .split_whitespace()
                .next_back()?
        };
        return (!matches!(name, "" | "void" | "_" | "/")).then(|| name.to_string());
    }
    let before = before_type_annotation(param).trim();
    if lang == "kotlin"
        && let Some(prefix) = before.strip_suffix('`')
    {
        return Some(prefix.rsplit_once('`')?.1.to_owned());
    }
    if lang == "rust" && !before.starts_with('(') {
        if before.contains(['{', '[']) {
            return None;
        }
        if let Some((_, pattern)) = before.split_once('(') {
            let binding = pattern.strip_suffix(')')?.trim().trim_start_matches("mut ");
            return (binding != "_"
                && !binding.is_empty()
                && binding.chars().all(|c| c.is_alphanumeric() || c == '_'))
            .then(|| binding.to_owned());
        }
    }
    if before.starts_with(['{', '[', '(']) {
        return None;
    }
    let mut name = before
        .split_whitespace()
        .next_back()?
        .trim_matches(['&', '*', '?', '.']);
    if lang == "kotlin" {
        name = name.trim_matches('`');
    }
    (!matches!(name, "" | "void" | "_" | "/") && !(lang == "rust" && name == "self"))
        .then(|| name.to_string())
}

fn parameters(sig: &str, lang: &str, python_method: bool) -> Option<(Vec<String>, usize, bool)> {
    let mut rest = sig.trim_start();
    if lang == "typescript" && !rest.starts_with(['(', '<']) {
        let (single, _) = rest.split_once("=>")?;
        return Some((
            vec![single.trim_end().into()],
            sig.len() - rest.len() + single.len(),
            false,
        ));
    }
    if rest.starts_with('<') {
        rest = rest[group_len(rest)?..].trim_start();
    }
    rest = rest.strip_prefix('(')?;
    let mut names = vec![];
    let first = rest.len();
    let mut destructured = false;
    let mut default = false;
    let mut i = 0;
    loop {
        i += rest[i..].find(['(', '[', '{', '<', ',', ')', '`', '='])?;
        if rest.as_bytes()[i] == b'=' {
            default |= !rest[i..].starts_with("=>");
            i += 1;
            continue;
        }
        if default && rest.as_bytes()[i] == b'<' {
            // A generic invocation can still contain commas in a default.
            // Comparisons and shifts must not absorb the next argument.
            if !rest[i..].starts_with("<<")
                && let Some(len) = group_len(&rest[i..])
                && rest[i + len..].trim_start().starts_with(['(', '{', ':'])
                && !rest[i..i + len].contains('=')
            {
                i += len;
            } else {
                i += if rest[i..].starts_with("<<") { 2 } else { 1 };
            }
            continue;
        }
        if rest.as_bytes()[i] == b'`' {
            i += rest[i + 1..].find('`')? + 2;
            continue;
        }
        if matches!(rest.as_bytes()[i], b',' | b')') {
            let mut param = rest[..i].trim();
            if lang == "rust" {
                while param.starts_with("#[") {
                    param = param[attribute(param)?.1..].trim_start();
                }
            }
            if lang == "c"
                && !(param.is_empty() && rest.len() == first && rest.as_bytes()[i] == b')'
                    || matches!(param, "void" | "...")
                    || c_parameter(param))
            {
                return None;
            }
            let name = parameter_name(param, lang);
            destructured |= lang == "typescript" && param.starts_with(['{', '['])
                || lang == "rust"
                    && name.is_none()
                    && before_type_annotation(param).contains(['{', '(', '[']);
            if let Some(name) = name
                && !(python_method
                    && rest.len() == first
                    && matches!(name.as_str(), "self" | "cls"))
            {
                names.push(name);
            }
            if rest.as_bytes()[i] == b')' {
                return Some((names, sig.len() - rest.len() + i + 1, destructured));
            }
            rest = &rest[i + 1..];
            default = false;
            i = 0;
        } else {
            i += group_len(&rest[i..])?;
        }
    }
}

fn preceding(text: &str, masked: &str, offset: usize, lang: &str) -> usize {
    let before = &text[..offset];
    let end = before.trim_end().len();
    if end == 0 {
        return offset;
    }
    let mut start = offset;
    if before[..end].ends_with("*/") {
        if let Some(i) = before[..end - 2].rfind("/*") {
            let line = before[..i].rfind('\n').map_or(0, |p| p + 1);
            // A leading Goose block is the file header, even without imports.
            if (lang != "goose" || !before[..line].trim().is_empty())
                && before[line..i].trim().is_empty()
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
            if l.starts_with("///") || (lang == "goose" && l.starts_with("//")) {
                start = pos;
            } else if !l.is_empty() || start != offset {
                break;
            }
        }
    }
    start
}

// Replace only a literal in first-statement position. Otherwise insert before
// the first body statement, keeping leading comments and the actual indent.
fn python_body(
    text: &str,
    masked: &str,
    after: usize,
    indent: &str,
) -> Option<(usize, usize, String)> {
    // Function return annotations have already been consumed. Class bases
    // and type parameters can also span lines and contain nested colons.
    let sig = signature(&masked[after..]);
    let tail = return_tail(sig.trim_start(), "python", sig.trim_start());
    let mut pos = after + sig.len() - tail.strip_prefix(':')?.len();
    let mut inline = true;
    for line in text[pos..].split_inclusive('\n') {
        let code = line.trim_start();
        if code.is_empty() || code.starts_with('#') {
            pos += line.len();
            inline = false;
            continue;
        }
        let prefix = &line[..line.len() - code.len()];
        if !inline && prefix.len() <= indent.len() {
            return None;
        }
        let body_indent = if inline {
            format!(
                "{indent}{}",
                if indent.contains('\t') { "\t" } else { "    " }
            )
        } else {
            prefix.into()
        };
        let start = pos + prefix.len();
        let body = &text[start..];
        let literal = body.strip_prefix(['r', 'R', 'u', 'U']).unwrap_or(body);
        if literal.starts_with(['\'', '"']) {
            let end = text.len() - literal.len() + literal_len(literal.as_bytes())?;
            let tail = text[end..].lines().next().unwrap_or("").trim();
            if tail.is_empty() || tail.starts_with(['#', ';']) {
                return Some((start, end, body_indent));
            }
            return None;
        }
        return Some((pos, if inline { start } else { pos }, body_indent));
    }
    None
}

fn signature(text: &str) -> &str {
    let mut end = text.len().min(16384);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(super) fn attribute(text: &str) -> Option<(&str, usize)> {
    if text.starts_with("#[") {
        let end = group_len(&text[1..])? + 1;
        let name = text[2..end - 1]
            .trim_start()
            .split(['(', ' ', '='])
            .next()?;
        return Some((name, end));
    }
    let attr = text.strip_prefix('@')?;
    let len = attr
        .find(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.' | ':'))
        .unwrap_or(attr.len());
    let name = attr[..len].rsplit(['.', ':']).next()?;
    if name.is_empty() {
        return None;
    }
    let rest = attr[len..].trim_start_matches([' ', '\t']);
    let end = if rest.starts_with('(') {
        text.len() - rest.len() + group_len(rest)?
    } else {
        1 + len
    };
    Some((name, end))
}

// A colon inside a nested callback or object belongs to that type, not
// the enclosing parentheses of a grouped return annotation.
fn callback_parameters(mut text: &str, source: &str) -> bool {
    if text.trim().is_empty() {
        return source.trim().is_empty();
    }
    while let Some(i) = text.find(['(', '[', '{', '<', ':', '?']) {
        text = &text[i..];
        if let Some(tail) = text.strip_prefix('?') {
            return tail.trim_start().starts_with(':');
        }
        if text.starts_with(':') {
            return true;
        }
        let Some(len) = group_len(text) else { break };
        text = &text[len..];
    }
    false
}

fn return_tail<'a>(ty: &'a str, lang: &str, source: &str) -> &'a str {
    static MARKER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\(\[<{;=\n:]|\bwhere\b").unwrap());
    let mut end = 0;
    while let Some(marker) = MARKER.find_at(ty, end) {
        end = marker.start();
        match marker.as_str() {
            "where" if !matches!(lang, "rust" | "swift") || ty[..end].ends_with("r#") => {
                end = marker.end()
            }
            ":" if lang != "python" => end = marker.end(),
            // A union/intersection may break on either side of its operator.
            // Inspect the unmasked line too: a string literal is a type in its
            // own right, even though it appears as whitespace in the mask.
            "\n" if lang == "typescript"
                && (source[..end].trim_end().ends_with("=>")
                    || source[..end].trim_end().ends_with(['|', '&'])
                    || ty[end..].trim_start().starts_with(['|', '&'])) =>
            {
                end = marker.end()
            }
            "(" if lang == "typescript" => {
                let Some(len) = group_len(&ty[end..]) else {
                    return "";
                };
                let params = &ty[end + 1..end + len - 1];
                let visible = &source[end + 1..end + len - 1];
                end += len;
                // A callback's arrow belongs to its type. The next arrow,
                // after the result, can still introduce the function body.
                if callback_parameters(params, visible)
                    && let Some(rest) = ty[end..].trim_start().strip_prefix("=>")
                {
                    end = ty.len() - rest.len();
                }
            }
            "(" | "[" | "<" => end += group_len(&ty[end..]).unwrap_or(ty.len() - end),
            "{" if lang == "python"
                || (lang == "typescript"
                    && (end == 0
                        || source[..end].trim_end().ends_with(['|', '&'])
                        || source[..end].trim_end().ends_with("=>"))) =>
            {
                end += group_len(&ty[end..]).unwrap_or(ty.len() - end)
            }
            _ => return &ty[end..],
        }
    }
    ""
}

// The prefix of the masked type can include entire string literals. Skip
// comments and actual whitespace only, then locate the body or assignment.
fn annotation<'a>(masked: &'a str, source: &str, lang: &str) -> Result<(String, &'a str)> {
    let visible = without_comments(source, lang)?;
    let spaces = visible.len() - visible.trim_start().len();
    let tail = return_tail(&masked[spaces..], lang, &visible[spaces..]);
    let ty = type_text(&visible[spaces..visible.len() - tail.len()]);
    Ok((ty, tail))
}

// Return types are also embedded in single lines of generated documentation.
// Keep the trailing comma of a singleton tuple, where it changes the type.
fn type_text(ty: &str) -> String {
    let ty = ty.trim();
    if !ty.contains(['\r', '\n']) {
        return ty.into();
    }
    let mut out = String::with_capacity(ty.len());
    // Preserve whitespace inside literals, even in a wrapped annotation.
    for line in ty.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if line.starts_with(['>', ']']) && out.ends_with(',') {
            out.pop();
        }
        if !out.is_empty() && !out.ends_with(['<', '[', '(']) && !line.starts_with(['>', ']', ')'])
        {
            out.push(' ');
        }
        out.push_str(line);
    }
    out
}

fn kotlin_throws(tail: &str) -> bool {
    static THROW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\b(?:throw\b|orElseThrow\s*[(\{]|(?:kotlin\s*\.\s*)?(?:(?:require|check)(?:NotNull)?|error|fail)\s*\()",
        )
        .unwrap()
    });
    let throws = |code: &str| {
        THROW.find_iter(code).any(|m| {
            m.as_str().starts_with("orElseThrow") || !code[..m.start()].trim_end().ends_with('.')
        })
    };
    let body = tail.trim_start();
    if body.starts_with('{') {
        return group_len(body).is_some_and(|len| throws(&body[..len]));
    }
    let Some(expr) = body.strip_prefix('=') else {
        return false;
    };
    let expr = expr.trim_start();
    let mut end = 0;
    if let Some(rest) = expr.strip_prefix("when")
        && rest.starts_with(|c: char| c.is_whitespace() || matches!(c, '(' | '{'))
    {
        let mut body = rest.trim_start();
        if body.starts_with('(') {
            body = body[group_len(body).unwrap_or(body.len())..].trim_start();
        }
        if body.starts_with('{')
            && let Some(len) = group_len(body)
        {
            // Skip branch separators, then continue through any trailing expression.
            end = expr.len() - body.len() + len;
        }
    }
    let suffix = expr[end..].split(';').next().unwrap_or_default();
    let mut continuation = true;
    for line in suffix.split_inclusive('\n') {
        let trimmed = line.trim();
        if !continuation
            && !trimmed.starts_with(['.', '}'])
            && !trimmed.starts_with("?.")
            && !trimmed.starts_with("?:")
            && !trimmed.starts_with("else")
        {
            break;
        }
        end += line.len();
        continuation = trimmed.ends_with("else")
            || trimmed.ends_with("?:")
            || trimmed.ends_with('{')
            || (trimmed.starts_with("if") && trimmed.ends_with(')'));
    }
    throws(&expr[..end])
}

// The receiver may itself have qualified, nested or nullable type arguments.
fn kotlin_function(sig: &str) -> Option<(&str, usize)> {
    let mut rest = sig.trim_start();
    if rest.starts_with('<') {
        rest = rest[group_len(rest)?..].trim_start();
    }
    let start = rest;
    while !rest.is_empty() {
        if rest.starts_with('<') {
            rest = &rest[group_len(rest)?..];
        } else if let Some(escaped) = rest.strip_prefix('`') {
            rest = escaped.split_once('`')?.1;
        } else if rest.starts_with('(') {
            let name = start[..start.len() - rest.len()].trim_end();
            return (!name.is_empty()).then_some((name, sig.len() - rest.len()));
        } else {
            let c = rest.chars().next()?;
            if !(c.is_alphanumeric() || matches!(c, '_' | '.' | '?' | ' ' | '\t')) {
                return None;
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    None
}

fn kotlin_header(sig: &str) -> Option<(&str, usize)> {
    let mut rest = sig.trim_start();
    if rest.starts_with('<') {
        rest = rest[group_len(rest)?..].trim_start();
    }
    loop {
        if rest.starts_with('@') {
            let (_, len) = attribute(rest)?;
            rest = rest[len..].trim_start();
            continue;
        }
        let mut advanced = false;
        for keyword in ["public", "private", "protected", "internal"] {
            if let Some(after) = rest.strip_prefix(keyword)
                && after.starts_with(char::is_whitespace)
            {
                let trimmed = after.trim_start();
                if let Some(after_ctor) = trimmed.strip_prefix("constructor")
                    && (after_ctor.is_empty()
                        || !after_ctor.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
                {
                    rest = after_ctor.trim_start();
                    advanced = true;
                    break;
                }
                if trimmed.starts_with('@') {
                    rest = trimmed;
                    advanced = true;
                    break;
                }
            }
        }
        if advanced {
            continue;
        }
        if let Some(after_ctor) = rest.strip_prefix("constructor")
            && (after_ctor.is_empty()
                || !after_ctor.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        {
            rest = after_ctor.trim_start();
            continue;
        }
        break;
    }
    if rest.starts_with('(') {
        rest = rest[group_len(rest)?..].trim_start();
    }
    let offset = sig.len() - rest.len();
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    loop {
        if i >= bytes.len() {
            return None;
        }
        match bytes[i] {
            b'(' | b'[' | b'<' => {
                i += group_len(&rest[i..])?;
            }
            b'{' => {
                let parents = &rest[..i];
                let trimmed = parents.trim_start();
                if !parents.trim().is_empty()
                    && !trimmed.starts_with(':')
                    && !trimmed.strip_prefix("where").is_some_and(|r| {
                        r.is_empty() || r.starts_with(|c: char| !(c.is_alphanumeric() || c == '_'))
                    })
                {
                    return None;
                }
                return Some((parents, offset + i + 1));
            }
            b';' | b'}' => return None,
            b'\n' | b'\r' => {
                let mut next = i;
                while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                    next += 1;
                }
                let prev = rest[..i].trim_end().chars().last();
                let continues = matches!(prev, Some(':' | ',' | '(' | '<'))
                    || matches!(bytes.get(next), Some(b'{' | b',' | b':'));
                if !continues {
                    return None;
                }
                i = next;
            }
            _ => i += 1,
        }
    }
}

fn type_header_body(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'(' | b'[' | b'<' => {
                i += group_len(&text[i..])?;
            }
            b'{' => return Some(i + 1),
            b';' | b'}' => return None,
            b'\n' | b'\r' => {
                let mut next = i;
                while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                    next += 1;
                }
                let line = text[..i].rsplit('\n').next().unwrap_or("").trim_end();
                let prev = text[..i].trim_end().chars().last();
                let next_where = text[next..].strip_prefix("where").is_some_and(|rest| {
                    rest.is_empty()
                        || rest.starts_with(|c: char| !(c.is_alphanumeric() || c == '_'))
                });
                let continues = line == "where"
                    || line.ends_with(" where")
                    || matches!(prev, Some(',' | ':' | '(' | '[' | '<' | '&' | '+'))
                    || next_where
                    || matches!(bytes.get(next), Some(b'{' | b',' | b':'));
                if !continues {
                    return None;
                }
                i = next;
            }
            _ => i += 1,
        }
    }
    None
}

fn c_parameter(param: &str) -> bool {
    if param.is_empty() {
        return false;
    }
    let first = param.as_bytes()[0];
    if first.is_ascii_digit()
        || matches!(
            first,
            b'"' | b'\'' | b'{' | b'[' | b'.' | b'+' | b'-' | b'!' | b'~'
        )
    {
        return false;
    }
    let tokens: Vec<_> = param
        .split('=')
        .next()
        .unwrap()
        .split_whitespace()
        .collect();
    if tokens.is_empty() {
        return false;
    }
    if tokens[0].split('<').next().unwrap().contains('(') && !tokens[0].contains(['*', '&']) {
        return false;
    }
    !tokens.iter().any(|token| {
        matches!(
            *token,
            "+" | "-" | "/" | "%" | "?" | ":" | "<" | ">" | "==" | "!=" | "||" | "|"
        )
    })
}

// Hide balanced template arguments from the declaration prefix matcher.
// Use the original spans for the displayed type and function name.
fn c_function(sig: &str) -> Option<(&str, &str, usize)> {
    let mut prefix = Cow::Borrowed(sig);
    let mut pos = 0;
    while let Some(offset) = sig[pos..].find(['<', '(', ';', '{', '}']) {
        pos += offset;
        if !sig[pos..].starts_with('<') {
            break;
        }
        let len = group_len(&sig[pos..])?;
        prefix
            .to_mut()
            .replace_range(pos + 1..pos + len - 1, &"_".repeat(len - 2));
        pos += len;
    }
    let captures = C_FN.captures(&prefix)?;
    Some((
        &sig[captures.name("ret")?.range()],
        &sig[captures.name("name")?.range()],
        captures.get(0)?.end() - 1,
    ))
}

// In a declaration a final ellipsis is part of the parameter list. Keep
// argument elisions in calls available to the template renderer.
pub(super) fn c_variadic(code: &str, start: usize) -> bool {
    if !code[start + 3..].trim_start().starts_with(')') {
        return false;
    }
    let before = code[..start].trim_end();
    if !before.ends_with([',', '(']) {
        return false;
    }
    let decl = before
        .rsplit([';', '{', '}'])
        .next()
        .unwrap_or_default()
        .trim_start();
    c_function(decl).is_some_and(|(ty, _, _)| ty.trim() != "return") || C_CALLBACK.is_match(decl)
}

fn c_constructor<'a>(sig: &'a str, class: Option<&str>) -> Option<(&'a str, usize)> {
    static CTOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(?:(?:public|private|protected)[ \t]*:[ \t]*)?(?:(?:explicit|inline|constexpr|consteval)\s+)*(?P<name>\w+(?:::\w+)*)\s*\("
    ).unwrap()
    });
    let captures = CTOR.captures(sig)?;
    let name = captures.name("name")?.as_str();
    let mut parts = name.rsplit("::");
    let last = parts.next()?;
    (parts.next().or(class) == Some(last)).then(|| (name, captures.get(0).unwrap().end() - 1))
}

fn c_body_end(rest: &str) -> Option<usize> {
    // A constructor's member initializers can each have their own braces.
    let mut tail = rest.trim_start();
    if let Some(rest) = tail.strip_prefix("noexcept") {
        tail = rest.trim_start();
        if tail.starts_with('(') {
            tail = tail[group_len(tail)?..].trim_start();
        }
    }
    if let Some(initializers) = tail.strip_prefix(':') {
        tail = initializers;
        loop {
            let open = tail.find(['(', '{', ';'])?;
            tail = &tail[open..];
            tail = tail[group_len(tail)?..].trim_start();
            let Some(next) = tail.strip_prefix(',') else {
                break;
            };
            tail = next;
        }
    }
    let open = tail.find(['{', ';'])?;
    if tail.as_bytes()[open] != b'{' {
        return None;
    }
    Some(rest.len() - tail.len() + open + group_len(&tail[open..]).unwrap_or(tail.len() - open))
}

pub(super) fn toml_header_len(text: &str) -> usize {
    text.split_inclusive('\n')
        .take_while(|line| line.trim_start().starts_with('#'))
        .map(str::len)
        .sum()
}

pub(super) fn script_header(path: &str, text: &str) -> Symbol {
    let (start, end) = if path.ends_with(".toml") {
        (0, toml_header_len(text))
    } else {
        let start = text
            .strip_prefix("#!")
            .map_or(0, |_| text.find('\n').map_or(text.len(), |i| i + 1));
        let end = start
            + text[start..]
                .split_inclusive('\n')
                .take_while(|line| {
                    let line = line.trim_start();
                    line.starts_with("//") && !line.starts_with("///")
                })
                .map(str::len)
                .sum::<usize>();
        (start, end)
    };
    Symbol {
        name: path.rsplit('/').next().unwrap_or(path).to_owned(),
        kind: if path.ends_with(".wgsl") {
            "wgsl-module"
        } else {
            "file"
        }
        .into(),
        annotations: vec![],
        parameters: vec![],
        return_type: None,
        throws: false,
        line: 1 + usize::from(start > 0),
        start: end,
        docs: start,
        doc_end: end,
        body_indent: None,
        short_kdoc: false,
        inferred_return: false,
        destructured: false,
    }
}

pub(super) fn scan(text: &str, lang: &str) -> Result<Vec<Symbol>> {
    // Keep Kotlin literal operands visible as tokens so an expression ending
    // in a string cannot consume the next declaration. Leave word boundaries
    // around interpolations intact.
    let masked = if lang == "kotlin" {
        mask_source(text, lang, Some(b'~'))?
    } else {
        mask(text, lang)?
    };
    let mut out = vec![];
    let mut offset = 0;
    let mut attr = None;
    let mut annotations = Vec::new();
    let mut kotlin_modifier = None;
    let mut short_kdoc = false;
    let mut kotlin_override = false;
    let mut interface_implementations = Vec::new();
    let mut pending_impl = false;
    let mut depth = 0usize;
    let mut parents: Vec<(usize, &str, &str)> = vec![];
    let mut skip = 0;
    for (line_no, line) in masked.split_inclusive('\n').enumerate() {
        check_cancelled()?;
        let line_start = offset;
        offset += line.len();
        let indent = line.len() - line.trim_start().len();
        let enclosing = depth;
        for b in line.bytes() {
            match b {
                b'{' => depth += 1,
                b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        if offset <= skip {
            continue;
        }
        let mut code = masked[line_start.max(skip)..offset].trim_start();
        let first_token = offset - code.len();
        let declaration_start = if text[line_start..first_token].trim_end().ends_with("*/") {
            first_token
        } else {
            line_start
        };
        while !code.is_empty() {
            if lang == "swift"
                && let Some(rest) = code
                    .strip_prefix("package")
                    .and_then(|s| s.strip_prefix(char::is_whitespace))
            {
                attr.get_or_insert(declaration_start);
                code = rest.trim_start();
                continue;
            }
            if lang == "kotlin"
                && let Some(m) = KOTLIN_MODIFIER.find(code)
            {
                attr.get_or_insert(declaration_start);
                let modifier = m.as_str().trim_end();
                short_kdoc |= modifier == "private";
                kotlin_override |= modifier == "override";
                if matches!(modifier, "sealed" | "companion") {
                    kotlin_modifier = Some(modifier);
                }
                code = &code[m.end()..];
                continue;
            }
            let at = offset - code.len();
            let Some((name, len)) = attribute(signature(&masked[at..])) else {
                break;
            };
            attr.get_or_insert(declaration_start);
            annotations.push(name.to_owned());
            skip = at + len;
            code = masked[skip.min(offset)..offset].trim_start();
        }
        if code.is_empty() {
            continue;
        }
        let at = offset - code.len();
        let start = attr.take().unwrap_or(declaration_start);
        let attrs = std::mem::take(&mut annotations);
        let modifier = kotlin_modifier.take();
        interface_implementations.retain(|level| enclosing > *level);
        let is_override = std::mem::take(&mut kotlin_override);
        let short_doc = std::mem::take(&mut short_kdoc)
            || is_override
                && interface_implementations
                    .last()
                    .is_some_and(|level| enclosing == level + 1);
        parents.retain(|(level, _, _)| {
            if lang == "python" {
                indent > *level
            } else {
                enclosing > *level
            }
        });
        if lang == "rust"
            && (pending_impl
                || code
                    .strip_prefix("unsafe ")
                    .unwrap_or(code)
                    .strip_prefix("impl")
                    .is_some_and(|s| s.starts_with('<') || s.starts_with(char::is_whitespace)))
        {
            pending_impl = !code.contains(['{', ';']);
            if code.contains('{') {
                parents.push((enclosing, "impl", ""));
            }
            continue;
        }
        let mut ret = None;
        let mut arrow = false;
        let (mut kind, name, after) = if lang == "c"
            && let Some(decl) = signature(&masked[at..]).strip_prefix("typedef")
            && decl.starts_with(char::is_whitespace)
        {
            let decl = decl.split(';').next().unwrap();
            let Some(c) = C_CALLBACK.captures(decl) else {
                continue;
            };
            let callback = c.get(0).unwrap();
            let ty = decl[..callback.start()].trim();
            if ty.contains(['(', '{']) {
                continue;
            }
            ret = Some(type_text(ty));
            (
                "typedef",
                c.get(1).unwrap().as_str(),
                "typedef".len() + callback.end() - 1,
            )
        } else if lang == "c"
            && let Some((name, after)) = c_constructor(
                signature(&masked[at..]),
                parents.last().and_then(|(_, kind, name)| {
                    matches!(*kind, "class" | "struct").then_some(*name)
                }),
            )
        {
            ("method", name, after)
        } else if lang == "c"
            && let Some((ty, name, after)) = c_function(signature(&masked[at..]))
        {
            let mut ty = ty.trim();
            if ty
                .split_whitespace()
                .any(|word| word.trim_end_matches(['*', '&']).ends_with(':'))
                || ty
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| {
                        matches!(
                            word,
                            "return"
                                | "goto"
                                | "case"
                                | "default"
                                | "else"
                                | "do"
                                | "if"
                                | "while"
                                | "switch"
                                | "for"
                                | "new"
                                | "delete"
                                | "throw"
                        )
                    })
            {
                continue;
            }
            if let Some(last) = ty.split_whitespace().next_back()
                && last.len() < ty.len()
                && (last.ends_with("_CALL")
                    || matches!(
                        last,
                        "__stdcall"
                            | "__cdecl"
                            | "__fastcall"
                            | "__vectorcall"
                            | "WINAPI"
                            | "CALLBACK"
                    ))
            {
                ty = ty[..ty.len() - last.len()].trim_end();
            }
            if ty.is_empty() {
                continue;
            }
            ret = Some(type_text(ty));
            ("function", name, after)
        } else if let Some(c) = DECL.captures(code) {
            let token = c.name("kind").unwrap();
            let kind = match token.as_str() {
                "actor" | "extension" if lang != "swift" => continue,
                "typealias" if !matches!(lang, "kotlin" | "swift") => continue,
                "type" if !matches!(lang, "rust" | "typescript" | "goose") => continue,
                "fn" | "fun" | "def" | "func" => "function",
                "mod" | "namespace" => "module",
                "enum class" => "enum",
                "class" | "interface" if modifier == Some("sealed") => "enum",
                "object" if modifier == Some("companion") => "companion",
                "fun interface" => "interface",
                s => s,
            };
            if lang == "kotlin" && kind == "function" {
                let Some((name, len)) = kotlin_function(signature(&masked[at + token.end()..]))
                else {
                    continue;
                };
                (kind, name, token.end() + len)
            } else {
                let name = if let Some(name) = c.name("name") {
                    name.as_str()
                } else if kind == "companion" {
                    "Companion"
                } else {
                    continue;
                };
                (kind, name, c.get(0).unwrap().end())
            }
        } else if lang == "typescript"
            && let Some(c) = TS_FN.captures(signature(&masked[at..]))
            && !matches!(&c["name"], "if" | "while" | "switch" | "for" | "catch")
        {
            let sig = &masked[at..at + signature(&text[at..]).len()];
            let op = c.name("op").unwrap();
            arrow = matches!(op.as_str(), ":" | "=");
            if !arrow
                && !parents.last().is_some_and(|(level, kind, _)| {
                    matches!(*kind, "class" | "interface") && enclosing == *level + 1
                })
            {
                continue;
            }
            let mut pos = op.start();
            if op.as_str() == ":" {
                // Balance the type's own parameters independently of the
                // assigned function, whose parameter names may differ.
                let ty = sig[op.end()..].trim_start();
                let result = group_len(ty)
                    .filter(|_| ty.starts_with('('))
                    .and_then(|len| ty[len..].trim_start().strip_prefix("=>"));
                let value = result.unwrap_or(&sig[op.end()..]);
                let end = at + sig.len();
                let (ty, tail) = annotation(value, &text[end - value.len()..end], lang)?;
                if result.is_some() && !ty.is_empty() {
                    ret = Some(ty);
                }
                pos = sig.len() - tail.len();
            }
            if arrow {
                let Some(assigned) = TS_ARROW.captures(&sig[pos..]) else {
                    continue;
                };
                pos += assigned.name("arrow").unwrap().start();
            }
            ("function", c.name("name").unwrap().as_str(), pos)
        } else {
            continue;
        };
        let mut throws = false;
        let mut inferred_return = false;
        let mut destructured = false;
        if kind == "function" {
            if parents.last().is_some_and(|(_, k, _)| *k != "module") {
                kind = "method";
            }
        } else if lang == "kotlin"
            && matches!(
                kind,
                "class" | "object" | "interface" | "enum" | "companion"
            )
        {
            if let Some((parents_text, len)) = kotlin_header(signature(&masked[at + after..])) {
                // Keep the parent in scope across the constructor's lines.
                skip = at + after + len;
                if parents_text.trim_start().starts_with(':') && !parents_text.contains('(') {
                    interface_implementations.push(enclosing);
                }
                parents.push((enclosing, kind, name));
            } else if code.contains('{') {
                parents.push((enclosing, kind, name));
            }
        } else if matches!(
            kind,
            "struct"
                | "class"
                | "enum"
                | "trait"
                | "interface"
                | "protocol"
                | "object"
                | "module"
                | "companion"
                | "actor"
                | "extension"
        ) {
            if lang == "python" {
                parents.push((indent, kind, name));
            } else if let Some(len) = type_header_body(&masked[at + after..]) {
                skip = at + after + len;
                parents.push((enclosing, kind, name));
            }
        }
        let parameters = if matches!(kind, "function" | "method" | "typedef") {
            let end = at + after + signature(&text[at + after..]).len();
            let sig = &masked[at + after..end];
            let Some((mut names, param_end, has_pattern)) = parameters(
                sig,
                lang,
                lang == "python" && kind == "method" && !attrs.iter().any(|a| a == "staticmethod"),
            ) else {
                continue;
            };
            destructured = has_pattern;
            skip = at + after + param_end;
            // A fully masked argument (e.g. a string literal) is a direct
            // initializer, whereas an empty pair of parentheses is a signature.
            if lang == "c"
                && kind != "typedef"
                && sig[1..param_end - 1].trim().is_empty()
                && !without_comments(&text[at + after + 1..skip - 1], lang)?
                    .trim()
                    .is_empty()
            {
                continue;
            }
            let mut tail = sig[param_end..].trim_start();
            if lang == "swift" {
                tail = tail.strip_prefix("async").unwrap_or(tail).trim_start();
            }
            throws = tail.starts_with("throws") || tail.starts_with("rethrows");
            tail = tail
                .trim_start_matches("rethrows")
                .trim_start_matches("throws")
                .trim_start();
            if lang == "swift"
                && throws
                && tail.starts_with('(')
                && let Some(len) = group_len(tail)
            {
                tail = tail[len..].trim_start();
            }
            let ty = match lang {
                "python" | "rust" | "swift" | "c" | "goose" => tail.strip_prefix("->"),
                _ => tail.strip_prefix(':'),
            };
            if let Some(t) = ty {
                let (ty, rest) = annotation(t, &text[end - t.len()..end], lang)?;
                tail = rest;
                skip = end - tail.len();
                if !ty.is_empty() {
                    ret = Some(ty);
                }
            }
            // A local direct initializer and a prototype may have identical
            // tokens. Do not discover declarations inside C/C++ function bodies.
            if lang == "c"
                && kind != "typedef"
                && let Some(len) = c_body_end(&masked[skip..])
            {
                skip += len;
            }
            if lang == "kotlin" {
                if name.contains('.') {
                    let receiver = if names.iter().any(|p| p == "receiver") {
                        "@receiver"
                    } else {
                        "receiver"
                    };
                    names.insert(0, receiver.into());
                }
                inferred_return = ret.is_none() && tail.trim_start().starts_with('=');
                throws |= kotlin_throws(tail);
            }
            if arrow && !tail.starts_with("=>") {
                continue;
            }
            names
        } else {
            vec![]
        };
        let (docs, doc_end, body_indent) = if lang == "python" {
            match python_body(text, &masked, skip.max(at + after), &line[..indent]) {
                Some((start, end, prefix)) => {
                    skip = end;
                    (start, end, Some(prefix))
                }
                None => (start, start, None),
            }
        } else {
            (preceding(text, &masked, start, lang), start, None)
        };
        out.push(Symbol {
            name: if lang == "kotlin" {
                name.replace('`', "")
            } else {
                name.to_string()
            },
            kind: kind.to_string(),
            annotations: attrs,
            parameters,
            return_type: ret,
            inferred_return,
            destructured,
            throws,
            line: line_no + 1,
            start,
            docs,
            doc_end,
            body_indent,
            short_kdoc: short_doc
                && matches!(kind, "method" | "function")
                && !(is_override && matches!(name, "toString" | "equals" | "hashCode")),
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
    fn kotlin_receivers_and_multiline_implementations_preserve_scope() {
        for receiver in [
            "List<String>",
            "Map<String, List<Int>>",
            "String?",
            "EntryProviderScope<NavKey>",
        ] {
            let src = format!("fun {receiver}.renewalsEntries(x: Int) {{}}");
            let symbols = scan(&src, "kotlin").unwrap();
            assert_eq!(symbols[0].name, format!("{receiver}.renewalsEntries"));
            assert_eq!(symbols[0].parameters, ["receiver", "x"]);
        }
        let src = "class Checker(\n val item: String,\n) : Predicate {\n override fun test(): String = item\n  ?: throw IllegalArgumentException()\n}\nfun after() = 1";
        let found = scan(src, "kotlin").unwrap();
        assert_eq!(found.len(), 3);
        assert_eq!(found[1].kind, "method");
        assert!(found[1].throws && found[1].short_kdoc);
        assert_eq!(found[2].kind, "function");
        assert!(!found[2].throws);
    }

    #[test]
    fn only_language_receivers_are_implicit() {
        for (lang, src, want) in [
            ("c", "void close(void *self);", vec!["self"]),
            ("rust", "fn close(&self, cls: usize) {}", vec!["cls"]),
            (
                "kotlin",
                "fun close(cls: Int, self: Int) {}",
                vec!["cls", "self"],
            ),
            ("python", "def close(self, cls): pass", vec!["self", "cls"]),
            (
                "python",
                "class C:\n    def close(self, cls): pass",
                vec!["cls"],
            ),
            (
                "python",
                "class C:\n    def close(self, value): pass",
                vec!["value"],
            ),
        ] {
            assert_eq!(
                scan(src, lang).unwrap().last().unwrap().parameters,
                want,
                "{src}"
            );
        }
    }

    #[test]
    fn delete_expressions_are_not_declarations() {
        let symbols = scan(
            "void clear(int index) {\n delete error_slot(index);\n}\nint get();",
            "c",
        )
        .unwrap();
        assert_eq!(
            symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["clear", "get"]
        );
    }

    #[test]
    fn nested_function_types_keep_parameter_boundaries() {
        let text = "pub fn apply<F: Fn(u32) -> u32>(f: F, x: u32, g: Map<A, fn(A, B) -> C>) ->\n    Result<u32, E> {}";
        let symbols = scan(text, "rust").unwrap();
        assert_eq!(symbols[0].parameters, ["f", "x", "g"]);
        assert_eq!(symbols[0].return_type.as_deref(), Some("Result<u32, E>"));
    }

    #[test]
    fn multiline_types_are_single_lines_and_exclude_rust_bounds() {
        let text = "pub fn borrow(item: u32) -> Result<\n    u32,\n    String,\n> { Ok(item) }\n\
                    pub fn clone<T>(item: T) -> T where T: Clone { item }\n\
                    pub fn wrap<T>(item: T) -> Option<\n    (T,),\n> where T: Clone { Some((item,)) }";
        let symbols = scan(text, "rust").unwrap();
        assert_eq!(
            symbols[0].return_type.as_deref(),
            Some("Result<u32, String>")
        );
        assert_eq!(symbols[1].return_type.as_deref(), Some("T"));
        assert_eq!(symbols[2].return_type.as_deref(), Some("Option<(T,)>"));
    }

    #[test]
    fn kotlin_annotations_and_modifiers_can_interleave() {
        let text = "/// Loan\ninternal @Composable fun BorrowScreen() {}\n\
                    @Composable internal fun Loan() {}\n\
                    public @Composable inline fun Screen() {}\n\
                    internal @Preview(name = label())\ninline @ui.Composable fun Details() {}";
        let symbols = scan(text, "kotlin").unwrap();
        assert_eq!(symbols.len(), 4);
        for symbol in &symbols[..3] {
            assert_eq!(symbol.annotations, ["Composable"]);
        }
        assert_eq!(&text[symbols[0].docs..symbols[0].doc_end], "/// Loan\n");
        assert_eq!(symbols[3].annotations, ["Preview", "Composable"]);
        assert_eq!(symbols[3].start, text.find("internal @Preview").unwrap());
    }

    #[test]
    fn callback_typedefs_and_pointer_parameters_have_distinct_names() {
        let text = "/**\n * @param id Loan ID.\n * @param ctx Context.\n */\n\
                    typedef void (*loan_callback_t)(int id, void *ctx);\n\
                    int run(const char*name, int*count, int **values, void (*cb)(int));";
        let symbols = scan(text, "c").unwrap();
        assert_eq!(symbols.len(), 2);
        assert_eq!(symbols[0].kind, "typedef");
        assert_eq!(symbols[0].name, "loan_callback_t");
        assert_eq!(symbols[0].return_type.as_deref(), Some("void"));
        assert_eq!(symbols[0].parameters, ["id", "ctx"]);
        assert_eq!(symbols[0].docs, 0);
        assert_eq!(symbols[1].parameters, ["name", "count", "values", "cb"]);
    }

    #[test]
    fn typescript_arrows_use_the_assigned_parameter() {
        let text = "export const twice: (n: number) => number = n => n * 2;\n\
                    export const identify = x => x;\n\
                    const lend: (item: Loan) => Promise<Loan> = async loan => loan;\n\
                    const other = use(loan => loan);\n\
                    const next = (id: string): string => id;";
        let symbols = scan(text, "typescript").unwrap();
        assert_eq!(symbols.len(), 4, "{symbols:?}");
        assert_eq!(symbols[0].name, "twice");
        assert_eq!(symbols[0].parameters, ["n"]);
        assert_eq!(symbols[0].return_type.as_deref(), Some("number"));
        assert_eq!(symbols[1].name, "identify");
        assert_eq!(symbols[1].parameters, ["x"]);
        assert_eq!(symbols[1].return_type, None);
        assert_eq!(symbols[2].parameters, ["loan"]);
        assert_eq!(symbols[2].return_type.as_deref(), Some("Promise<Loan>"));
        assert_eq!(symbols[3].parameters, ["id"]);
    }

    #[test]
    fn python_multiline_return_annotations_end_at_the_suite_colon() {
        let mut text = String::from(
            "class Loans:
    async def start(self, n: int) -> tuple[
        int,
        int,
    ]:
        return (n, n)
    def finish(self) -> Annotated[
        int, {'key': (1, 2)},
    ]:
        '''Done.'''
        return 1
",
        );
        // Source offsets must stay absolute even when signatures are bounded.
        text.push_str(&"# another line\n".repeat(1200));
        let symbols = scan(&text, "python").unwrap();
        assert_eq!(symbols.len(), 3);
        assert_eq!(symbols[1].kind, "method");
        assert_eq!(symbols[1].return_type.as_deref(), Some("tuple[int, int]"));
        assert_eq!(symbols[1].docs, text.find("        return (n, n)").unwrap());
        assert_eq!(symbols[1].docs, symbols[1].doc_end);
        assert_eq!(symbols[1].body_indent.as_deref(), Some("        "));
        assert_eq!(&text[symbols[2].docs..symbols[2].doc_end], "'''Done.'''");
    }

    #[test]
    fn swift_typed_throws_preserves_return_type() {
        let text = "func borrow() async throws(LoanError) -> Bool { true }";
        let symbols = scan(text, "swift").unwrap();
        assert!(symbols[0].throws);
        assert_eq!(symbols[0].return_type.as_deref(), Some("Bool"));
    }

    #[test]
    fn stacked_attributes_preserve_docs_and_declaration_line() {
        let text = "/// A loan.\n@Preview(\n    name = labelFor(\")\")\n) @ui.Composable internal fun Loan() {}\nfun next() {}";
        let symbols = scan(text, "kotlin").unwrap();
        assert_eq!(symbols.len(), 2);
        assert_eq!(symbols[0].annotations, ["Preview", "Composable"]);
        assert_eq!(symbols[0].line, 4);
        assert_eq!(&text[symbols[0].docs..symbols[0].doc_end], "/// A loan.\n");
        assert_eq!(symbols[1].docs, text.find("fun next").unwrap());
        assert!(symbols[1].annotations.is_empty());
    }

    #[test]
    fn kotlin_hierarchies_and_companions_have_distinct_kinds() {
        let text = "sealed interface State\nsealed class Loan {\n    companion object {\n        fun create() {}\n    }\n}";
        let symbols = scan(text, "kotlin").unwrap();
        assert_eq!(
            symbols.iter().map(|s| s.kind.as_str()).collect::<Vec<_>>(),
            ["enum", "enum", "companion", "method"]
        );
        assert_eq!(symbols[2].name, "Companion");
    }

    #[test]
    fn declaration_keywords_are_language_specific() {
        let aliases = "type Loan = Id\ntypealias Item = Id";
        assert!(scan(aliases, "python").unwrap().is_empty());
        for (lang, name) in [
            ("rust", "Loan"),
            ("typescript", "Loan"),
            ("swift", "Item"),
            ("kotlin", "Item"),
        ] {
            let symbols = scan(aliases, lang).unwrap();
            assert_eq!(symbols.len(), 1);
            assert_eq!(symbols[0].name, name);
        }
        let symbols = scan(
            "actor Store {}\nextension Store {\n    func load() {}\n}",
            "swift",
        )
        .unwrap();
        assert_eq!(symbols[0].kind, "actor");
        assert_eq!(symbols[1].kind, "extension");
        assert_eq!(symbols[2].kind, "method");
    }

    #[test]
    fn python_docstrings_are_first_statement_literals_only() {
        let text = "# outer\nclass C(\n  Base,\n):\n  # class\n  @staticmethod\n  def f(n):  # signature\n    # inner\n    r'''Value.'''  # tail\n    return n\n  def g(self):\n    pass\n    \"Not documentation.\"";
        let symbols = scan(text, "python").unwrap();
        assert_eq!(symbols.len(), 3);
        assert_eq!(symbols[0].docs, text.find("  @staticmethod").unwrap());
        assert_eq!(symbols[0].docs, symbols[0].doc_end);
        assert_eq!(symbols[0].body_indent.as_deref(), Some("  "));
        assert_eq!(&text[symbols[1].docs..symbols[1].doc_end], "r'''Value.'''");
        assert_eq!(symbols[1].kind, "method");
        assert_eq!(symbols[1].return_type, None);
        assert_eq!(symbols[2].docs, text.find("    pass").unwrap());
        assert_eq!(symbols[2].docs, symbols[2].doc_end);
    }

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

    #[test]
    fn typescript_object_unions_end_before_the_body() {
        let ty =
            "| { readonly kind: 'valid'; value: T }\n | { readonly kind: 'invalid'; error: Error }";
        let source =
            format!("export function validate(value: unknown):\n {ty} {{ throw Error(); }}");
        let symbols = scan(&source, "typescript").unwrap();
        assert_eq!(
            symbols[0].return_type.as_ref().unwrap(),
            &ty.replace("\n ", " ")
        );
    }

    #[test]
    fn callback_result_keeps_its_arrow_and_return_type() {
        let symbols = scan(
            "export function onUpdateRequired(cb: () => void): () => void { return cb; }",
            "typescript",
        )
        .unwrap();
        assert_eq!(symbols[0].return_type.as_deref(), Some("() => void"));
    }

    #[test]
    fn annotated_arrow_object_unions_keep_the_assignment() {
        let symbols = scan("export const check: (x: number) =>\n | { ok: true }\n | { ok: false } = actual => ({ ok: true });", "typescript").unwrap();
        assert_eq!(symbols.len(), 1);
        assert_eq!(symbols[0].parameters, ["actual"]);
        assert_eq!(
            symbols[0].return_type.as_deref(),
            Some("| { ok: true } | { ok: false }")
        );
    }

    #[test]
    fn c_labels_do_not_introduce_declarations() {
        for label in ["cleanup", "default"] {
            let source = format!("{label}:\n    loans_buf_free(&correlation_text);");
            assert!(scan(&source, "c").unwrap().is_empty());
        }
        assert_eq!(scan("std::string\nname();", "c").unwrap()[0].name, "name");
    }

    #[test]
    fn grouped_callback_annotation_stops_before_implementation() {
        let src = "export const make = (): ((n: number) => number) => (n) => n + 1;";
        let decl = scan(src, "typescript").unwrap();
        assert_eq!(
            decl[0].return_type.as_deref(),
            Some("((n: number) => number)")
        );
    }

    #[test]
    fn grouped_conditional_and_literal_types_stop_at_the_implementation() {
        for ty in [
            "(typeof window extends Window ? (n: number) => number : never)",
            "('loan')",
            "(\"a\" | \"b\")",
        ] {
            let src = format!("export const handle = (): {ty} => (n) => n + 1;");
            let symbols = scan(&src, "typescript").unwrap();
            assert_eq!(symbols[0].return_type.as_deref(), Some(ty));
        }
    }

    #[test]
    fn c_labelled_dereference_is_not_a_function() {
        let src = "int *error_slot(int index);\nvoid work(int index) {\ncleanup:\n *error_slot(index) = 0;\n}";
        let symbols = scan(src, "c").unwrap();
        assert_eq!(symbols.len(), 2);
    }

    #[test]
    fn c_typedef_is_the_only_return_type() {
        let symbols = scan("typedef int RESULT_CALL;\nRESULT_CALL outcome(void);", "c").unwrap();
        assert_eq!(symbols[0].return_type.as_deref(), Some("RESULT_CALL"));
    }

    #[test]
    fn goose_raw_strings_have_no_escapes_and_type_aliases_are_declarations() {
        let src = r####"/* /* inner */ struct Ghost {} */
type BookId = u32;
fn main() {
    let doc = """raw backslash \""";
}
fn next() {}
"####;
        let found = scan(src, "goose").unwrap();
        assert_eq!(
            found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["BookId", "main", "next"]
        );
    }

    #[test]
    fn c_raw_strings_are_masked_as_literals() {
        let src = "constexpr char sample[] = R\"cpp(// 5\" panel\nint draw(int n);\n)cpp\";\nstatic_assert(sizeof(sample) == 30, \"literal changed\");\n";
        assert!(scan(src, "c").unwrap().is_empty());
        let masked = mask(src, "c").unwrap();
        assert!(!masked.contains("draw"));
        assert!(masked.contains("static_assert"));
    }

    #[test]
    fn cpp_direct_initialization_is_not_a_function() {
        let src = "void process() {\n    int count(32);\n}\nstd::string name(\"x\");\n";
        let found = scan(src, "c").unwrap();
        assert_eq!(
            found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["process"]
        );
    }

    #[test]
    fn kotlin_backtick_parameters_and_destructured_patterns_keep_names() {
        let found = scan("fun close(`when`: Int) = `when`", "kotlin").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "close");
        assert_eq!(found[0].parameters, ["when"]);
        let ts = scan(
            "export function TakeoverButton({ loan, pending }: TakeoverButtonProps): ReactElement { return <button />; }",
            "typescript",
        )
        .unwrap();
        assert_eq!(ts.len(), 1);
        assert!(ts[0].parameters.is_empty(), "{:?}", ts[0].parameters);
        let rust = scan("pub fn pair((a, b): (u8, u8)) -> u8 { a + b }", "rust").unwrap();
        assert_eq!(rust.len(), 1);
        assert!(rust[0].parameters.is_empty(), "{:?}", rust[0].parameters);
    }

    #[test]
    fn multiline_type_headers_keep_member_scope() {
        let kotlin = "class DataStorePrefs @Inject constructor(\n    private val store: DataStore,\n) : PrefsRepo {\n    override suspend fun setTheme(mode: String) {}\n}";
        let found = scan(kotlin, "kotlin").unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!(found[1].kind, "method");
        assert!(found[1].short_kdoc, "{found:?}");

        let view_model = "class LoanViewModel @AssistedInject constructor(\n    private val repo: Repo,\n) : ViewModel() {\n    override fun onCleared() {}\n    fun onEvent() {}\n}";
        let found = scan(view_model, "kotlin").unwrap();
        assert_eq!(found[1].kind, "method");
        assert_eq!(found[2].kind, "method");
        assert!(!found[2].short_kdoc);

        let wrapped = "class Loan(val id: String) : Predicate<String>,\n    Runnable {\n    override fun test(input: String): Boolean = true\n}";
        let found = scan(wrapped, "kotlin").unwrap();
        assert_eq!(found[1].kind, "method");
        assert!(found[1].short_kdoc);

        let multi = "class Multi :\n    RepoA,\n    RepoB {\n    override fun run() {}\n}";
        let found = scan(multi, "kotlin").unwrap();
        assert_eq!(found[1].kind, "method");

        let rust = "pub trait LoanRepo<T>\nwhere\n    T: Send + Sync,\n{\n    fn save(&self, item: T) -> Result<(), Error>;\n}";
        let found = scan(rust, "rust").unwrap();
        assert_eq!(found[1].kind, "method");
        assert_eq!(found[1].name, "save");

        let swift = "public protocol Store<T>\nwhere T: Sendable {\n    func save(_ item: T) async throws -> Bool\n}";
        let found = scan(swift, "swift").unwrap();
        assert_eq!(found[1].kind, "method");
        assert_eq!(found[1].name, "save");
    }

    #[test]
    fn kotlin_helpers_are_recorded_as_throws() {
        for body in [
            "fun check(n: Int) { require(n > 0) }",
            "fun check(n: Int) { check(n > 0) }",
            "fun check(n: Int) { error(\"bad\") }",
            "fun check(n: Int) = requireNotNull(n)",
        ] {
            let found = scan(body, "kotlin").unwrap();
            assert!(found[0].throws, "{body}");
        }
        let plain = scan("fun check(n: Int) = n > 0", "kotlin").unwrap();
        assert!(!plain[0].throws);
    }

    #[test]
    fn return_statements_under_labels_are_not_declarations() {
        let src = "int release(int status);\nint work(int status) {\n switch (status) {\n default:\n return release(status);\n }\n}";
        let decl = scan(src, "c").unwrap();
        assert_eq!(
            decl.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["release", "work"]
        );
        for prefix in ["goto", "case 1:", "else", "do", "cleanup:\n return"] {
            assert!(
                scan(&format!("{prefix} release(status);"), "c")
                    .unwrap()
                    .is_empty()
            );
        }
    }

    #[test]
    fn cpp_template_parameters_survive_and_local_initializers_stay_local() {
        let raw = "void set_callback(std::function<void(int)> cb);\nint hash(std::array<uint8_t, 32> key);\nint real(int cap) {\n int count(cap+1);\n std::string copy(other);\n return count;\n}\n";
        let symbols = scan(raw, "c").unwrap();
        assert_eq!(symbols.len(), 3, "{symbols:?}");
        assert_eq!(symbols[0].parameters, ["cb"]);
        assert_eq!(symbols[1].parameters, ["key"]);
        assert_eq!(symbols[2].parameters, ["cap"]);
    }

    #[test]
    fn parameters_ignore_annotation_arguments_and_anonymous_patterns() {
        for (lang, source) in [
            ("kotlin", r#"fun find(@Query(value = "q") term: String) {}"#),
            ("swift", "func find(@Query(value = 1) term: String) {}"),
            (
                "typescript",
                "function find(@Query(value = 1) term: string) {}",
            ),
            (
                "rust",
                "fn find(User { id }: User, Pair { a, b }: Pair, term: String) {}",
            ),
        ] {
            assert_eq!(
                scan(source, lang).unwrap()[0].parameters,
                ["term"],
                "{source}"
            );
        }
    }

    #[test]
    fn kotlin_error_calls_respect_receivers_and_expression_branches() {
        let code = "fun log() { logger.error(1); obj?.check(2); obj . require(3) }\nfun first() = if (ok) 1\n    else throw IllegalArgumentException()\nfun next() = if (ok)\n  2\nelse\n  throw Failure()\nfun read() { fail(1) }";
        let flags: Vec<_> = scan(code, "kotlin")
            .unwrap()
            .iter()
            .map(|s| s.throws)
            .collect();
        assert_eq!(flags, [false, true, true, true]);
    }

    #[test]
    fn default_operators_do_not_merge_parameters() {
        for (lang, src) in [
            (
                "kotlin",
                "fun cmp(a: Boolean = x < y, b: Boolean = z > w, c: Int = 3) = a && b",
            ),
            (
                "kotlin",
                "fun cmp(a: Boolean = 1 < 2, b: Map<Int,Int> = mapOf<Int,Int>(), c: Int = 1) {}",
            ),
            (
                "typescript",
                "export function cmp(a: boolean = x < y, b: number = 3, c: number = 1) {}",
            ),
            (
                "python",
                "def cmp(a: bool = 1 < 2, b: int = 3, c: int = 1) -> bool:\n    return a",
            ),
            ("c", "int cmp(int a = 1 << 2, bool b = 1 < 2, int c = 1);"),
        ] {
            assert_eq!(
                scan(src, lang).unwrap()[0].parameters,
                ["a", "b", "c"],
                "{src}"
            );
        }
    }

    #[test]
    fn cpp_constructors_skip_initializers_and_locals() {
        for init in [" : a_{x}, s_{other}", " : a_(x), s_(other)", ""] {
            let src = format!(
                "Foo::Foo(int x, const std::string& other){init} {{\n std::string copy(other);\n int count(x);\n}}\nclass Bar {{\n public:\n Bar(int n) : n_{{n}} {{\n int count(n);\n }}\n}};\nint next();"
            );
            let found = scan(&src, "c").unwrap();
            assert_eq!(
                found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
                ["Foo::Foo", "Bar", "Bar", "next"],
                "{found:?}"
            );
            assert_eq!(found[0].parameters, ["x", "other"]);
        }
    }

    #[test]
    fn cpp_template_results_and_rvalue_references() {
        let src = "std::function<void(int)> get_callback(int n);\nstd::array<unsigned char, 32> get_hash(int n);\nvoid invoke(std::function<void(int)> && cb);";
        let found = scan(src, "c").unwrap();
        assert_eq!(found.len(), 3, "{found:?}");
        assert_eq!(
            found[0].return_type.as_deref(),
            Some("std::function<void(int)>")
        );
        assert_eq!(
            found[1].return_type.as_deref(),
            Some("std::array<unsigned char, 32>")
        );
        assert_eq!(found[2].parameters, ["cb"]);
    }

    #[test]
    fn qualified_kotlin_helpers_and_all_when_branches_are_checked() {
        let code = "fun String.`doesn't crash`() {}\nfun guard(x: String?): String { return kotlin.checkNotNull(x) }\nfun parse(x: Int): Int = when (x) {\n 0 -> 0\n 1 -> throw IllegalArgumentException()\n else -> 2\n}\nfun map(x: Int) = when (x) {\n 1 -> 10\n 2 -> 20\n else -> throw Failure()\n}\nfun ok() = 1";
        let found = scan(code, "kotlin").unwrap();
        assert_eq!(found[0].name, "String.doesn't crash");
        assert_eq!(found[0].parameters, ["receiver"]);
        assert_eq!(
            found.iter().map(|s| s.throws).collect::<Vec<_>>(),
            [false, true, true, true, false]
        );
    }

    #[test]
    fn cpp_access_labels_leave_constructor_comments_in_place() {
        for access in ["public", "private", "protected"] {
            let text = format!(
                "class Bar {{\n{access}:\n  /** @param n Width. */\n  explicit Bar(int n) {{}}\n}};"
            );
            let found = scan(&text, "c").unwrap();
            assert_eq!(found.len(), 2, "{found:?}");
            let ctor = &found[1];
            assert_eq!((ctor.name.as_str(), ctor.line), ("Bar", 4));
            assert_eq!(
                text[ctor.docs..ctor.doc_end].trim(),
                "/** @param n Width. */"
            );
        }
        let found = scan("class Bar {\npublic: Bar(int n);\n};", "c").unwrap();
        assert_eq!(found[1].line, 2);
    }

    #[test]
    fn cpp_comment_only_parameters_open_function_scope() {
        for args in ["/* no arguments */", "// none\n", "/* abc */ /* def */"] {
            let text = format!(
                "int f({args}) {{\n  const int x=1;\n  int count(x);\n  return count;\n}}\nint g();"
            );
            let found = scan(&text, "c").unwrap();
            assert_eq!(
                found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
                ["f", "g"]
            );
            assert!(found[0].parameters.is_empty());
        }
        assert!(
            scan("Widget text(/* name */ \"foo\");", "c")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn jsx_text_starts_in_expression_position_only() {
        for comparison in ["a <i && i> 0", "a <i ? a : i", "a <i > 0"] {
            let text = format!(
                "function compare(a, i) {{ return {comparison}; }}\nfunction View() {{ return<pre>\nfunction demo()\n<i>text</i></pre>; }}\nfunction after() {{}}"
            );
            let found = scan(&text, "typescript").unwrap();
            assert_eq!(
                found.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
                ["compare", "View", "after"],
                "{text}"
            );
        }
    }

    #[test]
    fn rust_reference_slice_patterns_have_no_synthetic_names() {
        let found = scan(
            "pub fn run(&[x, y]: &[u32; 2], z: u32) -> u32 { x + y + z }",
            "rust",
        )
        .unwrap();
        assert!(found[0].destructured);
        assert_eq!(found[0].parameters, ["z"]);
    }

    #[test]
    fn kotlin_expression_boundaries_include_when_suffixes_and_literal_operands() {
        for suffix in [
            " ?: throw Failure()",
            "\n ?: error(\"bad\")",
            ".also { require(ok) }",
            " + checkNotNull(value)",
        ] {
            let text = format!(
                "fun parse(x: Int): Int = when (x) {{\n1 -> 1\nelse -> null\n}}{suffix}\nfun message(): String = \"OK\"\nfun fail(): Nothing = throw Failure()\n"
            );
            let found = scan(&text, "kotlin").unwrap();
            assert_eq!(
                found.iter().map(|s| s.throws).collect::<Vec<_>>(),
                [true, false, true],
                "{text}"
            );
        }
    }
}
