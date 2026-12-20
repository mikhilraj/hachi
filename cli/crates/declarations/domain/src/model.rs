//! Checked inputs and typed results, independent of the TOML representation.

use std::collections::{BTreeMap, BTreeSet};

pub type Language = &'static str;
pub type Names = BTreeSet<String>;
pub type Sources = BTreeMap<String, String>;
pub type Member = (String, &'static str);

#[derive(Default)]
pub struct Report {
    pub name: String,
    pub summary: String,
    pub failures: Vec<String>,
    pub findings: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Default)]
pub struct Corpus {
    pub targets: Vec<String>,
    pub languages: BTreeMap<String, Vec<Language>>,
    pub edges: BTreeMap<String, Vec<String>>,
    pub binds: BTreeMap<String, Vec<String>>,
    pub allow: BTreeMap<String, Sources>,
    pub contract: Sources,
    pub data: BTreeMap<String, BTreeMap<Language, Sources>>,
    pub structured: BTreeMap<String, BTreeSet<Member>>,
    pub operations: Names,
    pub snippets: Vec<Snippet>,
    pub python: BTreeMap<usize, PythonFacts>,
    pub stats: Stats,
    pub errors: Vec<Finding>,
}

pub struct Snippet {
    pub target: String,
    pub language: Language,
    pub file: String,
    pub line: usize,
    /// Keep only the completed text and line map, without builder capacity.
    pub text: Box<str>,
    /// Byte positions where the physical TOML line changes, including line folds.
    pub lines: Box<[(usize, usize)]>,
    pub excerpt: bool,
    pub body: bool,
    pub module: bool,
}

impl Snippet {
    pub fn line_at(&self, position: usize) -> usize {
        let end = self.lines.partition_point(|&(at, _)| at <= position);
        self.lines[..end]
            .last()
            .map_or(self.line, |&(_, line)| line)
    }
    pub fn template(&self) -> bool {
        self.file.contains("/code-structures/")
    }
}

#[derive(Default)]
pub struct Stats {
    pub read: usize,
    pub prose: usize,
    pub manifests: usize,
    pub wrong: usize,
    pub excerpt: usize,
    pub placeholders: usize,
    pub noncode_fences: usize,
    pub language_groups: usize,
    pub target_groups: usize,
    pub group_names: usize,
    pub k2_checked: usize,
    pub k2_skipped: usize,
    pub ctor_checked: usize,
    pub ctor_skipped: usize,
    pub member_checked: usize,
    pub member_skipped: usize,
    pub accepted: BTreeMap<(String, String, Language, &'static str, String), usize>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub target: String,
    pub kind: &'static str,
    pub file: String,
    pub line: usize,
    pub name: String,
    pub message: String,
}

impl Finding {
    pub fn input(target: &str, file: &str, kind: &'static str, message: String) -> Self {
        Self {
            target: target.into(),
            kind,
            file: file.into(),
            line: 0,
            name: kind.into(),
            message,
        }
    }
    pub fn at(
        snippet: &Snippet,
        line: usize,
        kind: &'static str,
        name: &str,
        message: String,
    ) -> Self {
        Self {
            target: snippet.target.clone(),
            kind,
            file: snippet.file.clone(),
            line,
            name: name.into(),
            message: format!("{}:{line}: {kind} {message}", snippet.file),
        }
    }
}

/// Facts from complete Python suites, kept separate from the lexical fallback
/// for incomplete excerpts. Offsets refer to decoded source bytes.
#[derive(Default)]
pub struct PythonFacts {
    pub definitions: BTreeSet<(String, &'static str)>,
    pub sites: BTreeMap<(usize, String), (&'static str, bool)>,
}
