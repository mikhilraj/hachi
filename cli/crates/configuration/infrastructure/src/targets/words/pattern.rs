//! Generated expressions use the linear regex engine. A supplied expression
//! owns its capture namespace, including any named and numeric backreferences.
use crate::context::Context;
use crate::data::{Data, doc, quote};
use configuration_domain::{report::Report, targets::MANIFEST};
use shared_text_infrastructure::{
    fancy_regex,
    regex::{self, Regex, escape},
};
use std::collections::BTreeSet;

pub(super) const VOCAB: &str = "product/vocabulary.toml";
pub(super) const MODULE: &str = "module-name";

#[derive(Clone, Copy)]
enum Boundary {
    Both,
    Left,
    RightHyphen,
    None,
}

enum Matcher {
    Generated(Regex, Vec<String>, Boundary),
    Supplied(Box<fancy_regex::Regex>, String),
}

#[derive(Default)]
pub(super) struct Patterns(Vec<Matcher>);

pub(super) struct Hit<'a> {
    pub term: &'a str,
    pub start: usize,
    pub end: usize,
}

fn ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

// Place boundaries *inside* the alternation so a short prefix cannot
// suppress a longer matching term. Both assertions are zero-width and
// therefore leave the separator available for the next match.
fn boundary(word: bool) -> &'static str {
    if word { r"(?-u:\b)" } else { r"(?-u:\B)" }
}

fn literal(value: &str) -> String {
    format!(
        "{}{}{}",
        boundary(value.starts_with(ident)),
        escape(value),
        boundary(value.ends_with(ident))
    )
}

impl Patterns {
    fn generated(
        &mut self,
        re: &str,
        labels: Vec<String>,
        boundary: Boundary,
        result: &mut Report,
    ) {
        match Regex::new(re) {
            Ok(pattern) => self.0.push(Matcher::Generated(pattern, labels, boundary)),
            Err(error) => result.failures.push(format!(
                "{VOCAB}: cannot compile vocabulary matcher: {error}"
            )),
        }
    }

    fn supplied(&mut self, expression: &str, phrase: bool, result: &mut Report) {
        let text = if phrase {
            expression.trim()
        } else {
            expression
        };
        // Fixed-width patterns have a unique end. Keep their boundary
        // test outside the regex, so scanning long documents never consumes
        // the backtracking budget just to search for a literal prefix.
        if !text.contains(['(', ')', '[', ']', '+', '*', '?', '|', '{', '}', '^', '$'])
            && let Ok(pattern) = regex::RegexBuilder::new(text)
                .case_insensitive(phrase)
                .build()
        {
            self.0.push(Matcher::Generated(
                pattern,
                vec![expression.to_owned()],
                Boundary::Both,
            ));
            return;
        }
        let pattern = whole_word(text);
        match fancy_regex::RegexBuilder::new(&pattern)
            .case_insensitive(phrase)
            .backtrack_limit(100_000)
            .build()
        {
            Ok(re) => self
                .0
                .push(Matcher::Supplied(Box::new(re), expression.into())),
            Err(error) => {
                let (key, kind) = if phrase {
                    ("phrases", "phrase")
                } else {
                    ("patterns", "regular expression")
                };
                result.failures.push(format!(
                    "{VOCAB}: [{key}] {} is not a valid {kind}: {error}",
                    quote(expression)
                ));
            }
        }
    }

    fn batch(&mut self, parts: Vec<(String, String)>, ignore_case: bool, result: &mut Report) {
        if parts.is_empty() {
            return;
        }
        let (alternatives, labels): (Vec<_>, Vec<_>) = parts.into_iter().unzip();
        let flags = if ignore_case { "(?i)" } else { "" };
        self.generated(
            &format!("{flags}({})", alternatives.join(")|(")),
            labels,
            Boundary::None,
            result,
        );
    }

    fn add_modules(&mut self, names: &BTreeSet<&str>, result: &mut Report) -> Option<Regex> {
        if names.is_empty() {
            return None;
        }
        let mut names: Vec<_> = names.iter().copied().collect();
        names.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let alternatives = names.into_iter().map(escape).collect::<Vec<_>>().join("|");
        use Boundary::{Both, Left, RightHyphen};
        for (pattern, boundary) in [
            (r"crates/(?:%s)/", Left),
            (r"backend/crates/(?:%s)", Both),
            (r"sdk/crates/(?:%s)", Both),
            (r":sdk:(?:%s):", Boundary::None),
            (r":feature:(?:%s)", RightHyphen),
            (r"feature/(?:%s)/", Left),
            (
                r#"(?m)(?:^|[,{.])[ \t]*(?:module|\{module\}|"module"|'module')[ \t]*=[ \t]*["'](?:%s)["']"#,
                Boundary::None,
            ),
        ] {
            self.generated(
                &pattern.replace("%s", &alternatives),
                vec![MODULE.to_owned()],
                boundary,
                result,
            );
        }
        // Every generated expression contains a literal module name.
        // If the prefilter cannot be built, keep the full pattern checks.
        Regex::new(&alternatives).ok()
    }

    fn phrases(&mut self, values: Vec<&str>, result: &mut Report) {
        let mut seen = BTreeSet::new();
        let mut parts = Vec::new();
        for phrase in values {
            if !seen.insert(phrase) {
                continue;
            }
            let text = phrase.trim();
            if text.contains(|c| r"\[](){}|+*?^$".contains(c)) {
                self.supplied(phrase, true, result);
                continue;
            }
            let mut words: Vec<_> = text
                .split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '/' | '-'))
                .filter(|s| !s.is_empty())
                .collect();
            let Some(last) = words.pop() else {
                result.failures.push(format!(
                    "{VOCAB}: [phrases] {} is not a valid phrase",
                    quote(phrase)
                ));
                continue;
            };
            let pattern = if words.is_empty() && last != text {
                literal(text)
            } else {
                let first = words.first().copied().unwrap_or(last);
                let mut pieces: Vec<_> = words.iter().map(|s| escape(s)).collect();
                let stem = escape(last);
                let mut forms = vec![
                    format!("{stem}{}", boundary(last.ends_with(ident))),
                    format!("{stem}(?:s|es){}", boundary(true)),
                ];
                if last.len() > 1 && last.ends_with(['y', 'Y']) {
                    forms.push(format!(
                        "{}ies{}",
                        escape(&last[..last.len() - 1]),
                        boundary(true)
                    ));
                }
                pieces.push(format!("(?:{})", forms.join("|")));
                let pattern =
                    pieces.join(r"(?:[ \t]+|[^A-Za-z0-9\s]+|[ \t]+[^A-Za-z0-9\s]+[ \t]+)?");
                format!("{}{pattern}", boundary(first.starts_with(ident)))
            };
            parts.push((pattern, phrase.to_owned()));
        }
        self.batch(parts, true, result);
    }

    // Only generated patterns are safe to prefilter over the entire
    // file. Custom anchors and lookarounds must see one line at a time.
    pub fn may_match(&self, source: &str) -> bool {
        self.0.iter().any(|m| match m {
            Matcher::Generated(re, _, _) => re.is_match(source),
            Matcher::Supplied(..) => true,
        })
    }

    pub fn hits<'a>(&'a self, text: &str, hits: &mut Vec<Hit<'a>>) -> Result<(), String> {
        for pattern in &self.0 {
            match pattern {
                Matcher::Generated(regex, labels, boundary) => {
                    for cap in regex.captures_iter(text) {
                        let matched = cap.get(0).unwrap();
                        let (start, end) = (matched.start(), matched.end());
                        if matches!(boundary, Boundary::Left | Boundary::Both)
                            && text[..start].ends_with(ident)
                        {
                            continue;
                        }
                        if matches!(boundary, Boundary::Both | Boundary::RightHyphen)
                            && text[end..].starts_with(ident)
                        {
                            continue;
                        }
                        if matches!(boundary, Boundary::RightHyphen) && text[end..].starts_with('-')
                        {
                            continue;
                        }
                        let index = if labels.len() == 1 {
                            0
                        } else {
                            cap.iter().skip(1).position(|v| v.is_some()).unwrap()
                        };
                        hits.push(Hit {
                            term: &labels[index],
                            start,
                            end,
                        });
                    }
                }
                Matcher::Supplied(regex, term) => {
                    for result in regex.find_iter(text) {
                        let m = result.map_err(|e| {
                            format!("pattern {} could not be evaluated: {e}", quote(term))
                        })?;
                        hits.push(Hit {
                            term,
                            start: m.start(),
                            end: m.end(),
                        });
                    }
                }
            }
        }
        Ok(())
    }
    pub fn empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn whole_word(input: &str) -> String {
    let mut text = input;
    let mut flags = String::new();
    let mut verbose = false;
    loop {
        if verbose {
            text = text.trim_start();
            if text.starts_with('#') {
                text = text.split_once('\n').map_or("", |(_, s)| s);
                continue;
            }
        }
        if let Some(comment) = text.strip_prefix("(?#") {
            let mut escaped = false;
            let end = comment.char_indices().find_map(|(i, ch)| {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == ')' {
                    return Some(i + 1);
                }
                None
            });
            if let Some(at) = end {
                text = &comment[at..];
                continue;
            }
        }
        if let Some((prefix, rest)) = text.strip_prefix("(?").and_then(|s| s.split_once(')'))
            && !prefix.is_empty()
            && prefix.chars().all(|c| "imsux".contains(c))
        {
            flags.push_str(&format!("(?{prefix})"));
            verbose |= prefix.contains('x');
            text = rest;
            continue;
        }
        break;
    }
    let newline = if verbose { "\n" } else { "" };
    format!("{flags}(?<![A-Za-z0-9_])(?:{text}{newline})(?![A-Za-z0-9_])")
}

pub(super) fn split_camel(text: &str, path: bool) -> String {
    let mut prev = ' ';
    let mut result = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_uppercase()
            && (prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || path
                    && prev.is_ascii_uppercase()
                    && chars.peek().is_some_and(char::is_ascii_lowercase))
            || !path && c.is_ascii_digit() && prev.is_ascii_alphabetic()
        {
            result.push(if path { ' ' } else { '_' });
        }
        if path && !c.is_ascii_alphanumeric() {
            if !result.ends_with(' ') {
                result.push(' ');
            }
        } else {
            result.push(c);
        }
        prev = c;
    }
    result
}

fn spellings(word: &str) -> BTreeSet<String> {
    let upper = split_camel(word, false).to_uppercase();
    let mut joined = String::new();
    let mut chars = upper.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '_'
            && joined.ends_with(|c: char| c.is_ascii_alphabetic())
            && chars.peek().is_some_and(char::is_ascii_digit)
        {
            continue;
        }
        joined.push(c);
    }
    let mut result = BTreeSet::from([upper.to_lowercase(), joined.to_lowercase(), upper]);
    result.remove(word);
    result
}

#[derive(Default)]
pub(super) struct Vocabulary<'a> {
    pub base: Patterns,
    pub modules: Patterns,
    pub module_names: Option<Regex>,
    pub hard: Patterns,
    pub weak: Patterns,
    pub names: BTreeSet<&'a str>,
}

impl<'a> Vocabulary<'a> {
    pub fn read(ctx: &Context<'a>, result: &mut Report) -> Self {
        let mut vocab = Self::default();
        let data = doc(ctx, VOCAB);
        if let Some(error) = ctx.toml_errors.get(VOCAB) {
            result
                .failures
                .push(format!("{VOCAB}: does not parse: {error}"));
        } else if data.is_none() {
            if ctx.app_files.contains("config/project.toml") || ctx.app_files.contains(MANIFEST) {
                result
                    .failures
                    .push(format!("{VOCAB}: missing required product vocabulary"));
            }
        } else {
            vocab.parse(data, result);
        }
        for row in doc(ctx, MANIFEST)
            .field("modules")
            .list()
            .unwrap_or_default()
        {
            if let Some(name) = row.field("name").as_str().filter(|s| !s.trim().is_empty()) {
                vocab.names.insert(name);
            }
        }
        vocab.module_names = vocab.modules.add_modules(&vocab.names, result);
        vocab
    }

    fn parse(
        &mut self,
        data: &'a shared_serialization_infrastructure::toml_edit::Item,
        result: &mut Report,
    ) {
        let [words, patterns, forms] = ["words", "patterns", "forms"].map(|name| {
            if name == "forms" && data.get(name).is_none() {
                return vec![];
            }
            data.field(name).field("list").strings().unwrap_or_else(|| {
                result
                    .failures
                    .push(format!("{VOCAB}: no [{name}] list array"));
                Vec::new()
            })
        });
        let phrases = data.field("phrases");
        let [hard, weak] = if phrases.is_table_like() {
            ["hard", "weak"].map(|key| {
                phrases.field(key).strings().unwrap_or_else(|| {
                    result
                        .failures
                        .push(format!("{VOCAB}: [phrases] has no {key} list array"));
                    Vec::new()
                })
            })
        } else {
            if !phrases.is_none() {
                result
                    .failures
                    .push(format!("{VOCAB}: [phrases] is not a table"));
            }
            [vec![], vec![]]
        };
        let mut parts: Vec<_> = words.iter().map(|s| (literal(s), s.to_string())).collect();
        for word in forms {
            if !words.contains(&word) {
                result.failures.push(format!(
                    "{VOCAB}: [forms] {} is not a [words] entry",
                    quote(word)
                ));
                continue;
            }
            for form in spellings(word) {
                parts.push((literal(&form), word.to_string()));
            }
        }
        self.base.batch(parts, false, result);
        for pattern in patterns {
            self.base.supplied(pattern, false, result);
        }
        self.hard.phrases(hard, result);
        self.weak.phrases(weak, result);
        if self.hard.empty() {
            result.notes.push(format!(
                "{VOCAB}: phrase scan had no hard phrases (an app may have none)"
            ));
        }
    }
}
