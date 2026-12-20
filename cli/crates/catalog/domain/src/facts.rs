//! Catalog node identity, scope, relations and evidence.
use std::collections::BTreeSet;
pub const ARBITER: &str = "_cross_target";

/// `rel` below the directory `dir` (with `dir/` removed).
pub fn rel_below<'a>(rel: &'a str, dir: &str) -> &'a str {
    rel.strip_prefix(dir)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(rel)
}

// Keep exported CI, local instructions and diff recommendations in agreement.
pub fn target_checks(target: &str) -> &'static [&'static str] {
    match target {
        "rust-runtime" => &[
            "cargo fmt --all --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo xtask check",
            "cargo test --workspace",
        ],
        "wasm-runtime" => &[
            "cargo fmt --all --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo xtask check",
            "pnpm --dir worker run lint",
            "pnpm --dir worker run typecheck",
            "cargo test --workspace",
            "pnpm --dir worker test",
            "cargo xtask build-wasm",
        ],
        "typescript-sdk" => &[
            "pnpm run lint",
            "pnpm run typecheck",
            "node tooling/check_boundaries.mjs",
            "pnpm test",
            "pnpm run build",
            "pnpm run api:check",
        ],
        _ => &[],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Target,
    Rule,
    FolderStructure,
    Template,
    ChecklistRow,
    Contract,
}

#[derive(Clone, Debug)]
pub struct GraphNode {
    pub kind: Kind,
    pub folder_check: bool,
    pub target: String,
    pub path: String,
    pub id: String,
    pub category: String,
    pub layer: String,
    pub summary: String,
    pub binds: Vec<String>,
    pub search: String,
}

impl GraphNode {
    pub fn is_layout_rule(&self) -> bool {
        self.kind == Kind::Rule
            && rel_below(rel_below(&self.path, "product/overrides"), &self.target)
                .starts_with("folder-structures/")
    }

    // Nodes retain only active bindings. An empty list is unrestricted.
    pub fn shares_scope_with(&self, other: &Self) -> bool {
        self.binds.is_empty()
            || other.binds.is_empty()
            || self.binds.iter().any(|t| other.binds.contains(t))
    }

    pub fn applies_to(&self, targets: &BTreeSet<&str>) -> bool {
        targets.contains(self.target.as_str())
            && (self.binds.is_empty()
                || self
                    .binds
                    .iter()
                    .any(|t| (t != ARBITER || targets.len() == 1) && targets.contains(t.as_str())))
    }

    pub fn new(kind: Kind, target: &str, path: &str) -> Self {
        Self {
            kind,
            folder_check: false,
            target: target.into(),
            path: path.into(),
            id: String::new(),
            category: String::new(),
            layer: String::new(),
            summary: String::new(),
            binds: Vec::new(),
            search: String::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum EdgeProvenance {
    Declared,
    Derived,
    Inferred,
    Unresolved,
}

use EdgeProvenance::*;

impl EdgeProvenance {
    pub fn label(self) -> &'static str {
        match self {
            Declared => "Declared",
            Derived => "Derived",
            Inferred => "Inferred",
            Unresolved => unreachable!("diagnostics are never traversed"),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Relation {
    AppliesTo,
    MustRead,
    InheritsFrom,
    Governs,
    Produces,
    Consumes,
    // A trailing slash denotes a directory. Other roots name exact files.
    OwnsPath { root: String, layer: String },
}

#[derive(Debug)]
pub struct GraphEdge {
    pub relation: Relation,
    pub provenance: EdgeProvenance,
}

impl Relation {
    pub fn label(&self) -> &'static str {
        match self {
            Relation::AppliesTo => "AppliesTo",
            Relation::MustRead => "MustRead",
            Relation::InheritsFrom => "InheritsFrom",
            Relation::Governs => "Governs",
            Relation::Produces => "Produces",
            Relation::Consumes => "Consumes",
            Relation::OwnsPath { .. } => "OwnsPath",
        }
    }
}
