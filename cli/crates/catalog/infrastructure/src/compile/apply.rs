//! Validate against a held repository before publishing any edits. Keep the
//! original inode of a deletion until commit so rollback preserves its ACL.
use super::*;
use shared_platform_infrastructure::publication::{self as pin, Publication};
use std::io::Read;
use std::sync::atomic::AtomicBool;

use catalog_application::apply::{self as application, Journal, Repository, Request};
use catalog_domain::changes::{
    Action, Constraint, Edit, Operation, ReadPrecondition, ReadPreconditionKind, Revision,
};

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

fn read_precondition(entry: &Value) -> ReadPrecondition<'_> {
    if !entry.is_object() {
        return ReadPrecondition {
            raw_path: None,
            kind: ReadPreconditionKind::Invalid,
        };
    }
    let raw_path = entry.get("path").and_then(Value::as_str);
    let kind = match entry.get("kind").and_then(Value::as_str) {
        Some("exact_sha256") => ReadPreconditionKind::ExactSha256(constraint(entry.get("sha256"))),
        Some("exists_regular_file") => {
            if entry.get("sha256").is_some_and(|v| !v.is_null()) {
                ReadPreconditionKind::Invalid
            } else {
                ReadPreconditionKind::ExistsRegularFile
            }
        }
        _ => ReadPreconditionKind::Invalid,
    };
    ReadPrecondition { raw_path, kind }
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn push_len_prefixed(out: &mut String, value: &str) {
    out.push_str(&value.len().to_string());
    out.push(':');
    out.push_str(value);
    out.push('\n');
}

fn is_blocks_plan(plan: &Value) -> bool {
    plan.get("plan_sha256").is_some()
        || plan.get("catalog_snapshot").is_some()
        || plan.get("requested_block").is_some()
        || plan.get("resolved_packages").is_some()
        || plan.get("coordinated_lock_keys").is_some()
}

fn operation_targets_managed_lock(op: &Value) -> bool {
    let Some(raw) = op.get("path").and_then(Value::as_str) else {
        return false;
    };
    let normalized = catalog_domain::paths::relative(raw).unwrap_or_else(|_| {
        raw.replace('\\', "/")
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect::<Vec<_>>()
            .join("/")
    });
    shared_text_infrastructure::casefold::name_key(&normalized) == ".hachi/blocks.lock.toml"
}

fn verify_blocks_plan_sha256(
    plan: &Value,
    touches_managed_lock: bool,
) -> std::result::Result<(), String> {
    if plan.get("schema_version").and_then(Value::as_str) != Some("hachi.change_plan/v1") {
        return Err(
            "blocks change plan must declare schema_version = 'hachi.change_plan/v1'".into(),
        );
    }
    let expected = plan
        .get("plan_sha256")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing or invalid plan_sha256 on blocks change plan".to_string())?;
    if !is_sha256_hex(expected) {
        return Err(format!("invalid plan_sha256 digest '{expected}'"));
    }
    let conflicts = plan
        .get("conflicts")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "missing or non-array field 'conflicts' on blocks change plan".to_string()
        })?;
    if !conflicts.is_empty() {
        return Err(format!(
            "refusing to apply blocks plan containing {} unresolved conflict(s)",
            conflicts.len()
        ));
    }

    fn req_str<'a>(obj: &'a Value, key: &str, ctx: &str) -> std::result::Result<&'a str, String> {
        obj.get(key)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("missing or non-string field '{key}' in {ctx}"))
    }
    fn opt_str<'a>(
        obj: &'a Value,
        key: &str,
        ctx: &str,
    ) -> std::result::Result<Option<&'a str>, String> {
        match obj.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.as_str())),
            Some(_) => Err(format!("field '{key}' in {ctx} must be string or null")),
        }
    }

    let mut out = String::from("hachi.blocks.plan/v1\n");
    push_len_prefixed(&mut out, req_str(plan, "target", "plan")?);
    push_len_prefixed(&mut out, req_str(plan, "workspace_root", "plan")?);
    push_len_prefixed(&mut out, req_str(plan, "requested_block", "plan")?);
    push_len_prefixed(&mut out, req_str(plan, "catalog_snapshot", "plan")?);

    let coords = plan
        .get("coordinated_lock_keys")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or non-array field 'coordinated_lock_keys' in plan".to_string())?;
    out.push_str(&format!("coordinated:{}\n", coords.len()));
    for item in coords {
        let key = item
            .as_str()
            .ok_or_else(|| "non-string entry in plan.coordinated_lock_keys".to_string())?;
        push_len_prefixed(&mut out, key);
    }

    let pkgs = plan
        .get("resolved_packages")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or non-array field 'resolved_packages' in plan".to_string())?;
    if touches_managed_lock && pkgs.is_empty() {
        return Err(
            "blocks plan touching '.hachi/blocks.lock.toml' must include resolved_packages".into(),
        );
    }
    out.push_str(&format!("packages:{}\n", pkgs.len()));
    for pkg in pkgs {
        push_len_prefixed(&mut out, req_str(pkg, "target", "resolved_packages[]")?);
        push_len_prefixed(
            &mut out,
            req_str(pkg, "workspace_root", "resolved_packages[]")?,
        );
        push_len_prefixed(&mut out, req_str(pkg, "block_id", "resolved_packages[]")?);
        push_len_prefixed(&mut out, req_str(pkg, "version", "resolved_packages[]")?);
        push_len_prefixed(&mut out, req_str(pkg, "mode", "resolved_packages[]")?);
        push_len_prefixed(&mut out, req_str(pkg, "slot", "resolved_packages[]")?);
        let used_kernel = pkg
            .get("used_kernel_port")
            .and_then(Value::as_bool)
            .ok_or_else(|| {
                "missing or non-boolean field 'used_kernel_port' in resolved_packages[]".to_string()
            })?;
        push_len_prefixed(&mut out, if used_kernel { "1" } else { "0" });
        push_len_prefixed(&mut out, req_str(pkg, "repo", "resolved_packages[]")?);
        push_len_prefixed(&mut out, req_str(pkg, "rev", "resolved_packages[]")?);
        push_len_prefixed(
            &mut out,
            req_str(pkg, "distribution_tree_sha256", "resolved_packages[]")?,
        );
        push_len_prefixed(
            &mut out,
            opt_str(pkg, "package_name", "resolved_packages[]")?.unwrap_or(""),
        );
        let feats = pkg
            .get("features")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                "missing or non-array field 'features' in resolved_packages[]".to_string()
            })?;
        out.push_str(&format!("features:{}\n", feats.len()));
        for feat in feats {
            let f = feat
                .as_str()
                .ok_or_else(|| "non-string entry in resolved_packages[].features".to_string())?;
            push_len_prefixed(&mut out, f);
        }
    }

    let ops = plan
        .get("operations")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing or non-array field 'operations' in plan".to_string())?;
    out.push_str(&format!("operations:{}\n", ops.len()));
    for op in ops {
        let op_path = req_str(op, "path", "operations[]")?;
        let op_action = req_str(op, "action", "operations[]")?;
        if !matches!(op_action, "create" | "update" | "noop") {
            return Err(format!(
                "disallowed operation action '{op_action}' on '{op_path}' in blocks change plan"
            ));
        }
        push_len_prefixed(&mut out, op_path);
        push_len_prefixed(&mut out, op_action);
        push_len_prefixed(&mut out, req_str(op, "owner_target", "operations[]")?);
        push_len_prefixed(
            &mut out,
            opt_str(op, "pre_sha256", "operations[]")?.unwrap_or("<none>"),
        );
        push_len_prefixed(
            &mut out,
            opt_str(op, "base_sha256", "operations[]")?.unwrap_or("<none>"),
        );
        push_len_prefixed(&mut out, req_str(op, "post_sha256", "operations[]")?);
    }

    let read_pre_slice: &[Value] = match plan.get("read_preconditions") {
        None => &[],
        Some(Value::Array(arr)) => arr.as_slice(),
        Some(_) => return Err("plan.read_preconditions must be an array".into()),
    };
    out.push_str(&format!("read_preconditions:{}\n", read_pre_slice.len()));
    for pre in read_pre_slice {
        if !pre.is_object() {
            return Err("entry in plan.read_preconditions must be an object".into());
        }
        push_len_prefixed(&mut out, req_str(pre, "path", "read_preconditions[]")?);
        let kind = req_str(pre, "kind", "read_preconditions[]")?;
        match kind {
            "exact_sha256" => {
                let sha = req_str(pre, "sha256", "read_preconditions[]")?;
                if !is_sha256_hex(sha) {
                    return Err(format!(
                        "invalid sha256 '{sha}' in read_preconditions[] exact_sha256"
                    ));
                }
                push_len_prefixed(&mut out, "exact_sha256");
                push_len_prefixed(&mut out, sha);
            }
            "exists_regular_file" => {
                if pre.get("sha256").is_some_and(|v| !v.is_null()) {
                    return Err(
                        "read_preconditions[] exists_regular_file must not specify sha256".into(),
                    );
                }
                push_len_prefixed(&mut out, "exists_regular_file");
                push_len_prefixed(&mut out, "<none>");
            }
            other => {
                return Err(format!("invalid read_preconditions[] kind '{other}'"));
            }
        }
    }

    let computed = sha256_hex(out.as_bytes());
    if computed != expected {
        return Err(format!(
            "plan_sha256 mismatch: expected '{expected}', computed '{computed}' (saved plan integrity check failed)"
        ));
    }
    Ok(())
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
        sha256_hex(bytes)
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
    fn exists_regular_file(&self, path: &str) -> Result<bool> {
        let parts = path_components(path);
        let (name, parents) = parts.split_last().unwrap();
        let mut parent = self.0.try_clone()?;
        for part in parents {
            match parent.kind(part)? {
                None => return Ok(false),
                Some(EntryKind::Dir) => {
                    parent = parent
                        .open_dir(part)?
                        .ok_or_else(|| invalid("parent changed"))?
                }
                _ => return Err(invalid("expected a directory without symlinks")),
            }
        }
        match parent.kind(name)? {
            None => Ok(false),
            Some(EntryKind::File) => Ok(true),
            _ => Err(invalid("expected a regular file")),
        }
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
    // Refuse a symlinked or non-directory caller path before resolving the canonical consumer
    // repository root shared identically with nested `blocks` preview and `verify`.
    let _ = Dir::open(repo)?;
    let resolved_repo = resolve_consumer_root(repo)?;
    let root = Dir::open(&resolved_repo)?;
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
    let graph = cache.snapshot(&resolved_repo)?;
    let revision = |key: &str, expected: &str| Revision {
        embedded: constraint(plan.get(key)),
        expected_in_plan: constraint(plan.get(expected)),
        expected_by_caller: constraint(args.get(expected)),
    };
    let (read_pre_values, mut plan_integrity_error): (&[Value], Option<String>) =
        match plan.get("read_preconditions") {
            None => (&[], None),
            Some(Value::Array(arr)) => (arr.as_slice(), None),
            Some(_) => (&[], Some("plan.read_preconditions must be an array".into())),
        };
    let touches_managed_lock = ops.iter().any(operation_targets_managed_lock);
    let mut blocks_plan_verified = false;
    if plan_integrity_error.is_none() && (is_blocks_plan(plan) || touches_managed_lock) {
        match verify_blocks_plan_sha256(plan, touches_managed_lock) {
            Ok(()) => blocks_plan_verified = true,
            Err(err) => plan_integrity_error = Some(err),
        }
    }
    let request = Request {
        approved,
        replayable: plan["idempotent"] == true || plan["replayable"] == true,
        snapshot: revision("snapshot_id", "expected_snapshot_id"),
        contract: revision("contract_fingerprint", "expected_contract_fingerprint"),
        plan_integrity_error,
        blocks_plan_verified,
    };
    let prepared = application::preflight(
        &Held(&root),
        request,
        ops.iter().map(operation),
        read_pre_values.iter().map(read_precondition),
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

    #[test]
    fn read_preconditions_check_exact_sha_regular_file_existence_and_symlinks() {
        let dir = Dir::open(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        let cargo_hash = hash(include_str!("../../Cargo.toml"));
        let good = [
            json!({"path":"Cargo.toml","kind":"exact_sha256","sha256":cargo_hash}),
            json!({"path":"src/lib.rs","kind":"exists_regular_file"}),
        ];
        assert!(
            application::verify_read_preconditions(&Held(&dir), good.iter().map(read_precondition))
                .is_ok()
        );

        let wrong_sha =
            [json!({"path":"Cargo.toml","kind":"exact_sha256","sha256":"0".repeat(64)})];
        assert!(
            application::verify_read_preconditions(
                &Held(&dir),
                wrong_sha.iter().map(read_precondition)
            )
            .is_err()
        );

        let missing = [json!({"path":"src/does-not-exist.rs","kind":"exists_regular_file"})];
        assert!(
            application::verify_read_preconditions(
                &Held(&dir),
                missing.iter().map(read_precondition)
            )
            .is_err()
        );

        let dir_target = [json!({"path":"src","kind":"exists_regular_file"})];
        assert!(
            application::verify_read_preconditions(
                &Held(&dir),
                dir_target.iter().map(read_precondition)
            )
            .is_err()
        );
    }

    #[test]
    fn blocks_plan_sha256_detects_tampered_read_preconditions_or_missing_digest() {
        let mut payload = String::from("hachi.blocks.plan/v1\n");
        for field in ["rust-sdk", "sdk", "test-obs", "snap"] {
            push_len_prefixed(&mut payload, field);
        }
        payload.push_str("coordinated:0\npackages:0\noperations:0\nread_preconditions:1\n");
        push_len_prefixed(&mut payload, "runtime/Cargo.toml");
        push_len_prefixed(&mut payload, "exact_sha256");
        let sha_a = "a".repeat(64);
        push_len_prefixed(&mut payload, &sha_a);
        let plan_sha = sha256_hex(payload.as_bytes());

        let valid_plan = json!({
            "schema_version": "hachi.change_plan/v1",
            "target": "rust-sdk",
            "workspace_root": "sdk",
            "requested_block": "test-obs",
            "catalog_snapshot": "snap",
            "coordinated_lock_keys": [],
            "resolved_packages": [],
            "operations": [],
            "conflicts": [],
            "read_preconditions": [
                {"path": "runtime/Cargo.toml", "kind": "exact_sha256", "sha256": sha_a}
            ],
            "plan_sha256": plan_sha,
        });
        assert!(verify_blocks_plan_sha256(&valid_plan, false).is_ok());

        let mut stripped_pre = valid_plan.clone();
        stripped_pre
            .as_object_mut()
            .unwrap()
            .remove("read_preconditions");
        assert!(verify_blocks_plan_sha256(&stripped_pre, false).is_err());

        let mut mutated_sha = valid_plan.clone();
        mutated_sha["read_preconditions"][0]["sha256"] = json!("b".repeat(64));
        assert!(verify_blocks_plan_sha256(&mutated_sha, false).is_err());

        let mut missing_digest = valid_plan;
        missing_digest
            .as_object_mut()
            .unwrap()
            .remove("plan_sha256");
        assert!(is_blocks_plan(&missing_digest));
        assert!(verify_blocks_plan_sha256(&missing_digest, false).is_err());
    }

    #[test]
    fn managed_lock_path_detection_and_complete_sealed_blocks_plan_checks() {
        for path in [
            ".hachi/blocks.lock.toml",
            "./.hachi/blocks.lock.toml",
            ".hachi//blocks.lock.toml",
            ".hachi\\blocks.lock.toml",
            ".HACHI/BLOCKS.LOCK.TOML",
        ] {
            let op = json!({"path": path, "action": "update", "content": "x"});
            assert!(
                operation_targets_managed_lock(&op),
                "path '{path}' must be recognized as managed lock target"
            );
        }
        assert!(!operation_targets_managed_lock(
            &json!({"path": ".hachi/hachi.toml", "action": "update", "content": "x"})
        ));

        // Unsealed non-blocks plan targeting `.hachi/blocks.lock.toml` fails sealed verification.
        let unsealed = json!({
            "schema_version": "hachi.change_plan/v1",
            "operations": [{"path": ".hachi/blocks.lock.toml", "action": "update", "content": "x"}]
        });
        assert!(!is_blocks_plan(&unsealed));
        assert!(verify_blocks_plan_sha256(&unsealed, true).is_err());

        // Blocks plan with missing `conflicts`, non-empty `conflicts`, empty `resolved_packages`,
        // or `delete` action targeting `.hachi/blocks.lock.toml` MUST be rejected.
        let post = sha256_hex(b"schema_version = 1\n");
        let mut payload = String::from("hachi.blocks.plan/v1\n");
        for field in ["rust-sdk", "sdk", "test-obs", "snap"] {
            push_len_prefixed(&mut payload, field);
        }
        payload.push_str("coordinated:0\npackages:0\noperations:1\n");
        push_len_prefixed(&mut payload, ".hachi/blocks.lock.toml");
        push_len_prefixed(&mut payload, "update");
        push_len_prefixed(&mut payload, "_cross_target");
        push_len_prefixed(&mut payload, "<none>");
        push_len_prefixed(&mut payload, "<none>");
        push_len_prefixed(&mut payload, &post);
        payload.push_str("read_preconditions:0\n");
        let empty_pkgs_plan = json!({
            "schema_version": "hachi.change_plan/v1",
            "target": "rust-sdk",
            "workspace_root": "sdk",
            "requested_block": "test-obs",
            "catalog_snapshot": "snap",
            "coordinated_lock_keys": [],
            "resolved_packages": [],
            "conflicts": [],
            "operations": [{
                "path": ".hachi/blocks.lock.toml",
                "action": "update",
                "owner_target": "_cross_target",
                "pre_sha256": null,
                "base_sha256": null,
                "post_sha256": post,
                "content": "schema_version = 1\n",
            }],
            "plan_sha256": sha256_hex(payload.as_bytes()),
        });
        assert!(verify_blocks_plan_sha256(&empty_pkgs_plan, true).is_err());

        let mut delete_plan = empty_pkgs_plan.clone();
        delete_plan["operations"][0]["action"] = json!("delete");
        assert!(verify_blocks_plan_sha256(&delete_plan, true).is_err());

        let mut missing_conflicts = empty_pkgs_plan.clone();
        missing_conflicts
            .as_object_mut()
            .unwrap()
            .remove("conflicts");
        assert!(verify_blocks_plan_sha256(&missing_conflicts, false).is_err());
    }
}
