//! Task intent, scoring inputs and query limits.
use crate::{
    facts::{ARBITER, EdgeProvenance, GraphNode},
    paths::{normalize_relative_input, path_components},
};
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::BTreeSet;
#[derive(Default)]
pub struct TaskPackFilter<'a> {
    pub task: &'a str,
    pub target: Option<&'a str>,
    pub files: &'a [&'a str],
    pub category: Option<&'a str>,
    pub max_bytes: Option<usize>,
}

pub const DEFAULT_BYTES: usize = 16_384;
pub const MIN_BYTES: usize = 1024;
pub const MAX_BYTES: usize = 65_536;

impl TaskPackFilter<'_> {
    pub fn validate(&self) -> Result<()> {
        if self.task.trim().is_empty() {
            return Err(HachiError::InvalidArgument("task must be non-empty".into()));
        }
        if !(MIN_BYTES..=MAX_BYTES).contains(&self.max_bytes.unwrap_or(DEFAULT_BYTES)) {
            return Err(HachiError::InvalidArgument(format!(
                "max_bytes must be in {MIN_BYTES}..={MAX_BYTES}"
            )));
        }
        for file in self.files {
            if file.trim().is_empty()
                || path_components(&normalize_relative_input(file)?).is_empty()
            {
                return Err(HachiError::InvalidArgument(
                    "files must contain non-empty relative paths".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Rank {
    pub score: usize,
    pub hop: usize,
    pub provenance: EdgeProvenance,
    pub why: Vec<String>,
    pub dep_path: Vec<String>,
}

pub fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() > 2)
        .map(|word| word.to_lowercase())
        .filter(|s| {
            !matches!(
                s.as_str(),
                "the" | "for" | "and" | "add" | "update" | "new" | "from" | "with" | "src" | "toml"
            )
        })
        .map(|mut s| {
            if s.len() > 4 && s.ends_with('s') {
                s.pop();
            }
            s
        })
}

pub type Matches<'a> = [Vec<(&'a GraphNode, Rank)>; 4];

pub const AUTHORITATIVE_GATES: &[&str] = &[
    "hachi check",
    "hachi boundaries",
    "hachi module-files",
    "hachi audit",
    "hachi contracts verify --strict-pin",
];

pub const SAFETY_CRITICAL_RULES: &[&str] = &[
    "model-opacity",
    "security-privacy",
    "redaction",
    "cross-workspace-owners",
    "cross-repo-contracts",
];

#[derive(Default)]
pub struct Terms<'a> {
    pub layers: BTreeSet<&'a str>,
    pub keywords: BTreeSet<String>,
}

impl<'a> Terms<'a> {
    const LIMIT: usize = 64;

    pub fn add_review_file(&mut self, path: &str, layers: impl IntoIterator<Item = &'a str>) {
        self.layers.extend(layers);
        if self.keywords.len() < Self::LIMIT {
            self.keywords.extend(words(path).take(16));
        }
    }

    pub fn ranked(mut self) -> Vec<String> {
        // Only ordinary keywords can be dropped when the budget fills up.
        for &layer in &self.layers {
            self.keywords.remove(layer);
        }
        let remaining = Self::LIMIT.saturating_sub(self.layers.len());
        self.layers
            .into_iter()
            .map(str::to_owned)
            .chain(self.keywords.into_iter().take(remaining))
            .collect()
    }
}

pub fn is_dep_task(task_lc: &str) -> bool {
    [
        "depend",
        "import",
        "crate",
        "package",
        "cargo.toml",
        "package.json",
        "owner",
        "firewall",
        "external",
    ]
    .iter()
    .any(|kw| task_lc.contains(kw))
}

pub fn is_layer_task(task_lc: &str) -> bool {
    [
        "layer",
        "depend",
        "import",
        "boundary",
        "boundaries",
        "ddd",
        "domain",
        "application",
        "infrastructure",
        "presentation",
        "api",
        "export",
    ]
    .iter()
    .any(|kw| task_lc.contains(kw))
}
/// Deterministically identify Lane-A mandatory constraints for the resolved selection.
pub fn mandatory_reason(
    node: &GraphNode,
    matched_layers: &BTreeSet<String>,
    files: &[(String, bool)],
    task_lc: &str,
    terms: &[String],
) -> Option<&'static str> {
    let is_target_rule = node.target != ARBITER;
    let path_lc = node.path.to_ascii_lowercase();
    let id_lc = node.id.to_ascii_lowercase();

    // 1. Direct layer index (_<layer>_layer_rules.toml) for any matched layer.
    if is_target_rule && !matched_layers.is_empty() {
        for layer in matched_layers {
            let marker = format!("_{layer}_layer_rules.toml");
            if path_lc.ends_with(&marker) {
                return Some("direct_layer_index");
            }
        }
    }
    // 2. Target layer-dependencies.toml whenever a source file/layer or layer task is active.
    if is_target_rule
        && (id_lc == "layer-dependencies" || path_lc.ends_with("/layer-dependencies.toml"))
        && (!files.is_empty() || !matched_layers.is_empty() || is_layer_task(task_lc))
    {
        return Some("layer_dependencies");
    }
    // 3. Dependency ownership rule when task touches imports/manifests/deps.
    if is_target_rule
        && is_dep_task(task_lc)
        && matches!(
            id_lc.as_str(),
            "external-crates" | "external-dependencies" | "external-dependency-wrapping"
        )
    {
        return Some("dependency_ownership");
    }
    // 4. Active product override overriding a stack rule.
    if node.path.starts_with("product/overrides/") {
        return Some("active_override");
    }
    // 5. Safety-critical cross-target rule directly matched by task terms.
    if node.target == ARBITER
        && SAFETY_CRITICAL_RULES.contains(&id_lc.as_str())
        && terms
            .iter()
            .any(|t| id_lc.contains(t) || node.category.to_ascii_lowercase().contains(t))
    {
        return Some("safety_critical_match");
    }
    None
}
