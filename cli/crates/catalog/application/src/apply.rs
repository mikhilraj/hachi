//! Check a complete plan against a single held repository. The writer guard
//! stays with the adapter for the full preflight, publication and rollback.
use catalog_domain::{
    changes::{Action, Edit, Operation, Revision},
    paths::path,
};
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::BTreeSet;

pub trait Repository {
    fn check_cancelled(&self) -> Result<()>;
    fn name_key(&self, path: &str) -> String;
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>>;
    fn digest(&self, bytes: &[u8]) -> String;
}

/// Publication owns the rollback journal, including temporary names and the
/// identities of directories and files created by this transaction.
pub trait Journal<'a> {
    fn publish(&mut self, edit: &'a Edit<'a>) -> Result<()>;
    fn rollback(self) -> bool;
    fn commit(self) -> Vec<String>;
}

pub fn prepare<'a>(
    repo: &impl Repository,
    operations: impl IntoIterator<Item = Operation<'a>>,
    replayable: bool,
) -> Result<Vec<Edit<'a>>> {
    let mut paths = BTreeSet::new();
    let mut remaining = 64usize * 1024 * 1024;
    let mut edits = Vec::new();
    for op in operations {
        repo.check_cancelled()?;
        let raw = op
            .raw_path
            .ok_or_else(|| HachiError::InvalidArgument("missing path".into()))?;
        let path = path(raw)?;
        if raw != path
            || path
                .split('/')
                .any(|p| p.ends_with(['.', ' ']) || p.len() > 255)
            || !paths.insert(repo.name_key(&path))
        {
            return Err(HachiError::InvalidArgument(
                "noncanonical or duplicate operation path".into(),
            ));
        }
        let original = repo.read(&path)?;
        let edit = op.checked(path, original, replayable, |bytes| repo.digest(bytes))?;
        remaining = remaining
            .checked_sub(edit.original.as_ref().map_or(0, Vec::len))
            .ok_or_else(|| {
                HachiError::InvalidArgument("rollback data exceeds 64 MiB, split the plan".into())
            })?;
        edits.push(edit);
    }
    for path in &paths {
        if path
            .match_indices('/')
            .any(|(i, _)| paths.contains(&path[..i]))
        {
            return Err(HachiError::InvalidArgument(
                "operation path is another operation's parent".into(),
            ));
        }
    }
    Ok(edits)
}

pub struct Request<'a> {
    pub approved: bool,
    pub replayable: bool,
    pub snapshot: Revision<'a>,
    pub contract: Revision<'a>,
}
pub struct Prepared<'a> {
    edits: Vec<Edit<'a>>,
    approved: bool,
}

#[derive(Debug, PartialEq)]
pub enum Rejection {
    Stale(&'static str),
    Precondition(String),
    Publication { message: String, restored: bool },
}

pub fn preflight<'a>(
    repo: &impl Repository,
    request: Request<'_>,
    operations: impl IntoIterator<Item = Operation<'a>>,
    snapshot: &str,
    contract: &str,
) -> Result<std::result::Result<Prepared<'a>, Rejection>> {
    let prepared = prepare(repo, operations, request.replayable);
    if matches!(prepared, Err(HachiError::Cancelled)) {
        return Err(HachiError::Cancelled);
    }
    let replay = request.replayable
        && prepared
            .as_ref()
            .is_ok_and(|edits| !edits.is_empty() && edits.iter().all(|e| e.action == Action::Noop));
    for (key, revision, current) in [
        ("snapshot_id", request.snapshot, snapshot),
        ("contract_fingerprint", request.contract, contract),
    ] {
        if !revision.accepts(current, replay) {
            return Ok(Err(Rejection::Stale(key)));
        }
    }
    Ok(prepared
        .map(|edits| Prepared {
            edits,
            approved: request.approved,
        })
        .map_err(|e| Rejection::Precondition(e.to_string())))
}

#[derive(Default, Debug)]
pub struct Outcome {
    pub applied: bool,
    pub create: usize,
    pub update: usize,
    pub delete: usize,
    pub noop: usize,
    pub warnings: Vec<String>,
}

/// An outcome is tied to the snapshot checked under the writer lease.
pub struct Report {
    pub snapshot_id: String,
    pub contract_fingerprint: String,
    pub result: std::result::Result<Outcome, Rejection>,
}

impl Prepared<'_> {
    pub fn execute<'a>(
        &'a self,
        mut journal: impl Journal<'a>,
    ) -> std::result::Result<Outcome, Rejection> {
        let mut summary = Outcome {
            applied: self.approved,
            ..Outcome::default()
        };
        for edit in &self.edits {
            match edit.action {
                Action::Create => summary.create += 1,
                Action::Update => summary.update += 1,
                Action::Delete => summary.delete += 1,
                Action::Noop => summary.noop += 1,
            }
            if self.approved
                && edit.action != Action::Noop
                && let Err(error) = journal.publish(edit)
            {
                return Err(Rejection::Publication {
                    message: error.to_string(),
                    restored: journal.rollback(),
                });
            }
        }
        if self.approved {
            summary.warnings = journal.commit();
        }
        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalog_domain::changes::Constraint;

    struct EmptyRepo {
        cancelled: bool,
    }
    impl Repository for EmptyRepo {
        fn check_cancelled(&self) -> Result<()> {
            if self.cancelled {
                Err(HachiError::Cancelled)
            } else {
                Ok(())
            }
        }
        fn name_key(&self, path: &str) -> String {
            path.to_ascii_lowercase()
        }
        fn read(&self, _: &str) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        fn digest(&self, _: &[u8]) -> String {
            unreachable!()
        }
    }
    struct Recorder<'a>(&'a mut Vec<String>);
    impl<'a> Journal<'a> for Recorder<'_> {
        fn publish(&mut self, edit: &'a Edit<'a>) -> Result<()> {
            self.0.push(edit.path.clone());
            if self.0.len() == 2 {
                Err(HachiError::InvalidArgument("failed".into()))
            } else {
                Ok(())
            }
        }
        fn rollback(self) -> bool {
            self.0.push("rollback".into());
            true
        }
        fn commit(self) -> Vec<String> {
            self.0.push("commit".into());
            Vec::new()
        }
    }
    fn request(approved: bool) -> Request<'static> {
        Request {
            approved,
            replayable: false,
            snapshot: Revision::default(),
            contract: Revision::default(),
        }
    }
    fn operations() -> [Operation<'static>; 2] {
        ["a", "b"].map(|path| Operation {
            raw_path: Some(path),
            action: Some("create"),
            content: Constraint::Text("data"),
            ..Default::default()
        })
    }
    #[test]
    fn cancellation_precedes_stale_snapshot() {
        for cancelled in [true, false] {
            let mut req = request(true);
            req.snapshot.embedded = Constraint::Text("outdated");
            let result = preflight(
                &EmptyRepo { cancelled },
                req,
                operations(),
                "live",
                "contract",
            );
            if cancelled {
                assert!(matches!(result, Err(HachiError::Cancelled)));
            } else {
                assert!(matches!(result, Ok(Err(Rejection::Stale("snapshot_id")))));
            }
        }
    }
    #[test]
    fn unapproved_plan_counts_edits_without_publishing() {
        let mut events = Vec::new();
        let plan = preflight(
            &EmptyRepo { cancelled: false },
            request(false),
            operations(),
            "live",
            "contract",
        )
        .unwrap()
        .unwrap();
        let result = plan.execute(Recorder(&mut events)).unwrap();
        assert!(!result.applied);
        assert_eq!(result.create, 2);
        assert!(events.is_empty());
    }
    #[test]
    fn publication_failure_rolls_back_the_journal() {
        let mut events = Vec::new();
        let plan = preflight(
            &EmptyRepo { cancelled: false },
            request(true),
            operations(),
            "live",
            "contract",
        )
        .unwrap()
        .unwrap();
        let result = plan.execute(Recorder(&mut events));
        assert!(matches!(
            result,
            Err(Rejection::Publication { restored: true, .. })
        ));
        assert_eq!(events, ["a", "b", "rollback"]);
    }
}
