//! Validate against a held repository before publishing any edits. Keep the
//! original inode of a deletion until commit so rollback preserves its ACL.
use super::*;
use crate::pin::{self, Publication};
use std::io::Read;
use std::sync::atomic::AtomicBool;

struct Edit<'a> {
    path: String,
    action: &'a str,
    content: &'a [u8],
    original: Option<Vec<u8>>,
}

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

fn prepare<'a>(root: &Dir, operations: &'a [Value], idempotent: bool) -> Result<Vec<Edit<'a>>> {
    let mut paths = BTreeSet::new();
    // Preimages survive until rollback or commit. Bound retained memory independently
    // of both the per-file input limit and the much smaller response.
    let mut remaining = 64usize * 1024 * 1024;
    let mut edits = Vec::new();
    for op in operations {
        check_cancelled()?;
        let raw = op["path"].as_str().ok_or_else(|| invalid("missing path"))?;
        let path = path(raw)?;
        if raw != path
            || path
                .split('/')
                .any(|p| p.ends_with(['.', ' ']) || p.len() > 255)
            || !paths.insert(crate::casefold::name_key(&path))
        {
            return Err(invalid("noncanonical or duplicate operation path"));
        }
        let parts = path_components(&path);
        let (name, parents) = parts.split_last().unwrap();
        let mut dir = Some(root.try_clone()?);
        for part in parents {
            let Some(parent) = dir else { break };
            dir = match parent.kind(part)? {
                None => None,
                Some(EntryKind::Dir) => Some(
                    parent
                        .open_dir(part)?
                        .ok_or_else(|| invalid("parent changed"))?,
                ),
                _ => return Err(invalid("expected a directory without symlinks")),
            };
        }
        let original = dir.as_ref().map(|d| read(d, name)).transpose()?.flatten();
        let before = original.as_deref();

        let action = op["action"]
            .as_str()
            .ok_or_else(|| invalid("missing action"))?;
        let content = match (action, op.get("content")) {
            ("create" | "update" | "noop", Some(Value::String(s)))
                if !s.contains('\0') && s.len() as u64 <= MAX_QUERY_FILE_BYTES =>
            {
                s.as_bytes()
            }
            ("noop" | "delete", None) => &[][..],
            _ => return Err(invalid("invalid action or content")),
        };
        if let Some(post) = op.get("post_sha256") {
            let image = if action == "noop" && op.get("content").is_none() {
                before.ok_or_else(|| invalid(&format!("missing file {path}")))?
            } else {
                content
            };
            if post != &format!("{:x}", Sha256::digest(image)) {
                return Err(invalid(&format!("post_sha256 mismatch for {path}")));
            }
        }
        if idempotent
            && (action == "update" && before == Some(content)
                || action == "delete" && before.is_none())
        {
            edits.push(Edit {
                path,
                action: "noop",
                original: None,
                content,
            });
            continue;
        }
        let digest = before.map(|bytes| format!("{:x}", Sha256::digest(bytes)));
        for key in ["expected_sha256", "base_sha256", "pre_sha256"] {
            if let Some(expected) = op.get(key) {
                if expected.is_null() && action == "create" && key != "expected_sha256" {
                    continue;
                }
                if digest.is_none() || expected.as_str() != digest.as_deref() {
                    return Err(invalid(&format!("{key} mismatch for {path}")));
                }
            }
        }
        let action = match (action, before) {
            ("create" | "update", Some(bytes)) if bytes == content => "noop",
            ("create", Some(_)) => return Err(invalid(&format!("create would overwrite {path}"))),
            ("update" | "delete", None) => return Err(invalid(&format!("missing file {path}"))),
            ("noop", _) if op.get("content").is_some() && before != Some(content) => {
                return Err(invalid(&format!("noop content mismatch for {path}")));
            }
            _ => action,
        };
        let original = original.filter(|_| action != "noop");
        remaining = remaining
            .checked_sub(original.as_ref().map_or(0, Vec::len))
            .ok_or_else(|| invalid("rollback data exceeds 64 MiB, split the plan"))?;
        edits.push(Edit {
            path,
            action,
            original,
            content,
        });
    }
    for path in &paths {
        if path
            .match_indices('/')
            .any(|(i, _)| paths.contains(&path[..i]))
        {
            return Err(invalid("operation path is another operation's parent"));
        }
    }
    Ok(edits)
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
        let (identity, deleted) = if edit.action == "delete" {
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

fn failure(code: &str, message: &str, rollback: &str) -> Value {
    json!({"status":"error","code":code,"message":message,"rollback":rollback})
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
    args: &Args,
    _input_closed: &AtomicBool,
) -> Result<Value> {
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
    let idempotent = plan["idempotent"] == true || plan["replayable"] == true;
    let prepared = prepare(&root, ops, idempotent);
    if matches!(prepared, Err(HachiError::Cancelled)) {
        return Err(HachiError::Cancelled);
    }
    // A contract repair changes its own snapshot. Only bypass the embedded
    // snapshot for a fully verified replay that cannot publish any edits.
    let replay = idempotent
        && !ops.is_empty()
        && prepared
            .as_ref()
            .is_ok_and(|edits| edits.iter().all(|e| e.action == "noop"));
    for (key, expected, live) in [
        ("snapshot_id", "expected_snapshot_id", &graph.snapshot_id),
        (
            "contract_fingerprint",
            "expected_contract_fingerprint",
            &graph.contract_fingerprint,
        ),
    ] {
        if !replay && plan.get(key).is_some_and(|v| v != live)
            || [plan.get(expected), args.get(expected)]
                .into_iter()
                .flatten()
                .any(|v| v != live)
        {
            return Ok(failure(
                "STALE_PLAN",
                &format!("{key} changed"),
                "not_needed",
            ));
        }
    }
    let edits = match prepared {
        Ok(edits) => edits,
        Err(e) => return Ok(failure("PRECONDITION_FAILED", &e.to_string(), "not_needed")),
    };
    let mut summary = json!({"create":0,"update":0,"noop":0,"delete":0});
    for edit in &edits {
        summary[edit.action] = json!(summary[edit.action].as_u64().unwrap() + 1);
    }
    let mut warnings = Vec::new();
    if approved {
        let mut transaction = Transaction::default();
        for edit in edits.iter().filter(|e| e.action != "noop") {
            if let Err(e) = transaction.publish(&root, edit) {
                let rollback = if transaction.rollback(&root) {
                    "succeeded"
                } else {
                    "failed"
                };
                return Ok(failure("APPLY_FAILED", &e.to_string(), rollback));
            }
        }
        for file in transaction.files {
            if let Some(backup) = &file.deleted
                && file
                    .reopen(&root)
                    .and_then(|(dir, _)| dir.remove_file(backup))
                    .is_err()
            {
                warnings.push(format!(
                    "Could not remove backup {backup} for {}",
                    file.edit.path
                ));
            }
        }
    }
    Ok(
        json!({"status": if approved {"applied"} else {"dry_run"}, "dry_run":!approved,
        "snapshot_id":graph.snapshot_id,"contract_fingerprint":graph.contract_fingerprint,
        "summary":summary,"warnings":warnings}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
                .all(|e| e.action == "noop" && e.original.is_none())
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
