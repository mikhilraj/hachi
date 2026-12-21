//! The ownership of a file is determined by the most specific registry root.
//! A file root is exact. A directory root also names the directory itself,
//! e.g. an edge to the SDK workspace via a Cargo path of "../../sdk".

use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ModulePolicy {
    Legacy,
    DddV1,
}

#[derive(Debug)]
pub struct Registry {
    pub module_policy: ModulePolicy,
    /// Earlier pins delegated SDK package checks to the compliance review.
    pub sdk_packaging: bool,
    pub roots: BTreeMap<String, String>,
    pub top_level: BTreeSet<String>,
    pub reserved: BTreeSet<String>,
    pub edges: BTreeMap<String, BTreeSet<String>>,
}

impl Registry {
    pub fn owner(&self, path: &str) -> Option<&str> {
        if let Some(target) = self.roots.get(path) {
            return Some(target);
        }
        if !path.ends_with('/')
            && let Some(target) = self.roots.get(&format!("{path}/"))
        {
            return Some(target);
        }
        path.rmatch_indices('/')
            .find_map(|(i, _)| self.roots.get(&path[..=i]).map(String::as_str))
    }

    pub fn allows(&self, from: &str, to: &str) -> bool {
        self.edges
            .get(from)
            .is_some_and(|targets| targets.contains(to))
    }
}

pub fn is_configuration(path: &str) -> bool {
    matches!(
        path.split('/').next(),
        Some(".hachi" | ".code-generation-config")
    )
}
