//! Validate against a held repository before publishing any edits. Keep the
//! original inode of a deletion until commit so rollback preserves its ACL.
use super::*;
use shared_platform_infrastructure::publication::{self as pin, Publication};
use std::io::Read;
use std::sync::atomic::AtomicBool;

use catalog_application::apply::{self as application, Journal, Repository, Request};
use catalog_domain::changes::{Action, Constraint, Edit, Operation, Revision};

fn read(dir: &Dir, name: &str) -> Result<Option<Vec<u8>>> {
    match dir.kind(name)? {
        None => return Ok(None),
        Some(EntryKind::File) => (),
        _ => return Err(invalid("expected a regular file")),
    }
    let (file, _) = dir
        .open_file(name)?
        .ok_or_else(|| invalid("file changed"))?;
    let mut bytes = Vec::new();
    file.take(MAX_QUERY_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| HachiError::io(dir.path().join(name), e))?;
    if bytes.len() as u64 > MAX_QUERY_FILE_BYTES {
        return Err(invalid("file exceeds the size limit"));
    }
    Ok(Some(bytes))
}

fn constraint(value: Option<&Value>) -> Constraint<'_> {
    match value {
        None => Constraint::Missing,
        Some(Value::String(text)) => Constraint::Text(text),
        Some(Value::Null) => Constraint::Null,
        Some(_) => Constraint::Invalid,
    }
}

fn operation(op: &Value) -> Operation<'_> {
    Operation {
        raw_path: op["path"].as_str(),
        action: op["action"].as_str(),
        content: constraint(op.get("content")),
        expected: constraint(op.get("expected_sha256")),
        base: constraint(op.get("base_sha256")),
        pre: constraint(op.get("pre_sha256")),
        post: constraint(op.get("post_sha256")),
    }
}

struct Held<'a>(&'a Dir);
impl Repository for Held<'_> {
    fn check_cancelled(&self) -> Result<()> {
        check_cancelled()
    }
    fn name_key(&self, path: &str) -> String {
        shared_text_infrastructure::casefold::name_key(path)
    }
    fn digest(&self, bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let parts = path_components(path);
        let (name, parents) = parts.split_last().unwrap();
        let mut parent = self.0.try_clone()?;
        for part in parents {
            match parent.kind(part)? {
                None => return Ok(None),
                Some(EntryKind::Dir) => {
                    parent = parent
                        .open_dir(part)?
                        .ok_or_else(|| invalid("parent changed"))?
                }
                _ => return Err(invalid("expected a directory without symlinks")),
            }
        }
        read(&parent, name)
    }
}

// Hold only the repository descriptor across edits. Reopen each path
// without following links and match its recorded identity before undoing it.
fn parent<'a>(root: &Dir, path: &'a str) -> Result<(Dir, &'a str)> {
    let parts = path_components(path);
    let (name, parents) = parts.split_last().unwrap();
    let dir = root
        .walk(parents)?
        .ok_or_else(|| invalid("destination directory disappeared"))?;
    Ok((dir, name))
}

struct Published<'a> {
    edit: &'a Edit<'a>,
    identity: dir::EntryIdentity,
    deleted: Option<String>,
}

impl Published<'_> {
    fn reopen<'a>(&'a self, root: &Dir) -> Result<(Dir, &'a str)> {
        let (dir, name) = parent(root, &self.edit.path)?;
        let stored = self.deleted.as_deref().unwrap_or(name);
        if dir.file_identity(stored)? != Some(self.identity) {
            return Err(invalid("published entry was replaced"));
        }
        Ok((dir, name))
    }

    fn restore(&self, root: &Dir) -> Result<()> {
        let (dir, name) = self.reopen(root)?;
        if let Some(backup) = &self.deleted {
            return dir.rename_new(backup, &dir, name);
        }
        if read(&dir, name)?.as_deref() != Some(self.edit.content) {
            return Err(invalid("destination changed during rollback"));
        }
        if let Some(original) = &self.edit.original {
            pin::publish_in(
                &dir,
                name,
                &mut original.as_slice(),
                true,
                Publication::Normal,
            )?;
            Ok(())
        } else {
            dir.remove_file(name)
        }
    }
}

#[derive(Default)]
struct Transaction<'a> {
    files: Vec<Published<'a>>,
    dirs: Vec<(&'a str, dir::EntryIdentity)>,
}

impl<'a> Transaction<'a> {
    fn publish(&mut self, root: &Dir, edit: &'a Edit<'a>) -> Result<()> {
        check_cancelled()?;
        let parts = path_components(&edit.path);
        let (name, parents) = parts.split_last().unwrap();
        let mut dir = root.try_clone()?;
        let mut offset = 0;
        for part in parents {
            offset += part.len();
            dir = if let Some(child) = dir.open_dir(part)? {
                child
            } else {
                let child = dir.create_dir(part, false)?;
                self.dirs.push((&edit.path[..offset], child.identity()?));
                child
            };
            offset += 1;
        }
        if read(&dir, name)? != edit.original {
            return Err(invalid("destination changed during application"));
        }
        let (identity, deleted) = if edit.action == Action::Delete {
            let backup = pin::temp_name("tmp");
            let id = dir
                .file_identity(name)?
                .ok_or_else(|| invalid("file disappeared before deletion"))?;
            dir.rename_new(name, &dir, &backup)?;
            (id, Some(backup))
        } else {
            // Recheck the preimage immediately before the atomic rename.
            let mut verify = |_, _: &[&str]| {
                if read(&dir, name)? != edit.original {
                    return Err(invalid("destination changed before publication"));
                }
                Ok(())
            };
            let id = pin::publish_in(
                &dir,
                name,
                &mut &*edit.content,
                edit.original.is_some(),
                Publication::Journaled(&mut verify),
            )?;
            (id, None)
        };
        self.files.push(Published {
            identity,
            edit,
            deleted,
        });
        Ok(())
    }

    fn rollback(self, root: &Dir) -> bool {
        let mut ok = true;
        for file in self.files.into_iter().rev() {
            ok &= file.restore(root).is_ok();
        }
        for (path, id) in self.dirs.into_iter().rev() {
            ok &= parent(root, path).is_ok_and(|(dir, name)| {
                dir.open_dir(name)
                    .is_ok_and(|d| d.is_some_and(|d| d.identity().ok() == Some(id)))
                    && dir.remove_dir(name).is_ok()
            });
        }
        ok
    }
}

struct PublicationJournal<'a> {
    transaction: Transaction<'a>,
    root: &'a Dir,
}
impl<'a> Journal<'a> for PublicationJournal<'a> {
    fn publish(&mut self, edit: &'a Edit<'a>) -> Result<()> {
        self.transaction.publish(self.root, edit)
    }
    fn rollback(self) -> bool {
        self.transaction.rollback(self.root)
    }
    fn commit(self) -> Vec<String> {
        let mut warnings = Vec::new();
        for file in self.transaction.files {
            if let Some(backup) = &file.deleted
                && file
                    .reopen(self.root)
                    .and_then(|(dir, _)| dir.remove_file(backup))
                    .is_err()
            {
                warnings.push(format!(
                    "Could not remove backup {backup} for {}",
                    file.edit.path
                ));
            }
        }
        warnings
    }
}

// Serialize local writers before taking the OS lock. A local owner will
// always finish during a clean shutdown, while an external owner may not.
static WRITERS: Mutex<Vec<dir::EntryIdentity>> = Mutex::new(Vec::new());

struct Writer(dir::EntryIdentity);

impl Writer {
    fn acquire(root: &Dir) -> Result<Self> {
        let id = root.identity()?;
        loop {
            check_cancelled()?;
            let mut writers = WRITERS.lock().unwrap_or_else(|e| e.into_inner());
            if !writers.contains(&id) {
                writers.push(id);
                return Ok(Self(id));
            }
            drop(writers);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        WRITERS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|id| *id != self.0);
    }
}

pub(super) fn run(
    cache: &GraphCache,
    repo: &Path,
    args: &Map<String, Value>,
    _input_closed: &AtomicBool,
) -> Result<application::Report> {
    let plan = &args["plan"];
    if plan
        .get("schema_version")
        .is_some_and(|v| v != "hachi.change_plan/v1")
    {
        return Err(invalid("unsupported plan schema"));
    }
    let ops = plan["operations"]
        .as_array()
        .ok_or_else(|| invalid("expected plan.operations"))?;
    let approved = args.get("approve") == Some(&Value::Bool(true));
    let root = Dir::open(repo)?;
    let _writer = Writer::acquire(&root)?;
    #[cfg(unix)]
    let _lock = root.lock_exclusive_while(|| {
        check_cancelled()?;
        if _input_closed.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(HachiError::Cancelled);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        Ok(())
    })?;
    check_cancelled()?;
    let graph = cache.snapshot(repo)?;
    let revision = |key: &str, expected: &str| Revision {
        embedded: constraint(plan.get(key)),
        expected_in_plan: constraint(plan.get(expected)),
        expected_by_caller: constraint(args.get(expected)),
    };
    let request = Request {
        approved,
        replayable: plan["idempotent"] == true || plan["replayable"] == true,
        snapshot: revision("snapshot_id", "expected_snapshot_id"),
        contract: revision("contract_fingerprint", "expected_contract_fingerprint"),
    };
    let prepared = application::preflight(
        &Held(&root),
        request,
        ops.iter().map(operation),
        &graph.snapshot_id,
        &graph.contract_fingerprint,
    )?;
    let result = prepared.and_then(|batch| {
        batch.execute(PublicationJournal {
            root: &root,
            transaction: Transaction::default(),
        })
    });
    Ok(application::Report {
        snapshot_id: graph.snapshot_id.clone(),
        contract_fingerprint: graph.contract_fingerprint.clone(),
        result,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn prepare<'a>(dir: &Dir, ops: &'a [Value], replayable: bool) -> Result<Vec<Edit<'a>>> {
        application::prepare(&Held(dir), ops.iter().map(operation), replayable)
    }

    #[test]
    fn only_replayable_operations_skip_obsolete_preimages() {
        let dir = Dir::open(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let ops = [
            json!({"path":"Cargo.toml","action":"update","content":include_str!("../../Cargo.toml"),"pre_sha256":hash("old")}),
            json!({"path":"absent/file","action":"delete","expected_sha256":hash("old")}),
        ];
        for op in &ops {
            assert!(prepare(&dir, std::slice::from_ref(op), false).is_err());
        }
        let edits = prepare(&dir, &ops, true).unwrap();
        assert!(
            edits
                .iter()
                .all(|e| e.action == Action::Noop && e.original.is_none())
        );
    }

    #[test]
    fn preflight_rejects_aliases_and_hash_disagreements() {
        let dir = Dir::open(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let create = |name: &str| json!({"action":"create","path":name,"content":"x"});
        assert!(
            prepare(
                &dir,
                &[create("résumé"), create("re\u{301}sume\u{301}")],
                false
            )
            .is_err()
        );
        assert!(prepare(&dir, &[create("foo/bar"), create("FOO")], false).is_err());
        let mut edit = json!({"path":"Cargo.toml","action":"update","content":"replacement",
            "expected_sha256":hash(include_str!("../../Cargo.toml")),"base_sha256":"stale"});
        assert!(prepare(&dir, std::slice::from_ref(&edit), false).is_err());
        edit["base_sha256"] = edit["expected_sha256"].clone();
        assert!(prepare(&dir, &[edit], false).is_ok());
    }
}
