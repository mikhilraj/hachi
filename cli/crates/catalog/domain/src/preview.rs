//! Typed preview with deterministic ordering and bounded optional hunks.
use crate::{
    budget::{MAX_QUERY_FILE_BYTES, MAX_QUERY_RESPONSE_BYTES, ResponseBudget},
    changes::Action,
    paths::path,
};
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::BTreeSet;
fn invalid(message: &str) -> HachiError {
    HachiError::InvalidArgument(message.into())
}

pub enum Scope {
    Repository,
    Selection {
        kind: &'static str,
        target: Option<String>,
        feature: Option<String>,
        contract: Option<String>,
    },
    Scaffold {
        kind: String,
        target: String,
        name: String,
        feature: Option<String>,
    },
    Artifact {
        target: Option<String>,
        path: Option<String>,
    },
}
pub struct Question {
    pub kind: String,
    pub source: String,
    pub prompt: String,
}
pub struct Warning {
    pub code: String,
    pub source: String,
    pub message: String,
}
pub struct PlannedFileOp {
    pub path: String,
    pub action: Action,
    pub owner_target: String,
    pub pre_sha256: Option<String>,
    pub base_sha256: Option<String>,
    pub post_sha256: String,
    pub content: Option<String>,
    pub diff: Option<String>,
    pub provenance: BTreeSet<String>,
}

#[derive(Default)]
pub struct Summary {
    pub create: usize,
    pub update: usize,
    pub noop: usize,
    pub warnings: usize,
    pub unresolved_questions: usize,
}

pub struct ChangePlan {
    pub snapshot_id: String,
    pub contract_fingerprint: String,
    pub scope: Scope,
    pub summary: Summary,
    pub operations: Vec<PlannedFileOp>,
    pub next_questions: Vec<Question>,
    pub warnings: Vec<Warning>,
    diff_bytes: usize,
}

impl ChangePlan {
    pub fn new(snapshot_id: String, contract_fingerprint: String, scope: Scope) -> Self {
        Self {
            snapshot_id,
            contract_fingerprint,
            scope,
            summary: Summary::default(),
            operations: vec![],
            next_questions: vec![],
            warnings: vec![],
            diff_bytes: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn propose(
        &mut self,
        budget: &mut ResponseBudget,
        hash: impl Fn(&str) -> String,
        raw: &str,
        target: &str,
        old: Option<&str>,
        content: String,
        sources: impl IntoIterator<Item = String>,
        omit_noop_content: bool,
    ) -> Result<()> {
        let path = path(raw)?;
        if content.len() as u64 > MAX_QUERY_FILE_BYTES || content.contains('\0') {
            return Err(invalid("invalid or oversized proposed file"));
        }
        budget.charge(content.len() + path.len())?;
        let action = Action::proposal(old, &content);
        // Optional hunks must never consume space needed for later edits.
        let diff = diff(&path, old, &content);
        let diff = if self.diff_bytes + diff.len() <= MAX_QUERY_RESPONSE_BYTES as usize / 2 {
            self.diff_bytes += diff.len();
            Some(diff)
        } else {
            None
        };
        let base_sha256 = old.map(&hash);
        let post_sha256 = hash(&content);
        let content = (!(omit_noop_content && action == Action::Noop)).then_some(content);
        self.operations.push(PlannedFileOp {
            path,
            action,
            owner_target: target.into(),
            pre_sha256: base_sha256.clone(),
            base_sha256,
            post_sha256,
            content,
            diff,
            provenance: sources.into_iter().collect(),
        });
        Ok(())
    }

    pub fn question(&mut self, kind: &str, source: &str, prompt: &str) {
        self.next_questions.push(Question {
            kind: kind.into(),
            source: source.into(),
            prompt: prompt.into(),
        });
    }

    pub fn warn(&mut self, code: &str, source: &str, message: &str) {
        self.warnings.push(Warning {
            code: code.into(),
            source: source.into(),
            message: message.into(),
        });
    }

    pub fn issue(&mut self, code: &str, path: &str, message: &str) {
        self.warn(code, path, message);
        self.question(code, path, message);
    }

    pub fn finish(&mut self, name_key: impl Fn(&str) -> String) -> Result<()> {
        self.summary = Summary::default();
        self.operations.sort_by(|a, b| a.path.cmp(&b.path));
        let mut seen = BTreeSet::new();
        for op in &self.operations {
            if !seen.insert(name_key(&op.path)) {
                return Err(invalid("multiple operations for the same path"));
            }
            match op.action {
                Action::Create => self.summary.create += 1,
                Action::Update => self.summary.update += 1,
                _ => self.summary.noop += 1,
            }
        }
        self.summary.warnings = self.warnings.len();
        self.summary.unresolved_questions = self.next_questions.len();
        Ok(())
    }
}

// A single contiguous hunk, trimming the common prefix and suffix except
// for three context lines. Linear even for large entirely different files.
pub fn diff(path: &str, old: Option<&str>, new: &str) -> String {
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
