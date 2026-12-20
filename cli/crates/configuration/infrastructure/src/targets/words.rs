//! Product vocabulary and registry-code scans share the same ordered inventory.
mod codes;
mod pattern;
use crate::context::Context;
use crate::data::{doc, find, quote, walk};
use configuration_application::targets::count;
use configuration_domain::{
    report::Report,
    targets::words::{EXEMPTIONS, EXPLANATION},
};
use pattern::{MODULE, Patterns, VOCAB, Vocabulary, split_camel};
use std::collections::{BTreeMap, BTreeSet};

const CLEAN: &str = "scripts/clean_targets.txt";

fn enforce<'a>(ctx: &Context<'a>, result: &mut Report) -> BTreeSet<&'a str> {
    let Some(text) = ctx.files.get(CLEAN).filter(|_| !ctx.lossy.contains(CLEAN)) else {
        result.notes.push(format!(
            "{CLEAN}: not found; every target is in report mode"
        ));
        return BTreeSet::new();
    };
    let (active, unknown): (BTreeSet<_>, BTreeSet<_>) = text
        .lines()
        .map(|s| s.split('#').next().unwrap().trim())
        .filter(|s| !s.is_empty())
        .partition(|s| ctx.targets.iter().any(|t| t == s));
    if !unknown.is_empty() {
        result.notes.push(format!(
            "{CLEAN} names no registered target, ignored: {}",
            unknown.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    active
}

fn exemption(path: &str, line: &str, hit: &pattern::Hit<'_>) -> Option<usize> {
    EXEMPTIONS.iter().position(|&(file, term, fragment, _)| {
        file == path
            && term.eq_ignore_ascii_case(hit.term)
            && line
                .match_indices(fragment)
                .any(|(i, _)| hit.start >= i && hit.end <= i + fragment.len())
    })
}

fn path_hits(
    path: &str,
    patterns: &Patterns,
    mut on_hit: impl FnMut(&str, &str),
) -> Result<(), String> {
    if patterns.empty() {
        return Ok(());
    }
    let mut seen = BTreeSet::new();
    let mut hits = Vec::new();
    for part in path.split('/') {
        for text in [part, &split_camel(part, true)] {
            patterns.hits(text, &mut hits)?;
            for hit in hits.drain(..) {
                if seen.insert(hit.term.to_lowercase()) {
                    on_hit(hit.term, &text[hit.start..hit.end]);
                }
            }
        }
    }
    Ok(())
}

fn module_lines<'a>(
    ctx: &Context<'a>,
    path: &str,
    text: &str,
    names: &BTreeSet<&str>,
) -> BTreeMap<usize, &'a str> {
    let mut lines = BTreeMap::new();
    if names.is_empty() {
        return lines;
    }
    for (_, value) in find(doc(ctx, path), "module") {
        if let Some(name) = value.as_str()
            && names.contains(name)
            && let Some(span) = value.span()
        {
            let raw = &text[span.clone()];
            let first = text[..span.start].matches('\n').count()
                + 1
                + usize::from(raw.starts_with("\"\"\"\n") || raw.starts_with("'''\n"));
            lines.insert(first, name);
        }
    }
    lines
}

#[derive(Default)]
struct Stats {
    words: BTreeMap<String, usize>,
    weak: BTreeMap<String, usize>,
    weak_files: usize,
    used: BTreeSet<usize>,
    exempt: usize,
    binary: usize,
    lossy: usize,
    scanned: usize,
    totals: BTreeMap<String, (usize, usize, bool)>,
}

fn record(counts: &mut BTreeMap<String, usize>, term: &str) {
    *counts.entry(term.to_owned()).or_default() += 1;
}

fn top(values: &BTreeMap<String, usize>) -> String {
    let mut items: Vec<_> = values.iter().collect();
    items.sort_by_key(|&(_, n)| std::cmp::Reverse(*n));
    items
        .into_iter()
        .take(10)
        .map(|(s, n)| format!("\"{s}\" {n}"))
        .collect::<Vec<_>>()
        .join(", ")
}

impl Stats {
    fn file(
        &mut self,
        ctx: &Context<'_>,
        vocab: &Vocabulary<'_>,
        path: &str,
        text: &str,
        enforced: bool,
        fail: &mut Vec<String>,
    ) -> Result<usize, String> {
        let mut total = 0;
        let mut weak = false;
        path_hits(path, &vocab.hard, |term, found| {
            record(&mut self.words, term);
            total += 1;
            if enforced {
                fail.push(format!("{path}: file name: \"{found}\" ({term})"));
            }
        })?;
        path_hits(path, &vocab.weak, |term, _| {
            record(&mut self.weak, term);
            weak = true;
        })?;
        if ctx.binary.contains(path) {
            self.binary += 1;
        } else {
            self.lossy += usize::from(ctx.lossy.contains(path));
            self.scanned += 1;
            let modules = module_lines(ctx, path, text, &vocab.names);
            let scan_modules = vocab
                .module_names
                .as_ref()
                .is_none_or(|re| re.is_match(text));
            if modules.is_empty()
                && !(scan_modules && vocab.modules.may_match(text))
                && !vocab.base.may_match(text)
                && !vocab.hard.may_match(text)
                && !vocab.weak.may_match(text)
            {
                self.weak_files += usize::from(weak);
                return Ok(total);
            }
            let mut hits = Vec::new();
            for (i, line) in text.lines().enumerate() {
                let number = i + 1;
                let mut module = false;
                vocab.base.hits(line, &mut hits)?;
                if scan_modules {
                    vocab.modules.hits(line, &mut hits)?;
                }
                vocab.hard.hits(line, &mut hits)?;
                let mut keep = |term: &str, found: &str| {
                    record(&mut self.words, term);
                    total += 1;
                    if enforced {
                        let excerpt: String = line.trim().chars().take(120).collect();
                        fail.push(format!(
                            "{path}:{number}: \"{found}\" ({term}) in: {excerpt}"
                        ));
                    }
                };
                for hit in hits.drain(..) {
                    if let Some(row) = exemption(path, line, &hit) {
                        self.used.insert(row);
                        self.exempt += 1;
                    } else {
                        module |= hit.term == MODULE;
                        keep(hit.term, &line[hit.start..hit.end]);
                    }
                }
                if !module && let Some(name) = modules.get(&number) {
                    keep(MODULE, name);
                }
                vocab.weak.hits(line, &mut hits)?;
                for hit in hits.drain(..) {
                    record(&mut self.weak, hit.term);
                    weak = true;
                }
            }
        }
        self.weak_files += usize::from(weak);
        Ok(total)
    }

    fn notes(&self, notes: &mut Vec<String>) {
        notes.push(EXPLANATION.into());
        notes.push(format!("binary files: {} left out of the content scan (a NUL byte in the first 8 KiB); every file name was still scanned",count(self.binary,"file")));
        if self.lossy > 0 {
            notes.push(format!(
                "non-UTF-8 files: {} scanned with replacement characters, not skipped",
                count(self.lossy, "file")
            ));
        }
        for (group, &(hits, files, enforced)) in &self.totals {
            notes.push(format!(
                "{group}: {} in {} ({})",
                count(hits, "hit"),
                count(files, "file"),
                if enforced { "enforce" } else { "report" }
            ));
        }
        if !self.words.is_empty() {
            notes.push(format!("top words: {}", top(&self.words)));
            if self.words.len() > 10 {
                notes.push(format!("{} more word(s) with hits", self.words.len() - 10));
            }
        }
        if self.exempt > 0 {
            notes.push(format!(
                "{} allowed by the explicit per-line exemption list",
                count(self.exempt, "hit")
            ));
        }
        for (index, &(path, word, fragment, reason)) in EXEMPTIONS.iter().enumerate() {
            if !self.used.contains(&index) {
                notes.push(format!(
                    "unused exemption: {path}: \"{word}\" (fragment {}): {reason}",
                    quote(fragment)
                ));
            }
        }
        if !self.weak.is_empty() {
            notes.push(format!(
                "weak phrases: {} in {}, counted and never failed (top: {}{})",
                count(self.weak.values().sum(), "hit"),
                count(self.weak_files, "file"),
                top(&self.weak),
                if self.weak.len() > 10 { " ..." } else { "" }
            ));
        }
    }
}

pub fn product_words(ctx: &Context<'_>) -> Report {
    let mut result = Report::new("product-words");
    let vocab = Vocabulary::read(ctx, &mut result);
    let config = result.failures.len();
    if ctx.cached_pin {
        result
            .notes
            .push("external cached stack skipped (validated at stack release)".into());
        result.summary = if config > 0 {
            format!(
                "{} in {VOCAB} (external cached stack skipped)",
                count(config, "vocabulary problem")
            )
        } else {
            "vocabulary valid; external cached stack skipped".into()
        };
        return result;
    }
    let files = walk(ctx);
    let (code_hits, code_summary) = codes::check(ctx, &mut result, &files);
    let enforce = enforce(ctx, &mut result);
    let targets: BTreeSet<_> = ctx
        .generated_targets()
        .chain(enforce.iter().copied())
        .collect();
    let mut groups = BTreeMap::new();
    for &target in &targets {
        groups.insert((false, target), Vec::new());
    }
    for (path, text) in files {
        let top = path.split('/').next().unwrap();
        if targets.contains(top) {
            groups.entry((false, top)).or_default().push((path, text));
        } else if !matches!(
            top,
            "config"
                | "product"
                | "examples"
                | "scripts"
                | "cli"
                | "skills"
                | "contracts.toml"
                | "hachi.toml"
        ) && !(top == "templates" && ctx.app_is_example)
            && !ctx.app_files.contains(path)
        {
            groups.entry((true, top)).or_default().push((path, text));
        }
    }
    let mut stats = Stats::default();
    for ((other, group), files) in groups {
        let enforced = other || enforce.contains(group);
        let (mut hits, mut touched) = (0, 0);
        for (path, text) in files {
            match stats.file(ctx, &vocab, path, text, enforced, &mut result.failures) {
                Ok(n) => {
                    hits += n;
                    touched += usize::from(n > 0);
                }
                Err(e) => result.failures.push(format!("{path}: {e}")),
            }
        }
        stats.totals.insert(group.into(), (hits, touched, enforced));
    }
    stats.notes(&mut result.notes);
    let mode = format!(
        "{} enforced, {} report, published stack text enforced, examples out of scope",
        enforce.len(),
        targets.len() - enforce.len()
    );
    let hit_failures = result.failures.len() - config - code_hits;
    let hits: usize = stats.words.values().sum();
    let summary = if hit_failures > 0 {
        let mut msg = format!(
            "{} in {}",
            count(hit_failures, "enforced hit"),
            count(enforce.len(), "target")
        );
        if code_hits > 0 {
            msg.push_str(&format!(", {code_summary}"));
        }
        msg
    } else if code_hits > 0 {
        code_summary
    } else if config > 0 {
        format!("{} in {VOCAB}", count(config, "vocabulary problem"))
    } else if hits > 0 {
        format!(
            "{} in {}",
            count(hits, "product-word hit"),
            count(stats.scanned, "file")
        )
    } else {
        format!("no product words in {}", count(stats.scanned, "file"))
    };
    result.summary = format!("{summary} ({mode})");
    result
}
