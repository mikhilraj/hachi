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
    pub target: String,
    pub workspace_root: String,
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

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ReadPreconditionKind {
    /// Target file must exist as a non-symlink regular file with exact byte SHA-256 digest.
    ExactSha256(String),
    /// Target file must exist as a non-symlink regular file (local content edits permitted).
    ExistsRegularFile,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct ReadPrecondition {
    pub path: String,
    pub kind: ReadPreconditionKind,
}

/// Preview-only plan produced by `blocks-application` and converted into `hachi.change_plan/v1`
/// for single-path transactional execution via `hachi_apply_plan`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockInstallPlan {
    pub target: String,
    pub workspace_root: String,
    pub requested_block: String,
    pub catalog_snapshot: String,
    /// Deterministic sorted lock keys (`<target>::<block_id>`) upgraded via
    /// `--coordinate-upgrades` in addition to the primary requested target closure.
    pub coordinated_lock_keys: Vec<String>,
    /// Deterministic SHA-256 hex digest over the canonical plan scope, packages, operations,
    /// and semantic read preconditions.
    pub plan_sha256: String,
    pub resolved_packages: Vec<ResolvedPackagePin>,
    pub summary: PlanSummary,
    pub operations: Vec<PlannedOp>,
    /// Semantic read-only preconditions bound to untouched retained roots and retained managed
    /// files verified by `hachi_apply_plan` before writing any byte.
    pub read_preconditions: Vec<ReadPrecondition>,
    pub conflicts: Vec<InstallConflict>,
    pub warnings: Vec<String>,
}

impl BlockInstallPlan {
    pub fn finalize(&mut self) {
        self.coordinated_lock_keys.sort();
        self.coordinated_lock_keys.dedup();
        self.operations.sort_by(|a, b| a.path.cmp(&b.path));
        self.read_preconditions.sort();
        self.read_preconditions.dedup();
        self.conflicts.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then_with(|| a.code.cmp(&b.code))
                .then_with(|| a.message.cmp(&b.message))
        });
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

fn push_len_prefixed(out: &mut String, value: &str) {
    out.push_str(&value.len().to_string());
    out.push(':');
    out.push_str(value);
    out.push('\n');
}

/// Produces a deterministic length-prefixed canonical representation of a finalized
/// [`BlockInstallPlan`] for computing `plan_sha256` approval bindings.
pub fn canonical_plan_payload(plan: &BlockInstallPlan) -> String {
    let mut out = String::from("hachi.blocks.plan/v1\n");
    push_len_prefixed(&mut out, &plan.target);
    push_len_prefixed(&mut out, &plan.workspace_root);
    push_len_prefixed(&mut out, &plan.requested_block);
    push_len_prefixed(&mut out, &plan.catalog_snapshot);

    out.push_str(&format!(
        "coordinated:{}\n",
        plan.coordinated_lock_keys.len()
    ));
    for key in &plan.coordinated_lock_keys {
        push_len_prefixed(&mut out, key);
    }

    out.push_str(&format!("packages:{}\n", plan.resolved_packages.len()));
    for pkg in &plan.resolved_packages {
        push_len_prefixed(&mut out, &pkg.target);
        push_len_prefixed(&mut out, &pkg.workspace_root);
        push_len_prefixed(&mut out, &pkg.block_id);
        push_len_prefixed(&mut out, &pkg.version);
        push_len_prefixed(&mut out, &pkg.mode);
        push_len_prefixed(&mut out, &pkg.slot);
        push_len_prefixed(&mut out, if pkg.used_kernel_port { "1" } else { "0" });
        push_len_prefixed(&mut out, &pkg.repo);
        push_len_prefixed(&mut out, &pkg.rev);
        push_len_prefixed(&mut out, &pkg.distribution_tree_sha256);
        push_len_prefixed(&mut out, pkg.package_name.as_deref().unwrap_or(""));
        out.push_str(&format!("features:{}\n", pkg.features.len()));
        for feat in &pkg.features {
            push_len_prefixed(&mut out, feat);
        }
    }

    out.push_str(&format!("operations:{}\n", plan.operations.len()));
    for op in &plan.operations {
        push_len_prefixed(&mut out, &op.path);
        push_len_prefixed(&mut out, op.action.as_str());
        push_len_prefixed(&mut out, &op.owner_target);
        push_len_prefixed(&mut out, op.pre_sha256.as_deref().unwrap_or("<none>"));
        push_len_prefixed(&mut out, op.base_sha256.as_deref().unwrap_or("<none>"));
        push_len_prefixed(&mut out, &op.post_sha256);
    }

    out.push_str(&format!(
        "read_preconditions:{}\n",
        plan.read_preconditions.len()
    ));
    for pre in &plan.read_preconditions {
        push_len_prefixed(&mut out, &pre.path);
        match &pre.kind {
            ReadPreconditionKind::ExactSha256(sha) => {
                push_len_prefixed(&mut out, "exact_sha256");
                push_len_prefixed(&mut out, sha);
            }
            ReadPreconditionKind::ExistsRegularFile => {
                push_len_prefixed(&mut out, "exists_regular_file");
                push_len_prefixed(&mut out, "<none>");
            }
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_plan_payload_is_deterministic_and_sensitive_to_scope_changes() {
        let make_plan = |coords: Vec<String>, op_sha: &str, read_pre: Vec<ReadPrecondition>| {
            let mut plan = BlockInstallPlan {
                target: "rust-sdk".into(),
                workspace_root: "sdk".into(),
                requested_block: "rust-clock".into(),
                catalog_snapshot: "snap123".into(),
                coordinated_lock_keys: coords,
                plan_sha256: String::new(),
                resolved_packages: vec![ResolvedPackagePin {
                    target: "rust-sdk".into(),
                    workspace_root: "sdk".into(),
                    block_id: "rust-clock".into(),
                    version: "0.1.1".into(),
                    mode: "copy".into(),
                    slot: "clock".into(),
                    used_kernel_port: false,
                    repo: "https://example.com/clock.git".into(),
                    rev: "1111111111111111111111111111111111111111".into(),
                    distribution_tree_sha256: "tree".into(),
                    package_name: None,
                    features: vec![],
                }],
                summary: PlanSummary::default(),
                operations: vec![PlannedOp {
                    path: "sdk/Cargo.toml".into(),
                    action: PlanAction::Update,
                    owner_target: "rust-sdk".into(),
                    pre_sha256: Some("pre".into()),
                    base_sha256: Some("pre".into()),
                    post_sha256: op_sha.into(),
                    content: "x".into(),
                    diff: String::new(),
                    provenance: BTreeSet::new(),
                }],
                read_preconditions: read_pre,
                conflicts: vec![],
                warnings: vec![],
            };
            plan.finalize();
            plan
        };

        let a = make_plan(
            vec![
                "rust-runtime::rust-clock".into(),
                "rust-backend::rust-clock".into(),
            ],
            "post-a",
            vec![],
        );
        let b = make_plan(
            vec![
                "rust-backend::rust-clock".into(),
                "rust-runtime::rust-clock".into(),
                "rust-runtime::rust-clock".into(),
            ],
            "post-a",
            vec![],
        );
        assert_eq!(a.coordinated_lock_keys, b.coordinated_lock_keys);
        assert_eq!(canonical_plan_payload(&a), canonical_plan_payload(&b));

        let widened = make_plan(
            vec![
                "rust-backend::rust-clock".into(),
                "rust-runtime::rust-clock".into(),
                "rust-sdk::rust-observability".into(),
            ],
            "post-a",
            vec![],
        );
        assert_ne!(canonical_plan_payload(&a), canonical_plan_payload(&widened));

        let drifted = make_plan(
            vec![
                "rust-backend::rust-clock".into(),
                "rust-runtime::rust-clock".into(),
            ],
            "post-b",
            vec![],
        );
        assert_ne!(canonical_plan_payload(&a), canonical_plan_payload(&drifted));

        let with_pre = make_plan(
            vec![
                "rust-backend::rust-clock".into(),
                "rust-runtime::rust-clock".into(),
            ],
            "post-a",
            vec![
                ReadPrecondition {
                    path: "runtime/Cargo.toml".into(),
                    kind: ReadPreconditionKind::ExactSha256("a".repeat(64)),
                },
                ReadPrecondition {
                    path: "runtime/crates/shared/clock/domain/src/lib.rs".into(),
                    kind: ReadPreconditionKind::ExistsRegularFile,
                },
            ],
        );
        let with_pre_reordered = make_plan(
            vec![
                "rust-backend::rust-clock".into(),
                "rust-runtime::rust-clock".into(),
            ],
            "post-a",
            vec![
                ReadPrecondition {
                    path: "runtime/crates/shared/clock/domain/src/lib.rs".into(),
                    kind: ReadPreconditionKind::ExistsRegularFile,
                },
                ReadPrecondition {
                    path: "runtime/Cargo.toml".into(),
                    kind: ReadPreconditionKind::ExactSha256("a".repeat(64)),
                },
            ],
        );
        assert_ne!(
            canonical_plan_payload(&a),
            canonical_plan_payload(&with_pre)
        );
        assert_eq!(
            canonical_plan_payload(&with_pre),
            canonical_plan_payload(&with_pre_reordered)
        );

        let with_pre_tampered = make_plan(
            vec![
                "rust-backend::rust-clock".into(),
                "rust-runtime::rust-clock".into(),
            ],
            "post-a",
            vec![
                ReadPrecondition {
                    path: "runtime/Cargo.toml".into(),
                    kind: ReadPreconditionKind::ExactSha256("b".repeat(64)),
                },
                ReadPrecondition {
                    path: "runtime/crates/shared/clock/domain/src/lib.rs".into(),
                    kind: ReadPreconditionKind::ExistsRegularFile,
                },
            ],
        );
        assert_ne!(
            canonical_plan_payload(&with_pre),
            canonical_plan_payload(&with_pre_tampered)
        );
    }
}
