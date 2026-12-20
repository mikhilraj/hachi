//! Extract code from the actual TOML strings and retain byte-to-source-line mappings.

use std::ops::Range;
use std::sync::LazyLock;

use declarations_domain::{
    model::{Corpus, Language, Snippet},
    rules::*,
};
use shared_serialization_infrastructure::toml_edit::{Item, TableLike, Value};
use shared_text_infrastructure::regex::Regex;

use crate::markers::MARKERS;

macro_rules! re {
    ($literal:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($literal).unwrap());
        &*RE
    }};
}

fn detect(code: &str, languages: &[Language]) -> Language {
    let mut best = languages[0];
    if languages.len() == 1 {
        return best;
    }
    type Marker = (&'static str, Vec<(Regex, usize)>);
    static WEIGHTS: LazyLock<Vec<Marker>> = LazyLock::new(|| {
        MARKERS
            .iter()
            .map(|&(lang, patterns)| {
                (
                    lang,
                    patterns
                        .iter()
                        .map(|(s, n)| (Regex::new(&format!("(?m){s}")).unwrap(), *n))
                        .collect(),
                )
            })
            .collect()
    });
    let mut score = 0;
    for &lang in languages {
        if let Some((_, weights)) = WEIGHTS.iter().find(|v| v.0 == lang) {
            let weight = weights
                .iter()
                .map(|(re, n)| n * re.find_iter(code).count())
                .sum::<usize>();
            if weight > score {
                best = lang;
                score = weight;
            }
        }
    }
    best
}

fn manifest(code: &str, path: &str, key: &str) -> bool {
    let lower = format!("{path} {key}").to_lowercase();
    if MANIFEST_WORDS.iter().any(|word| lower.contains(word)) {
        return true;
    }
    let first = code
        .trim_start()
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    first.starts_with('<')
        || first.starts_with("// swift-tools-version")
        || first.starts_with("package.swift")
        || (code.contains("plugins")
            && re!(r"(?m)^\s*plugins\s*\{").is_match(code)
            && re!(r"\bid\s*\(").is_match(code))
        || (code.contains("implementation") && re!(r"(?m)^\s*dependencies\s*\{").is_match(code))
        || (re!(r"-(?:keep|dontwarn|assumenosideeffects)").is_match(code)
            && re!(r"(?m)^\s*-(?:keep|keepclassmembers|dontwarn|assumenosideeffects)\b")
                .is_match(code))
        || MANIFEST_SUFFIXES.iter().any(|ext| first.ends_with(ext))
            && re!(r"^(?://|#|/\*)\s*[\w./-]+\.\w+$").is_match(&first)
}

struct Field<'a> {
    keys: Vec<&'a str>,
    body: &'a str,
    span: Range<usize>,
}

fn visit_value<'a>(value: &'a Value, keys: &mut Vec<&'a str>, out: &mut Vec<Field<'a>>) {
    if let Some(body) = value.as_str()
        && let Some(span) = value.span()
    {
        if body.contains('\n')
            || body.contains('\r')
            || keys
                .last()
                .is_some_and(|key| explicit(key, &keys[..keys.len() - 1], body))
        {
            out.push(Field {
                keys: keys.clone(),
                body,
                span,
            });
        }
    } else if let Some(values) = value.as_array() {
        for value in values.iter() {
            visit_value(value, keys, out);
        }
    } else if let Some(table) = value.as_inline_table() {
        visit(table, keys, out);
    }
}

fn visit<'a>(table: &'a dyn TableLike, keys: &mut Vec<&'a str>, out: &mut Vec<Field<'a>>) {
    for (key, item) in table.iter() {
        keys.push(key);
        match item {
            Item::Value(value) => visit_value(value, keys, out),
            Item::ArrayOfTables(items) => {
                for table in items.iter() {
                    visit(table, keys, out)
                }
            }
            Item::Table(table) => visit(table, keys, out),
            Item::None => {}
        }
        keys.pop();
    }
}

fn explicit(key: &str, segments: &[&str], body: &str) -> bool {
    if key == "example"
        && !body.contains('\n')
        && re!(r"^(?:[\w./-]+/[\w./-]+\.\w+:\s|[\w /-]+\s→\s)").is_match(body.trim_start())
    {
        return false;
    }
    CODE_KEYS.contains(&key)
        || key.ends_with("_example")
        || (!matches!(key, "notes" | "title")
            && segments.iter().any(|s| EXAMPLE_TABLES.contains(s)))
        || (matches!(
            key,
            "bad" | "good" | "wrong" | "correct" | "incorrect" | "right"
        ) && !re!(r"^[\w ,.'-]+$").is_match(body))
}

struct Sample<'a> {
    offset: usize,
    text: &'a str,
    language: Option<Language>,
    fence: bool,
}

fn samples<'a>(
    body: &'a str,
    key: &str,
    explicit: bool,
    languages: &[Language],
) -> Vec<Sample<'a>> {
    let mut samples = Vec::new();
    let mut start = 0;
    let mut surrounding = false;
    let mut last = 0;
    while start < body.len() {
        let end = body[start..].find('\n').map_or(body.len(), |n| start + n);
        let first = body[start..end].trim_start_matches([' ', '\t']);
        let mark = first.as_bytes().first().copied().unwrap_or(0);
        let width = first.bytes().take_while(|&b| b == mark).count();
        if !matches!(mark, b'`' | b'~') || width < 3 || end == body.len() {
            start = end + 1;
            continue;
        }
        let info = first[width..]
            .trim_start()
            .split(|c: char| !c.is_ascii_alphanumeric() && !"_+#.-".contains(c))
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let mut close = end + 1;
        let mut found = false;
        while close < body.len() {
            let right = body[close..].find('\n').map_or(body.len(), |n| close + n);
            let run = body[close..right].trim_matches([' ', '\t']);
            if run.len() >= width && run.bytes().all(|b| b == mark) {
                surrounding |= !body[last..start].trim().is_empty();
                let text = &body[end + 1..close];
                let language = if info.is_empty() {
                    Some(detect(text, languages))
                } else {
                    fence_language(&info)
                };
                samples.push(Sample {
                    offset: end + 1,
                    text,
                    language,
                    fence: true,
                });
                last = right;
                start = right + 1;
                found = true;
                break;
            }
            close = right + 1;
        }
        if !found {
            start = end + 1;
        }
    }
    if !samples.is_empty() {
        if explicit && (surrounding || !body[last..].trim().is_empty()) {
            samples.push(Sample {
                offset: 0,
                text: body,
                language: Some(detect(body, languages)),
                fence: false,
            });
        }
    } else if key != "detail" || !body.trim_start().starts_with('`') {
        if explicit && !re!(r"^[\p{XID_Start}_]\p{XID_Continue}*$").is_match(body) {
            samples.push(Sample {
                offset: 0,
                text: body,
                language: Some(detect(body, languages)),
                fence: false,
            });
        } else if body.contains('\n') {
            samples.push(Sample {
                offset: 0,
                text: body,
                language: None,
                fence: false,
            });
        }
    }
    samples
}

/// Positions are byte offsets into decoded UTF-8. Escaped newlines do not
/// advance the physical line, and a TOML fold can advance it mid-token.
fn source_lines(raw: &str, mut line: usize) -> Vec<(usize, usize)> {
    let bytes = raw.as_bytes();
    let basic = bytes.first() == Some(&b'"');
    let width = if bytes.len() >= 6 && bytes[..3].iter().all(|&b| b == bytes[0]) {
        3
    } else {
        1
    };
    let mut i = width;
    if width == 3 {
        if bytes.get(i) == Some(&b'\r') {
            i += 1;
        }
        if bytes.get(i) == Some(&b'\n') {
            i += 1;
            line += 1;
        }
    }
    let mut positions = vec![(0, line)];
    let mut pos = 0;
    while i + width < bytes.len() {
        let b = bytes[i];
        i += 1;
        if b == b'\r' {
            continue;
        }
        if b == b'\n' {
            line += 1;
            pos += 1;
            positions.push((pos, line));
            continue;
        }
        if basic && b == b'\\' && i < bytes.len() {
            let c = bytes[i];
            if c.is_ascii_whitespace() {
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    line += usize::from(bytes[i] == b'\n');
                    i += 1;
                }
                positions.push((pos, line));
                continue;
            }
            i += 1;
            if c == b'u' || c == b'U' {
                let end = i + if c == b'u' { 4 } else { 8 };
                let decoded = raw
                    .get(i..end)
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
                    .and_then(char::from_u32);
                let crlf = decoded == Some('\r')
                    && raw.get(end..).is_some_and(|after| {
                        [
                            "\\n",
                            "\\u000A",
                            "\\u000a",
                            "\\U0000000A",
                            "\\U0000000a",
                            "\n",
                        ]
                        .iter()
                        .any(|prefix| after.starts_with(prefix))
                    });
                if !crlf {
                    pos += decoded.map_or(1, char::len_utf8);
                }
                i = end;
                continue;
            }
            if c == b'r' && raw[i..].starts_with("\\n") {
                continue;
            }
        }
        pos += 1;
    }
    positions
}

fn normalize(sample: &Sample<'_>, lines: &mut [(usize, usize)]) -> (String, usize) {
    let text = sample.text;
    let mut result = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut count = 0;
    let mut mark = 0;
    for capture in re!(r"\{[A-Za-z_][A-Za-z0-9_-]*\}").find_iter(text) {
        let before = text[..capture.start()].trim_end();
        if re!(r#"(?s)^\s*(?:(?:/\*.*?\*/|//[^\n]*)\s*)*from\s*["']"#)
            .is_match(&text[capture.end()..])
            && !text[capture.end()..].starts_with('.')
            && before.rsplit_once("import").is_some_and(|(prefix, tail)| {
                let line = prefix.rsplit('\n').next().unwrap_or_default();
                !line.contains("//")
                    && !line.ends_with(|c: char| c.is_alphanumeric() || c == '_')
                    && re!(
                        r"(?s)^\s*(?:type\b\s*)?(?:[\w$]+\s*,\s*)?(?:(?:/\*.*?\*/|//[^\n]*)\s*)*$"
                    )
                    .is_match(tail)
            })
        {
            continue;
        }
        if sample.language == Some("typescript")
            && before.ends_with(['(', ','])
            && text[capture.end()..]
                .trim_start()
                .starts_with([':', ')', ',', '='])
        {
            continue;
        }
        if before.strip_suffix("export").is_some_and(|prefix| {
            !prefix.trim_end().ends_with(['.', '#'])
                && !prefix.ends_with(|c: char| c.is_alphanumeric() || c == '_')
        }) {
            continue;
        }
        if sample.language == Some("typescript")
            && !text[capture.end()..]
                .starts_with(|c: char| c.is_alphanumeric() || c == '.' || c == '_')
            && re!(r"\b(?:export|const|let|var)(?:\s+type)?$").is_match(before)
        {
            continue;
        }
        while mark < lines.len() && lines[mark].0 <= capture.start() {
            lines[mark].0 = lines[mark].0 - cursor + result.len();
            mark += 1;
        }
        result.push_str(&text[cursor..capture.start()]);
        result.push_str("Placeholder");
        count += 1;
        cursor = capture.end();
        while mark < lines.len() && lines[mark].0 < cursor {
            lines[mark].0 = result.len();
            mark += 1;
        }
    }
    for (pos, _) in &mut lines[mark..] {
        *pos = *pos - cursor + result.len();
    }
    result.push_str(&text[cursor..]);
    (result, count)
}

fn has_excerpt_marker(body: &str) -> bool {
    re!(r"(?i)\.\.\.|…|excerpt|this example shows|every other").is_match(body)
        && re!(r"(?im)^\s*(?://|#|\*)?\s*(?:\.\.\.|…)\s*$|/\*\s*(?:…|\.\.\.)\s*\*/|\bexcerpt\b|\bthis example shows\b|\bevery other\b").is_match(body)
}

pub(super) fn extract(
    path: &str,
    source: &str,
    target: &str,
    languages: &[Language],
    doc: &Item,
    corpus: &mut Corpus,
) {
    let Some(table) = doc.as_table_like() else {
        return;
    };
    let stem = path.rsplit('/').next().unwrap().trim_end_matches(".toml");
    let module = crate::input::dig(doc, "metadata.file_pattern")
        .and_then(Item::as_str)
        .is_none_or(|pattern| {
            !pattern.contains(',')
                || pattern.split(',').any(|part| {
                    part.trim()
                        .rsplit('/')
                        .next()
                        .unwrap()
                        .rsplit_once('.')
                        .is_some_and(|(s, _)| s == stem)
                })
        });
    let mut fields = Vec::new();
    visit(table, &mut Vec::new(), &mut fields);
    fields.sort_by_key(|field| field.span.start);
    let newlines = source
        .match_indices('\n')
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    for field in fields {
        let Some((&key, segments)) = field.keys.split_last() else {
            continue;
        };
        let inventory = target.is_empty();
        if inventory
            && (segments != ["examples", "rust"]
                || !corpus
                    .languages
                    .get(key)
                    .is_some_and(|l| l.contains(&"rust")))
        {
            continue;
        }
        let normalized;
        let body = if field.body.contains('\r') {
            normalized = field.body.replace("\r\n", "\n").replace('\r', "\n");
            &normalized
        } else {
            field.body
        };
        let samples = samples(body, key, explicit(key, segments, body), languages);
        if samples.is_empty() {
            continue;
        }
        let wrong=field.keys.iter().any(|s|re!(r"(?i)(?:^|[_.-])(bad|wrong|incorrect|anti[_-]?patterns?|avoid|forbidden|not_recommended)(?:$|[_.-])").is_match(s))
            || re!(r"(?i)❌|(?://|#)\s*(?:BAD|WRONG)\b|\bBAD EXAMPLE\b").is_match(&body[..body.match_indices('\n').nth(5).map_or(body.len(),|(at,_)|at)]);
        // Most bodies contain none of the literal markers. Test the cheap
        // alternatives before matching full lines and Unicode word boundaries.
        let excerpt = has_excerpt_marker(body);
        let mut line_map = None;
        for sample in samples {
            if inventory && (wrong || sample.language != Some("rust")) {
                continue;
            }
            let stats = &mut corpus.stats;
            stats.read += 1;
            if wrong {
                stats.wrong += 1;
                continue;
            }
            if !inventory {
                stats.excerpt += usize::from(excerpt);
            }
            if manifest(sample.text, path, key) {
                stats.manifests += 1;
                continue;
            }
            let Some(language) = sample.language else {
                if sample.fence {
                    stats.noncode_fences += 1;
                } else {
                    stats.prose += 1;
                }
                stats.placeholders += normalize(&sample, &mut []).1;
                continue;
            };
            let map = line_map.get_or_insert_with(|| {
                source_lines(
                    source.get(field.span.clone()).unwrap_or_default(),
                    newlines.partition_point(|&at| at < field.span.start) + 1,
                )
            });
            let index = map.partition_point(|&(pos, _)| pos <= sample.offset);
            let line = map[index - 1].1;
            let mut lines = vec![(0, line)];
            lines.extend(
                map[index..]
                    .iter()
                    .take_while(|&&(pos, _)| pos <= sample.offset + sample.text.len())
                    .map(|&(pos, n)| (pos - sample.offset, n)),
            );
            let (text, count) = normalize(&sample, &mut lines);
            if !inventory {
                stats.placeholders += count;
            }
            corpus.snippets.push(Snippet {
                target: if inventory { key } else { target }.into(),
                language,
                file: path.into(),
                line,
                text: text.into_boxed_str(),
                lines: lines.into_boxed_slice(),
                excerpt,
                module,
                body: key == "body",
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn check(text: &str, expected: &str, count: usize) {
        let mut lines = text
            .match_indices('\n')
            .enumerate()
            .map(|(line, (at, _))| (at + 1, line + 1))
            .collect::<Vec<_>>();
        let sample = Sample {
            offset: 0,
            text,
            language: Some("typescript"),
            fence: false,
        };
        assert_eq!(normalize(&sample, &mut lines), (expected.to_owned(), count));
        let expected_lines = expected
            .match_indices('\n')
            .enumerate()
            .map(|(line, (at, _))| (at + 1, line + 1))
            .collect::<Vec<_>>();
        assert_eq!(lines, expected_lines);
    }

    #[test]
    fn typescript_commented_import_preserves_offsets_inside_fences() {
        check(
            r#"```ts
import /* before
 */ {MissingType} /* after */ from './{module}';
// import {example} from './unused';
```"#,
            r#"```ts
import /* before
 */ {MissingType} /* after */ from './Placeholder';
// import Placeholder from './unused';
```"#,
            2,
        );
    }
    #[test]
    fn fenced_imports_are_independent_of_markdown_prose() {
        check(
            r#"{title}
```ts
import {FirstType} from './{path}'; /*
```
Here's another:
~~~ts
import /* note */ {SecondType} from './lib';
~~~"#,
            r#"Placeholder
```ts
import {FirstType} from './Placeholder'; /*
```
Here's another:
~~~ts
import /* note */ {SecondType} from './lib';
~~~"#,
            2,
        );
    }
    #[test]
    fn typescript_binding_patterns_own_the_local_spelling() {
        check(
            r#"const {Project}Api = create(); const {Factory} = source;"#,
            r#"const PlaceholderApi = create(); const {Factory} = source;"#,
            1,
        );
    }

    fn extract_source(language: &'static str, source: &str) -> Corpus {
        let doc =
            shared_serialization_infrastructure::toml_edit::ImDocument::parse(source.to_owned())
                .unwrap();
        let mut corpus = Corpus::default();
        extract(
            "app/code-structures/examples.toml",
            source,
            "app",
            &[language],
            doc.as_item(),
            &mut corpus,
        );
        corpus
    }
    #[test]
    fn typescript_single_line_import_keeps_only_real_placeholders() {
        let corpus = extract_source(
            "typescript",
            r#"declaration = "import {MissingType} from './{module}';"
"#,
        );
        assert_eq!(corpus.stats.placeholders, 1);
        assert_eq!(corpus.snippets.len(), 1);
        assert_eq!(
            corpus.snippets[0].text.as_ref(),
            "import {MissingType} from './Placeholder';"
        );
    }
    #[test]
    fn example_notes_keep_only_fenced_code() {
        let corpus = extract_source(
            "kotlin",
            r#"[examples]
notes = """
The registry exposes its constants: `RegistryValues.SAMPLE` is generated.
"""
sample_file = """val x: `SampleType` = create()"""
[examples.more]
notes = """
A note about the sample: `IgnoredType`.
```kotlin
val f: `FencedType` = create()
```
"""
[examples.short]
notes = "A note about a call: `IgnoredType`.create()"
sample_file = "val s: `SingleLineType` = create()"
"#,
        );
        let expected = [
            ("SampleType", 5),
            ("FencedType", 10),
            ("SingleLineType", 15),
        ];
        assert_eq!(corpus.snippets.len(), expected.len());
        for (snippet, (name, line)) in corpus.snippets.iter().zip(expected) {
            let at = snippet.text.find(name).unwrap();
            assert_eq!(snippet.line_at(at), line);
        }
    }
}
