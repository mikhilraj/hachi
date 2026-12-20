//! Facts consumed by the two interactive configuration reports.
use std::collections::{BTreeMap, BTreeSet};

pub const COMPANION: &str = "product/_blueprints/_template.md";

pub fn scaffold(path: &str) -> bool {
    path.ends_with(".gitkeep") || path == COMPANION
}

#[derive(Default)]
pub struct Bindings {
    pub status: String,
    pub roots: String,
    pub languages: String,
    pub builds: String,
    pub bound: Vec<String>,
    pub excluded: Vec<String>,
    pub owed: Vec<String>,
}

pub type Sections = BTreeMap<i64, Vec<String>>;

#[derive(Default)]
pub struct Work {
    pub steps_run: usize,
    pub tasks: Sections,
    pub errors: Sections,
    pub other: Vec<String>,
    pub deleted: BTreeSet<String>,
    pub accounted: BTreeMap<String, BTreeSet<usize>>,
}

impl Work {
    pub fn listed(&self, file: &str, line: usize) -> bool {
        self.deleted.contains(file)
            || self
                .accounted
                .get(file)
                .is_some_and(|rows| rows.contains(&line))
    }
}

/// A small, owned summary survives release of the parsed documents.
pub struct Todo {
    pub root: String,
    pub steps: Vec<(i64, String)>,
    pub templates: usize,
    pub work: Work,
}
