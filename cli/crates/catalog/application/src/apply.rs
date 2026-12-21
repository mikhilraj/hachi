//! Check a complete plan against a single held repository. The writer guard
//! stays with the adapter for the full preflight, publication and rollback.
use catalog_domain::{
    changes::{
        Action, Constraint, Edit, Operation, ReadPrecondition, ReadPreconditionKind, Revision,
    },
    paths::path,
};
use shared_kernel_domain::error::{HachiError, Result};
use std::collections::BTreeSet;

pub trait Repository {
    fn check_cancelled(&self) -> Result<()>;
    fn name_key(&self, path: &str) -> String;
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>>;
    fn exists_regular_file(&self, path: &str) -> Result<bool>;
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

pub fn verify_read_preconditions<'a>(
    repo: &impl Repository,
    preconditions: impl IntoIterator<Item = ReadPrecondition<'a>>,
) -> Result<()> {
    let mut seen_paths = BTreeSet::new();
    for pre in preconditions {
        repo.check_cancelled()?;
        let raw = pre
            .raw_path
            .ok_or_else(|| HachiError::InvalidArgument("missing read_precondition path".into()))?;
        let canonical = path(raw)?;
        if raw != canonical
            || canonical
                .split('/')
                .any(|p| p.ends_with(['.', ' ']) || p.len() > 255)
            || !seen_paths.insert(repo.name_key(&canonical))
        {
            return Err(HachiError::InvalidArgument(
                "noncanonical or duplicate read_precondition path".into(),
            ));
        }
        match pre.kind {
            ReadPreconditionKind::ExactSha256(expected) => {
                let Constraint::Text(expected_sha) = expected else {
                    return Err(HachiError::InvalidArgument(format!(
                        "invalid exact_sha256 read_precondition for {canonical}"
                    )));
                };
                if expected_sha.len() != 64
                    || !expected_sha
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return Err(HachiError::InvalidArgument(format!(
                        "invalid exact_sha256 digest for {canonical}"
                    )));
                }
                let bytes = repo.read(&canonical)?.ok_or_else(|| {
                    HachiError::InvalidArgument(format!(
                        "read_precondition failed: missing file {canonical}"
                    ))
                })?;
                let actual = repo.digest(&bytes);
                if actual != expected_sha {
                    return Err(HachiError::InvalidArgument(format!(
                        "read_precondition sha256 mismatch for {canonical}"
                    )));
                }
            }
            ReadPreconditionKind::ExistsRegularFile => {
                if !repo.exists_regular_file(&canonical)? {
                    return Err(HachiError::InvalidArgument(format!(
                        "read_precondition failed: missing regular file {canonical}"
                    )));
                }
            }
            ReadPreconditionKind::Invalid => {
                return Err(HachiError::InvalidArgument(format!(
                    "invalid read_precondition kind for {canonical}"
                )));
            }
        }
    }
    Ok(())
}

pub struct Request<'a> {
    pub approved: bool,
    pub replayable: bool,
    pub snapshot: Revision<'a>,
    pub contract: Revision<'a>,
    pub plan_integrity_error: Option<String>,
    /// True strictly when the submitted plan passed complete sealed blocks-plan verification
    /// (`hachi.blocks.plan/v1` `plan_sha256`, empty conflicts, and blocks plan metadata).
    /// Any operation targeting `.hachi/blocks.lock.toml` MUST have `blocks_plan_verified == true`.
    pub blocks_plan_verified: bool,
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
    read_preconditions: impl IntoIterator<Item = ReadPrecondition<'a>>,
    snapshot: &str,
    contract: &str,
) -> Result<std::result::Result<Prepared<'a>, Rejection>> {
    repo.check_cancelled()?;
    if let Some(error) = request.plan_integrity_error {
        return Ok(Err(Rejection::Precondition(error)));
    }
    let prepared = prepare(repo, operations, request.replayable);
    if matches!(prepared, Err(HachiError::Cancelled)) {
        return Err(HachiError::Cancelled);
    }
    if !request.blocks_plan_verified
        && let Ok(edits) = &prepared
        && edits
            .iter()
            .any(|edit| repo.name_key(&edit.path) == ".hachi/blocks.lock.toml")
    {
        return Ok(Err(Rejection::Precondition(
            "operations targeting '.hachi/blocks.lock.toml' require a complete sealed blocks change plan verified by plan_sha256"
                .into(),
        )));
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
    let read_check = verify_read_preconditions(repo, read_preconditions);
    if matches!(read_check, Err(HachiError::Cancelled)) {
        return Err(HachiError::Cancelled);
    }
    if let Err(error) = read_check {
        return Ok(Err(Rejection::Precondition(error.to_string())));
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
        fn exists_regular_file(&self, _: &str) -> Result<bool> {
            Ok(false)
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
            plan_integrity_error: None,
            blocks_plan_verified: false,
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
                [],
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
            [],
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
            [],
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
    #[test]
    fn read_preconditions_and_plan_integrity_reject_before_publication() {
        let mut req = request(true);
        req.plan_integrity_error = Some("plan_sha256 mismatch".into());
        let err = preflight(
            &EmptyRepo { cancelled: false },
            req,
            operations(),
            [],
            "live",
            "contract",
        )
        .unwrap();
        assert!(matches!(err, Err(Rejection::Precondition(msg)) if msg.contains("plan_sha256")));

        let missing_exists = preflight(
            &EmptyRepo { cancelled: false },
            request(true),
            operations(),
            [ReadPrecondition {
                raw_path: Some("runtime/crates/shared/clock/domain/src/lib.rs"),
                kind: ReadPreconditionKind::ExistsRegularFile,
            }],
            "live",
            "contract",
        )
        .unwrap();
        assert!(
            matches!(missing_exists, Err(Rejection::Precondition(msg)) if msg.contains("missing regular file"))
        );

        let sha = "a".repeat(64);
        let missing_exact = preflight(
            &EmptyRepo { cancelled: false },
            request(true),
            operations(),
            [ReadPrecondition {
                raw_path: Some("runtime/Cargo.toml"),
                kind: ReadPreconditionKind::ExactSha256(Constraint::Text(&sha)),
            }],
            "live",
            "contract",
        )
        .unwrap();
        assert!(
            matches!(missing_exact, Err(Rejection::Precondition(msg)) if msg.contains("missing file"))
        );
    }

    #[test]
    fn managed_lock_operations_require_verified_sealed_blocks_plan() {
        for raw_path in [".hachi/blocks.lock.toml", ".HACHI/blocks.lock.toml"] {
            let op = [Operation {
                raw_path: Some(raw_path),
                action: Some("create"),
                content: Constraint::Text("schema_version = 1\n"),
                ..Default::default()
            }];
            let rejected = preflight(
                &EmptyRepo { cancelled: false },
                request(true),
                op,
                [],
                "live",
                "contract",
            )
            .unwrap();
            assert!(
                matches!(rejected, Err(Rejection::Precondition(ref msg)) if msg.contains("blocks.lock.toml")),
                "unverified write to '{raw_path}' must fail closed: {:?}",
                rejected.err()
            );
        }

        let mut verified = request(true);
        verified.blocks_plan_verified = true;
        let op = [Operation {
            raw_path: Some(".hachi/blocks.lock.toml"),
            action: Some("create"),
            content: Constraint::Text("schema_version = 1\n"),
            ..Default::default()
        }];
        assert!(
            preflight(
                &EmptyRepo { cancelled: false },
                verified,
                op,
                [],
                "live",
                "contract",
            )
            .unwrap()
            .is_ok()
        );
    }

    #[test]
    fn replay_still_enforces_read_preconditions_when_all_writes_are_noops() {
        struct ReplayRepo {
            lock_bytes: Vec<u8>,
            retained_cargo: Vec<u8>,
        }
        impl Repository for ReplayRepo {
            fn check_cancelled(&self) -> Result<()> {
                Ok(())
            }
            fn name_key(&self, path: &str) -> String {
                path.to_ascii_lowercase()
            }
            fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
                Ok(match path {
                    ".hachi/blocks.lock.toml" => Some(self.lock_bytes.clone()),
                    "runtime/Cargo.toml" => Some(self.retained_cargo.clone()),
                    _ => None,
                })
            }
            fn exists_regular_file(&self, path: &str) -> Result<bool> {
                Ok(path == "runtime/src/lib.rs")
            }
            fn digest(&self, bytes: &[u8]) -> String {
                let h = bytes
                    .iter()
                    .fold(0u128, |a, &b| a.wrapping_mul(131).wrapping_add(b as u128));
                format!("{h:064x}")
            }
        }

        let repo = ReplayRepo {
            lock_bytes: b"schema_version = 1\n".to_vec(),
            retained_cargo: b"[workspace]\nmembers = []\n".to_vec(),
        };
        let lock_post = repo.digest(&repo.lock_bytes);
        let good_cargo = repo.digest(&repo.retained_cargo);
        let bad_cargo = "0".repeat(64);
        let make_req = || Request {
            approved: true,
            replayable: true,
            snapshot: Revision::default(),
            contract: Revision::default(),
            plan_integrity_error: None,
            blocks_plan_verified: true,
        };
        let make_ops = || {
            [Operation {
                raw_path: Some(".hachi/blocks.lock.toml"),
                action: Some("update"),
                content: Constraint::Text("schema_version = 1\n"),
                pre: Constraint::Text("old-sha-ignored-on-replay"),
                post: Constraint::Text(&lock_post),
                ..Default::default()
            }]
        };

        assert!(
            preflight(
                &repo,
                make_req(),
                make_ops(),
                [
                    ReadPrecondition {
                        raw_path: Some("runtime/Cargo.toml"),
                        kind: ReadPreconditionKind::ExactSha256(Constraint::Text(&good_cargo)),
                    },
                    ReadPrecondition {
                        raw_path: Some("runtime/src/lib.rs"),
                        kind: ReadPreconditionKind::ExistsRegularFile,
                    },
                ],
                "live",
                "contract",
            )
            .unwrap()
            .is_ok()
        );

        let failed = preflight(
            &repo,
            make_req(),
            make_ops(),
            [ReadPrecondition {
                raw_path: Some("runtime/Cargo.toml"),
                kind: ReadPreconditionKind::ExactSha256(Constraint::Text(&bad_cargo)),
            }],
            "live",
            "contract",
        )
        .unwrap();
        assert!(
            matches!(failed, Err(Rejection::Precondition(ref msg)) if msg.contains("sha256 mismatch")),
            "replay must reject mutated ExactSha256 read precondition: {:?}",
            failed.err()
        );
    }
}
