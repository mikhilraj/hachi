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

fn is_dep_task(task_lc: &str) -> bool {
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

fn is_capability_task(task_lc: &str) -> bool {
    [
        "block",
        "catalog",
        "capability",
        "reusable",
        "clock",
        "network",
        "identity",
        "crypto",
        "observability",
        "wrapper",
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

fn is_layer_task(task_lc: &str) -> bool {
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

/// Declaration order is the priority when required rules compete for space.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Requirement {
    LayerDependencies,
    DirectLayerIndex,
    ActiveOverride,
    DependencyOwnership,
    SafetyCriticalMatch,
}

impl Requirement {
    pub fn label(self) -> &'static str {
        match self {
            Self::LayerDependencies => "layer_dependencies",
            Self::DirectLayerIndex => "direct_layer_index",
            Self::ActiveOverride => "active_override",
            Self::DependencyOwnership => "dependency_ownership",
            Self::SafetyCriticalMatch => "safety_critical_match",
        }
    }
}

/// Resolve task intent and layer filenames once for all rules in scope.
pub struct TaskRequirements<'a> {
    layer_indexes: Vec<String>,
    layers: bool,
    dependencies: bool,
    capabilities: bool,
    terms: &'a [String],
}

impl<'a> TaskRequirements<'a> {
    pub fn new(
        task: &str,
        has_files: bool,
        matched_layers: &BTreeSet<String>,
        terms: &'a [String],
    ) -> Self {
        let task = task.to_lowercase();
        Self {
            layer_indexes: matched_layers
                .iter()
                .map(|layer| format!("_{layer}_layer_rules.toml"))
                .collect(),
            layers: has_files || !matched_layers.is_empty() || is_layer_task(&task),
            dependencies: is_dep_task(&task),
            capabilities: is_capability_task(&task),
            terms,
        }
    }

    pub fn reason(&self, rule: &GraphNode) -> Option<Requirement> {
        use Requirement::*;
        let id = rule.id.to_ascii_lowercase();
        if rule.target != ARBITER {
            if self.layers {
                let path = rule.path.to_ascii_lowercase();
                if self.layer_indexes.iter().any(|index| path.ends_with(index)) {
                    return Some(DirectLayerIndex);
                }
                if id == "layer-dependencies" || path.ends_with("/layer-dependencies.toml") {
                    return Some(LayerDependencies);
                }
            }
            if self.dependencies
                && matches!(
                    id.as_str(),
                    "external-crates" | "external-dependencies" | "external-dependency-wrapping"
                )
            {
                return Some(DependencyOwnership);
            }
        }
        if rule.path.starts_with("product/overrides/") {
            return Some(ActiveOverride);
        }
        if self.capabilities && rule.target == ARBITER && id == "reusable-building-blocks" {
            return Some(DependencyOwnership);
        }
        if rule.target == ARBITER && SAFETY_CRITICAL_RULES.contains(&id.as_str()) {
            let category = rule.category.to_ascii_lowercase();
            if self
                .terms
                .iter()
                .any(|t| id.contains(t) || category.contains(t))
            {
                return Some(SafetyCriticalMatch);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::Kind;

    #[test]
    fn mandatory_rules_depend_on_task_scope_and_have_stable_priority() {
        use Requirement::*;
        let layers = BTreeSet::from(["domain".to_owned()]);
        let terms = ["security".to_owned()];
        let imports = TaskRequirements::new("Import ledger", true, &layers, &terms);
        let unrelated = TaskRequirements::new("Rename ledger", false, &BTreeSet::new(), &[]);
        let mut reasons = Vec::new();
        for (target, path, id, expected) in [
            (
                ARBITER,
                "rules/security.toml",
                "security-privacy",
                SafetyCriticalMatch,
            ),
            (
                "sdk",
                "rules/deps.toml",
                "external-dependencies",
                DependencyOwnership,
            ),
            (
                "sdk",
                "product/overrides/sdk/private.toml",
                "local",
                ActiveOverride,
            ),
            (
                "sdk",
                "rules/_domain_layer_rules.toml",
                "domain",
                DirectLayerIndex,
            ),
            (
                "sdk",
                "rules/layer-dependencies.toml",
                "layers",
                LayerDependencies,
            ),
        ] {
            let mut rule = GraphNode::new(Kind::Rule, target, path);
            rule.id = id.into();
            assert_eq!(imports.reason(&rule), Some(expected));
            assert_eq!(
                unrelated.reason(&rule),
                (expected == ActiveOverride).then_some(expected)
            );
            reasons.push(expected);
        }
        reasons.sort();
        assert_eq!(
            reasons.iter().map(|r| r.label()).collect::<Vec<_>>(),
            [
                "layer_dependencies",
                "direct_layer_index",
                "active_override",
                "dependency_ownership",
                "safety_critical_match"
            ]
        );
    }
}
