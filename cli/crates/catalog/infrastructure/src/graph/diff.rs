//! Git's two NUL-delimited formats disagree on the order of rename paths.
use super::*;
use serde_json::json;
use shared_platform_infrastructure::proc;
use shared_serialization_infrastructure::serde_json;
use std::io;
use std::process::Command;

const RESOLVE_HEAD: &[&str] = &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"];
const MAX_NESTED_DEPTH: usize = 8;

pub(super) fn git(repo: &Path, args: &[&str], filters: &BTreeSet<String>) -> Result<String> {
    git_with_stdout(repo, args, filters, None)
}

fn git_with_stdout(
    repo: &Path,
    args: &[&str],
    filters: &BTreeSet<String>,
    sink: Option<proc::StdoutSink<'_>>,
) -> Result<String> {
    let mut cmd = Command::new("git");
    proc::clear_git_repo_env(&mut cmd);
    cmd.current_dir(repo)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "protocol.allow=never",
            "-c",
            "submodule.recurse=false",
        ]);
    // Even status can launch a clean filter with side effects. Override
    // configured drivers only for this child, without reading their commands.
    for driver in filters {
        if driver.contains('=') {
            return Err(HachiError::Git("unsupported Git filter name".into()));
        }
        for setting in ["clean=", "process=", "required=false"] {
            cmd.arg("-c").arg(format!("{driver}.{setting}"));
        }
    }
    cmd.args(args);
    let out = proc::run_scoped_command_with_stdout(
        &mut cmd,
        proc::timeout_from_env(proc::ENV_GIT_TIMEOUT_SECS, proc::DEFAULT_TIMEOUT_SECS),
        MAX_QUERY_RESPONSE_BYTES as usize,
        sink,
        |e| HachiError::Git(e.to_string()),
    )?;
    if out.timed_out {
        return Err(HachiError::Git("diff review timed out".into()));
    }
    if out.status.code() == Some(1) && (args[0] == "config" || args == RESOLVE_HEAD) {
        return Ok(String::new()); // No matching filter names or an unborn HEAD.
    }
    if !out.status.success() {
        return Err(HachiError::Git(
            match args[0] {
                "rev-parse" if args.contains(&"--end-of-options") => {
                    "cannot resolve base_ref to a commit"
                }
                "log" => "cannot read commit history",
                "rev-parse" => "repo_dir is not a Git working tree",
                "diff" => "cannot compare base_ref with HEAD, check the ref and merge base",
                _ => "cannot read working tree status",
            }
            .into(),
        ));
    }
    if out.stdout_truncated {
        return Err(HachiError::Git(
            "change list exceeds the capture limit".into(),
        ));
    }
    String::from_utf8(out.stdout)
        .map_err(|_| HachiError::Git("change list contains non-UTF-8 paths".into()))
}

const MAX_INDEX_RECORD_BYTES: usize = 64 * 1024;
const MAX_RETAINED_INDEX_BYTES: usize = 32 * 1024 * 1024;

// Keep Git's order and stage bytes for hashing. Defer nested Git commands until
// the parent exits so they cannot stall its pipes or consume its timeout.
#[derive(Default)]
struct IndexEntries {
    record: Vec<u8>,
    retained: String,
}

impl IndexEntries {
    fn push(&mut self, chunk: &[u8], tracked: &BTreeSet<&str>) -> io::Result<()> {
        for part in chunk.split_inclusive(|&b| b == 0) {
            if self.record.len() + part.len() > MAX_INDEX_RECORD_BYTES {
                return Err(io::Error::other("index entry exceeds the size limit"));
            }
            self.record.extend_from_slice(part);
            let Some(record) = self.record.strip_suffix(&[0]) else {
                continue;
            };
            let entry = std::str::from_utf8(record)
                .map_err(|_| io::Error::other("index contains non-UTF-8 paths"))?;
            let (_, path) = entry
                .split_once('\t')
                .filter(|(_, path)| !path.is_empty())
                .ok_or_else(|| io::Error::other("malformed index entry"))?;
            if entry.starts_with("160000 ") || tracked.contains(path) {
                if self.retained.len() + self.record.len() > MAX_RETAINED_INDEX_BYTES {
                    return Err(io::Error::other(
                        "retained index entries exceed the size limit",
                    ));
                }
                self.retained.push_str(entry);
                self.retained.push('\0');
            }
            self.record.clear();
        }
        Ok(())
    }

    fn finish(self) -> Result<String> {
        if !self.record.is_empty() {
            return Err(HachiError::Git("unterminated index entry".into()));
        }
        Ok(self.retained)
    }
}

#[derive(Debug)]
struct Change<'a> {
    path: &'a str,
    status: &'a str,
    old_path: Option<&'a str>,
}

fn parse<'a>(data: &'a str, prefix: &str, branch: bool) -> Result<Vec<Change<'a>>> {
    let malformed = || HachiError::Git("malformed NUL-delimited change list".into());
    if !data.is_empty() && !data.ends_with('\0') {
        return Err(malformed());
    }
    let mut fields = data.split_terminator('\0');
    let mut changes = Vec::new();
    while let Some(record) = fields.next() {
        check_cancelled()?;
        let (status, first) = if branch {
            (record, fields.next().ok_or_else(malformed)?)
        } else {
            let (xy, rest) = record.split_at_checked(2).ok_or_else(malformed)?;
            (xy, rest.strip_prefix(' ').ok_or_else(malformed)?)
        };
        let (path, old_path) = if status.contains(['R', 'C']) {
            let second = fields.next().ok_or_else(malformed)?;
            if branch {
                (second, Some(first))
            } else {
                (first, Some(second))
            }
        } else {
            (first, None)
        };
        let path = path
            .strip_prefix(prefix)
            .filter(|s| !s.is_empty())
            .ok_or_else(malformed)?;
        let old_path = old_path.and_then(|s| s.strip_prefix(prefix));
        changes.push(Change {
            path,
            status,
            old_path,
        });
    }
    changes.sort_by_key(|c| (c.path, c.status, c.old_path));
    Ok(changes)
}

// Branch paths come from Git history, but the graph reads local configuration.
// Include staged, unstaged, untracked and ignored inputs even when the caller
// excludes untracked source files from working-tree reviews.
fn mixed_revision(
    repo: &Dir,
    mode: ResolutionMode,
    stack_prefix: Option<&str>,
    filters: &BTreeSet<String>,
) -> Result<bool> {
    let config = shared_stack_infrastructure::pin::config_dir_name(repo.path());
    let paths = ["hachi.toml", "product", "config"].map(|name| format!("{config}/{name}"));
    let mut inputs: Vec<_> = paths.iter().map(String::as_str).collect();
    // Include the configuration root so a gitlink above an application input
    // is visible before passing paths to status.
    let mut index = vec![
        "--literal-pathspecs",
        "ls-files",
        "-v",
        "--stage",
        "-z",
        "--",
        config,
    ];
    if mode != ResolutionMode::CachedPin {
        let Some(relative) = stack_prefix else {
            return Ok(true);
        };
        // The stack itself may be inside a separate checkout.
        let mut dir = repo.try_clone()?;
        for part in path_components(relative) {
            let Some(child) = dir.open_dir(part)? else {
                return Ok(true);
            };
            if child.kind(".git")?.is_some() {
                return Ok(true);
            }
            dir = child;
        }
        index.push(if relative.is_empty() { "." } else { relative });
        inputs.push(relative);
    }
    // Status can miss skip-worktree (S) and assume-unchanged (lowercase) entries.
    // Avoid entering gitlinks with their own clean filters and ignore settings.
    for entry in git(repo.path(), &index, filters)?.split_terminator('\0') {
        if let Some((tag, stage)) = entry.split_once(' ')
            && (matches!(tag.as_bytes(), [b'S' | b'a'..=b'z']) || stage.starts_with("160000 "))
            && let Some((_, path)) = stage.split_once('\t')
            && inputs.iter().any(|input| {
                Path::new(path).starts_with(input) || Path::new(input).starts_with(path)
            })
        {
            return Ok(true);
        }
    }
    let mut args = vec![
        "--literal-pathspecs",
        "status",
        "--porcelain=v1",
        "-z",
        "--no-renames",
        "-unormal",
        "--ignored=matching",
        "--ignore-submodules=none",
        "--",
    ];
    args.extend(
        inputs
            .into_iter()
            .map(|path| if path.is_empty() { "." } else { path }),
    );
    Ok(!git(repo.path(), &args, filters)?.is_empty())
}

pub fn validate_base(base: Option<&str>) -> Result<()> {
    if let Some(name) = base
        && (name.trim().is_empty()
            || name.starts_with('-')
            || name.contains(char::is_control)
            || name.contains(".."))
    {
        return Err(HachiError::InvalidArgument(
            "base_ref must be one nonblank ref without leading '-' or control characters".into(),
        ));
    }
    Ok(())
}

fn resolve_commits(repo: &Path, base: Option<&str>) -> Result<(String, String)> {
    let empty = BTreeSet::new();
    let head = git(repo, RESOLVE_HEAD, &empty)?;
    let Some(name) = base else {
        return Ok((head, String::new()));
    };
    if head.is_empty() {
        return Err(HachiError::Git("cannot compare an unborn HEAD".into()));
    }
    let base_oid = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{name}^{{commit}}"),
        ],
        &empty,
    )?;
    Ok((head, base_oid))
}

/// Only pass resolved commit IDs to log. NUL delimits even multiline bodies.
pub fn commit_log(repo: &Path, base: Option<&str>, count: u64) -> Result<String> {
    validate_base(base)?;
    let (head, base_oid) = resolve_commits(repo, base)?;
    if head.is_empty() {
        return Ok(head);
    }
    let revision = if base.is_some() {
        format!("{}..{}", base_oid.trim(), head.trim())
    } else {
        head.trim().to_owned()
    };
    git(
        repo,
        &[
            "log",
            "--no-show-signature",
            "--no-patch",
            "--no-decorate",
            "--no-notes",
            "--no-color",
            "-z",
            "--format=%H%x00%an%x00%ae%x00%B",
            &format!("--max-count={count}"),
            &revision,
            "--",
        ],
        &BTreeSet::new(),
    )
}

fn change_list(
    repo: &Path,
    comparison: Option<(&str, &str)>,
    untracked: bool,
) -> Result<(String, String, BTreeSet<String>)> {
    let empty = BTreeSet::new();
    let prefix = git(repo, &["rev-parse", "--show-prefix"], &empty)?;
    let prefix = prefix.strip_suffix('\n').unwrap_or(&prefix);
    // Porcelain paths are always relative to the Git root, even with a pathspec.
    let names = git(
        repo,
        &[
            "config",
            "--null",
            "--name-only",
            "--get-regexp",
            r"^filter\..*\.(clean|process)$",
        ],
        &empty,
    )?;
    let filters = names
        .split_terminator('\0')
        .filter_map(|s| s.rsplit_once('.').map(|(name, _)| name.to_owned()))
        .collect::<BTreeSet<_>>();
    let data = if let Some((base, head)) = comparison {
        git(
            repo,
            &[
                "diff",
                "--name-status",
                "-z",
                "--no-relative",
                "--no-ext-diff",
                "--no-textconv",
                "--find-renames",
                "--ignore-submodules=dirty",
                &format!("{base}...{head}"),
                "--",
                ".",
            ],
            &filters,
        )?
    } else {
        git(
            repo,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                if untracked { "-uall" } else { "-uno" },
                "--renames",
                "--ignore-submodules=dirty",
                "--",
                ".",
            ],
            &filters,
        )?
    };
    Ok((prefix.into(), data, filters))
}

#[derive(Default)]
struct LiveFiles {
    budget: checks::HashBudget,
    opaque_paths: bool,
    nested_depth_exceeded: bool,
    nested_git_failed: bool,
}

impl LiveFiles {
    // Git paths are literal, slash-delimited names. Inspect each entry through
    // its parent handle, including when a deleted parent is now a symlink.
    fn hash_live_path(
        &mut self,
        root: &Dir,
        path: &str,
        digest: &mut Sha256,
    ) -> Result<Option<Dir>> {
        let mut dir = root.try_clone()?;
        let mut parts = path.trim_end_matches('/').split('/').peekable();
        while let Some(name) = parts.next() {
            check_cancelled()?;
            if dir::component_problem(name).is_some() {
                // The change list and index still contain the literal Git name.
                self.opaque_paths = true;
                digest.update(b"opaque");
                digest.update(Sha256::digest(path.as_bytes()));
                break;
            }
            match dir.kind(name)? {
                Some(EntryKind::Dir) if parts.peek().is_some() => {
                    if let Some(child) = dir.open_dir(name)? {
                        dir = child;
                        continue;
                    }
                    digest.update(b"missing");
                }
                Some(EntryKind::File) if parts.peek().is_none() => {
                    let (file, len) = dir
                        .open_file(name)?
                        .ok_or_else(|| HachiError::Git("file changed during inspection".into()))?;
                    let path = dir.path().join(name);
                    digest.update(b"file");
                    digest.update(self.budget.file_digest(file, len, &path)?);
                }
                Some(EntryKind::Symlink) => {
                    let target = dir.read_link(name)?;
                    digest.update(b"symlink");
                    #[cfg(unix)]
                    {
                        use std::os::unix::ffi::OsStrExt;
                        digest.update(Sha256::digest(target.as_bytes()));
                    }
                    #[cfg(not(unix))]
                    digest.update(Sha256::digest(target.to_string_lossy().as_bytes()));
                }
                Some(EntryKind::Dir) => {
                    digest.update(b"directory");
                    return dir.open_dir(name);
                }
                Some(EntryKind::Other) => digest.update(b"special"),
                _ => digest.update(b"missing"),
            }
            break;
        }
        Ok(None)
    }

    fn hash_changes(
        &mut self,
        root: &Dir,
        changes: &[Change<'_>],
        filters: &BTreeSet<String>,
        digest: &mut Sha256,
        nested_depth: usize,
        worktree: bool,
    ) -> Result<()> {
        let mut tracked = BTreeSet::new();
        for change in changes {
            check_cancelled()?;
            for path in std::iter::once(change.path).chain(change.old_path) {
                if change.status != "??" {
                    tracked.insert(path);
                }
                self.hash_path(root, path, digest, nested_depth)?;
            }
        }
        if !worktree {
            return hash_index(root.path(), &tracked, filters, digest);
        }

        // Status skips dirty gitlinks so Git cannot enter a child before we
        // disable its filters or enforce the depth limit. Walk them ourselves.
        let mut index = IndexEntries::default();
        git_with_stdout(
            root.path(),
            &["ls-files", "--stage", "-z", "--", "."],
            filters,
            Some(&mut |chunk| index.push(chunk, &tracked)),
        )?;
        let index = index.finish()?;
        for entry in index.split_terminator('\0') {
            check_cancelled()?;
            let (_, path) = entry
                .split_once('\t')
                .ok_or_else(|| HachiError::Git("malformed index entry".into()))?;
            if entry.starts_with("160000 ") && tracked.insert(path) {
                self.hash_path(root, path, digest, nested_depth)?;
            }
            digest.update(entry);
            digest.update([0]);
        }
        Ok(())
    }

    fn hash_path(
        &mut self,
        root: &Dir,
        path: &str,
        digest: &mut Sha256,
        nested_depth: usize,
    ) -> Result<()> {
        if let Some(child) = self.hash_live_path(root, path, digest)?
            && matches!(child.kind(".git")?, Some(EntryKind::Dir | EntryKind::File))
        {
            if nested_depth == MAX_NESTED_DEPTH {
                self.nested_depth_exceeded = true;
                digest.update(b"git-depth-limit");
                return Ok(());
            }
            // Keep the checkout identity even if status exceeds the capture limit.
            let mut nested = Sha256::new();
            match self.hash_nested(&child, &mut nested, nested_depth + 1) {
                Ok(()) => {}
                Err(HachiError::Git(_)) => {
                    self.nested_git_failed = true;
                    nested.update(b"git-unavailable");
                }
                Err(e) => return Err(e),
            }
            digest.update(nested.finalize());
        }
        Ok(())
    }

    fn hash_nested(&mut self, root: &Dir, digest: &mut Sha256, nested_depth: usize) -> Result<()> {
        let head = git(root.path(), RESOLVE_HEAD, &BTreeSet::new())?;
        digest.update(head);
        // Discover this checkout's own filters before running bounded porcelain status.
        let (prefix, data, filters) = change_list(root.path(), None, true)?;
        digest.update(Sha256::digest(&data));
        // Repeated edits can leave porcelain unchanged. All checkouts share one budget.
        let changes = parse(&data, &prefix, false)?;
        self.hash_changes(root, &changes, &filters, digest, nested_depth, true)
    }
}

// Branch comparisons need index entries only for the paths in the diff.
fn hash_index(
    repo: &Path,
    paths: &BTreeSet<&str>,
    filters: &BTreeSet<String>,
    digest: &mut Sha256,
) -> Result<()> {
    let command = ["--literal-pathspecs", "ls-files", "--stage", "-z", "--"];
    let mut args = command.to_vec();
    let mut bytes = 0;
    for path in paths {
        if bytes + path.len() > 16384 && bytes > 0 {
            digest.update(git(repo, &args, filters)?);
            args.truncate(command.len());
            bytes = 0;
        }
        args.push(path);
        bytes += path.len() + 1;
    }
    if bytes > 0 {
        digest.update(git(repo, &args, filters)?);
    }
    Ok(())
}

// Check the entire change list before any wire limits or ranking are applied.
pub(super) fn inspect(
    arch: &ArchGraph,
    root: &Dir,
    base: Option<&str>,
) -> Result<checks::DiffInspection> {
    let repo = root.path();
    let (head, base_oid) = resolve_commits(repo, base)?;
    let comparison = base.map(|_| (base_oid.trim(), head.trim()));
    let (prefix, data, filters) = change_list(repo, comparison, true)?;
    let changes = parse(&data, &prefix, base.is_some())?;
    let mut digest = Sha256::new();
    digest.update(head);
    digest.update([0]);
    digest.update(base_oid);
    digest.update([0]);
    digest.update(Sha256::digest(&data));
    let mut files = LiveFiles::default();
    files.hash_changes(root, &changes, &filters, &mut digest, 0, base.is_none())?;
    let mut review = review::Review::default();
    let mut clean = true;
    for change in &changes {
        check_cancelled()?;
        clean &= !matches!(change.status, "AA" | "DD") && !change.status.contains('U');
        review.add(arch, change.path, change.status.contains('D'));
        if let Some(old) = change.old_path {
            review.add(arch, old, change.status.contains('R'));
        }
    }
    let incomplete_nested = files.nested_depth_exceeded || files.nested_git_failed;
    Ok(checks::DiffInspection {
        count: changes.len(),
        ok: clean && !incomplete_nested && !review.has_errors(arch),
        digest: digest.finalize().into(),
        opaque_paths: files.opaque_paths,
        nested_depth_exceeded: files.nested_depth_exceeded,
        nested_git_failed: files.nested_git_failed,
    })
}

impl GraphCache {
    pub fn review_diff(
        &self,
        repo: &Path,
        base: Option<&str>,
        untracked: bool,
        max: usize,
    ) -> Result<String> {
        validate_base(base)?;
        let root = Dir::open(repo)?;
        let (prefix, data, filters) =
            change_list(repo, base.map(|name| (name, "HEAD")), untracked)?;
        let changes = parse(&data, &prefix, base.is_some())?;
        let mut compiler = self.compiler(repo, false, &Default::default())?;
        let arch = compiler.graph.clone();
        let mode = compiler.ctx.resolved.mode;
        let mixed =
            base.is_some() && mixed_revision(&root, mode, arch.stack_prefix.as_deref(), &filters)?;
        let warnings = if mixed {
            json!([
                "mixed_revision: changed paths use base_ref...HEAD, but ownership and findings use working-tree configuration with local changes, skipped files or a separate checkout."
            ])
        } else {
            json!([])
        };
        let mut out = Output::response(
            json!({
                "snapshot_id":arch.snapshot_id,"repo_dir":repo,"base_ref":base,
                "warnings":warnings, "mode":if base.is_some() {"base_ref"} else {"working_tree"},
                "changed_files":[],"affected_targets":[],"findings":[],"rules":[],"compliance":[],
                "recommended_gates":["check","boundaries"],"recommended_commands":[]
            }),
            max,
        );
        if !filters.is_empty() {
            out.push("warnings", json!("Git clean filters were disabled for read-only review. Filtered files may appear modified."));
        }
        let mut review = review::Review::default();
        let mut paths = BTreeSet::new();
        for change in changes {
            check_cancelled()?;
            let owner = review.add(&arch, change.path, change.status.contains('D'));
            if !change.status.contains('D')
                && !owner.targets.is_empty()
                && arch.physical_document_path(change.path).is_none()
            {
                paths.insert(change.path.to_owned());
            }
            let old = change
                .old_path
                .map(|path| review.add(&arch, path, change.status.contains('R')));
            let mut item = owner.value();
            item["path"] = json!(change.path);
            item["status"] = json!(change.status);
            if let Some(old) = old {
                item["old_path"] = json!(change.old_path);
                item["old_ownership"] = old.value();
            }
            out.push("changed_files", item);
        }
        let tail = out.defer_tail("changed_files", max / 2);
        if !paths.is_empty() {
            for mut finding in compiler.diff_layouts(paths)? {
                finding["provenance"] = json!(Derived.label());
                out.push("findings", finding);
            }
        }
        review.complete(&arch, true, &mut out)?;
        for item in tail.into_iter().rev() {
            out.push("changed_files", item);
        }
        for warning in &arch.warnings {
            out.push("warnings", json!(warning));
        }
        // S-74: Optional local Trakr diff blast-radius + affected tests mapped back through
        // ArchGraph::ownership so every impacted file/test carries its architectural target & layer.
        if crate::trakr_bridge::has_local_index(repo)
            && let Some(diff_intel) = crate::trakr_bridge::diff_code_intelligence(repo, base)
        {
            let map_path = |p: &str| {
                let owned = arch.ownership(p, true).unwrap_or_default();
                json!({
                    "path": p,
                    "targets": owned.targets.keys().collect::<Vec<_>>(),
                    "layer": owned.layer,
                })
            };
            let impacted_files: Vec<serde_json::Value> = diff_intel
                .impacted_files
                .iter()
                .map(|p| map_path(p))
                .collect();
            let affected_tests: Vec<serde_json::Value> = diff_intel
                .affected_tests
                .iter()
                .map(|p| map_path(p))
                .collect();
            let provenance =
                if diff_intel.probe.status == crate::trakr_bridge::TrakrHealth::AvailableFresh {
                    "Derived"
                } else {
                    "Inferred"
                };
            let intel_val = json!({
                "source": "trakr",
                "status": diff_intel.probe.status.as_str(),
                "provenance": provenance,
                "revision": diff_intel.probe.revision,
                "confidence": diff_intel.probe.confidence.as_str(),
                "changed_symbols": diff_intel.changed_symbols,
                "impacted_symbols": diff_intel.impacted_symbols,
                "impacted_files": impacted_files,
                "affected_tests": affected_tests,
                "note": diff_intel.probe.note,
            });
            crate::trakr_bridge::insert_optional_field(
                &mut out.value,
                &mut out.remaining,
                "code_intelligence",
                intel_val,
            );
        }
        Ok(out.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_retains_changed_stages_and_gitlinks_in_order_across_reads() {
        let tracked = BTreeSet::from(["dir/雪\tname\n"]);
        let first = "100644 a 1\tdir/雪\tname\n\0";
        let second = "100755 b 2\tdir/雪\tname\n\0";
        let link = "160000 c 0\tmodule\0";
        let data = format!("100644 d 0\tbefore\0{first}{second}100644 e 0\tdiscard\0{link}");
        for size in [1, 7, data.len()] {
            let mut index = IndexEntries::default();
            for chunk in data.as_bytes().chunks(size) {
                index.push(chunk, &tracked).unwrap();
            }
            assert_eq!(index.finish().unwrap(), format!("{first}{second}{link}"));
        }
    }

    #[test]
    fn index_rejects_incomplete_malformed_and_oversized_records() {
        let paths = BTreeSet::new();
        let mut index = IndexEntries::default();
        index.push(b"160000 a 0\tmodule", &paths).unwrap();
        assert!(index.finish().is_err());
        assert!(
            IndexEntries::default()
                .push(b"missing path\0", &paths)
                .is_err()
        );
        let mut index = IndexEntries::default();
        index
            .push(&vec![b'x'; MAX_INDEX_RECORD_BYTES], &paths)
            .unwrap();
        assert!(index.push(b"\0", &paths).is_err());
    }

    #[test]
    fn rename_order_and_literal_whitespace() {
        let a = parse("RM dir/new\nname\0dir/ old\0", "dir/", false).unwrap();
        let b = parse("R090\0dir/ old\0dir/new\nname\0", "dir/", true).unwrap();
        for changes in [a, b] {
            assert_eq!(changes[0].path, "new\nname");
            assert_eq!(changes[0].old_path, Some(" old"));
        }
        assert!(parse("R  new\0", "", false).is_err());
        assert!(parse("M\0cut", "", true).is_err());
    }
}
