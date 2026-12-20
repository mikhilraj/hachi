//! Neutral ChangePlan operation structures, unified diff generator, and canonical tree digests.

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlanAction {
    Create,
    Update,
    Noop,
}

impl PlanAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Noop => "noop",
        }
    }

    pub fn from_contents(old: Option<&str>, new: &str) -> Self {
        match old {
            None => Self::Create,
            Some(existing) if existing == new => Self::Noop,
            Some(_) => Self::Update,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedOp {
    pub path: String,
    pub action: PlanAction,
    pub owner_target: String,
    pub pre_sha256: Option<String>,
    pub base_sha256: Option<String>,
    pub post_sha256: String,
    pub content: String,
    pub diff: String,
    pub provenance: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PlanSummary {
    pub create: usize,
    pub update: usize,
    pub noop: usize,
    pub conflicts: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstallConflict {
    pub path: String,
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedPackagePin {
    pub block_id: String,
    pub version: String,
    pub mode: String,
    pub slot: String,
    pub used_kernel_port: bool,
    pub repo: String,
    pub rev: String,
    pub distribution_tree_sha256: String,
    pub package_name: Option<String>,
    pub features: Vec<String>,
}

/// Preview-only plan produced by `blocks-application` and converted into `hachi.change_plan/v1`
/// for single-path transactional execution via `hachi_apply_plan`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockInstallPlan {
    pub target: String,
    pub workspace_root: String,
    pub requested_block: String,
    pub catalog_snapshot: String,
    pub resolved_packages: Vec<ResolvedPackagePin>,
    pub summary: PlanSummary,
    pub operations: Vec<PlannedOp>,
    pub conflicts: Vec<InstallConflict>,
    pub warnings: Vec<String>,
}

impl BlockInstallPlan {
    pub fn finalize(&mut self) {
        self.operations.sort_by(|a, b| a.path.cmp(&b.path));
        self.conflicts.sort_by(|a, b| a.path.cmp(&b.path));
        let mut summary = PlanSummary::default();
        for op in &self.operations {
            match op.action {
                PlanAction::Create => summary.create += 1,
                PlanAction::Update => summary.update += 1,
                PlanAction::Noop => summary.noop += 1,
            }
        }
        summary.conflicts = self.conflicts.len();
        self.summary = summary;
    }
}

pub fn canonical_tree_manifest(mut entries: Vec<(String, String)>) -> String {
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::new();
    for (path, sha) in entries {
        out.push_str(&path);
        out.push(':');
        out.push_str(&sha);
        out.push('\n');
    }
    out
}

pub fn unified_diff(path: &str, old: Option<&str>, new: &str) -> String {
    if old == Some(new) {
        return String::new();
    }
    let before: Vec<_> = old.unwrap_or_default().split_inclusive('\n').collect();
    let after: Vec<_> = new.split_inclusive('\n').collect();
    let common = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let tail = before[common..]
        .iter()
        .rev()
        .zip(after[common..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let start = common.saturating_sub(3);
    let skip = tail.saturating_sub(3);
    let range = |len: usize| {
        let count = len - skip - start;
        format!("{},{count}", start + usize::from(count > 0))
    };
    let from = old.map_or_else(|| "/dev/null".into(), |_| format!("a/{path}"));
    let mut result = format!(
        "--- {from}\n+++ b/{path}\n@@ -{} +{} @@\n",
        range(before.len()),
        range(after.len())
    );
    for (prefix, lines) in [
        (' ', &before[start..common]),
        ('-', &before[common..before.len() - tail]),
        ('+', &after[common..after.len() - tail]),
        (' ', &after[after.len() - tail..after.len() - skip]),
    ] {
        for line in lines {
            result.push(prefix);
            result.push_str(line);
            if !line.ends_with('\n') {
                result.push_str("\n\\ No newline at end of file\n");
            }
        }
    }
    result
}
