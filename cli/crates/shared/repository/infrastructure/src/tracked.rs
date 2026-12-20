use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::{
    dir::{Dir, EntryKind},
    proc::{
        ENV_GIT_TIMEOUT_SECS, SealedScriptCopy, check_cancelled, clear_git_repo_env,
        run_scoped_command, timeout_from_env,
    },
};

/// Bounds are for input, separate from the much smaller gate report limit.
/// A partial inventory must never result in a successful check.
const MAX_INDEX_BYTES: usize = 64 * 1024 * 1024;
const MAX_SOURCE_BYTES: u64 = 64 * 1024 * 1024;

fn listing(cwd: &Path, remaining: Duration) -> Result<Vec<u8>> {
    let mut cmd = Command::new("git");
    cmd.current_dir(cwd)
        .args(["ls-files", "-z", "--cached", "--full-name"]);
    clear_git_repo_env(&mut cmd);
    // A child may lose its .git directory after the outer gate verified
    // the top level. Never discover a parent project in that case.
    if let Some(parent) = cwd.parent() {
        cmd.env(
            "GIT_CEILING_DIRECTORIES",
            std::env::join_paths([parent]).map_err(|e| HachiError::GateScope(e.to_string()))?,
        );
    }
    let output = run_scoped_command(
        &mut cmd,
        timeout_from_env(ENV_GIT_TIMEOUT_SECS, 30).min(remaining),
        MAX_INDEX_BYTES,
        |e| HachiError::io(cwd, e),
    )?;
    if !output.status.success()
        || output.timed_out
        || output.stdout_pipe_timed_out
        || output.stderr_pipe_timed_out
        || output.stdout_truncated
        || output.stderr_truncated
    {
        return Err(HachiError::Git(format!(
            "git ls-files failed or incomplete: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output.stdout)
}

/// Run Git directly under the host's cancellation and timeout scope. A
/// nested supervisor in a worker would put Git in a second process group
/// that the host cannot reap when cancelling the worker.
pub fn capture_index(root: &Path, remaining: Duration) -> Result<SealedScriptCopy> {
    let (mut data, status) = match listing(root, remaining) {
        Ok(bytes) => (bytes, b'+'),
        // Preserve diagnostic order. In particular rename validates the
        // product identity before it consumes the index.
        Err(HachiError::Git(message)) => (message.into_bytes(), b'-'),
        Err(error) => return Err(error),
    };
    check_cancelled()?;
    // A trailing status also distinguishes an empty Git index from EOF.
    data.push(status);
    SealedScriptCopy::create("index", &data)
}

fn captured(input: impl Read) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    input
        .take(MAX_INDEX_BYTES as u64 + 2)
        .read_to_end(&mut data)
        .map_err(|e| HachiError::io("gate input", e))?;
    match data.pop() {
        Some(b'+') if data.len() <= MAX_INDEX_BYTES => Ok(data),
        Some(b'-') if data.len() <= MAX_INDEX_BYTES => {
            Err(HachiError::Git(String::from_utf8_lossy(&data).into_owned()))
        }
        _ => Err(HachiError::Git("missing or incomplete gate index".into())),
    }
}

/// Standalone inspections own Git. Supervised workers only read a previously
/// captured listing, including any Git failure, from their private input.
pub enum Index {
    Git,
    Captured,
}

fn parse(output: &[u8]) -> Result<BTreeSet<String>> {
    if output.is_empty() {
        return Ok(BTreeSet::new());
    }
    let records = output
        .strip_suffix(&[0])
        .ok_or_else(|| HachiError::Git("git ls-files returned an incomplete path".into()))?;
    records
        .split(|b| *b == 0)
        .map(|s| {
            let path = std::str::from_utf8(s)
                .map_err(|_| HachiError::Git("a tracked filename is not valid UTF-8".into()))?;
            if path.split('/').any(|name| matches!(name, "" | "." | "..")) {
                return Err(HachiError::PathEscape(path.into()));
            }
            Ok(path.to_owned())
        })
        .collect()
}

pub struct Worktree {
    root: Dir,
    paths: BTreeSet<String>,
}

impl Worktree {
    pub fn open(root: &Path, index: Index) -> Result<Self> {
        let root = Dir::open(root)?;
        let bytes = match index {
            Index::Git => listing(root.path(), Duration::MAX)?,
            Index::Captured => captured(std::io::stdin().lock())?,
        };
        let paths = parse(&bytes)?;
        Ok(Self { root, paths })
    }

    pub fn paths(&self) -> &BTreeSet<String> {
        &self.paths
    }

    /// Open only files selected by the caller, but refuse symlinks on
    /// *every* indexed path, even one whose contents would be skipped.
    pub fn visit(
        &self,
        select: impl Fn(&str) -> bool,
        mut visit: impl FnMut(&str, Option<EntryKind>, Option<File>) -> Result<()>,
    ) -> Result<()> {
        for path in &self.paths {
            check_cancelled()?;
            let (kind, file) = self.root.tracked_file(path, select(path))?;
            visit(path, kind, file)?;
        }
        Ok(())
    }

    pub fn present(&self, path: &str) -> Result<bool> {
        self.root
            .tracked_file(path.trim_end_matches('/'), false)
            .map(|(k, _)| k.is_some())
    }
}

pub fn read_bytes(file: File, path: &str) -> Result<Vec<u8>> {
    check_cancelled()?;
    let mut bytes = Vec::new();
    file.take(MAX_SOURCE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| HachiError::io(path, e))?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(HachiError::GateScope(format!(
            "source file exceeds {MAX_SOURCE_BYTES} bytes: {path}"
        )));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_listing_never_treats_missing_input_or_git_errors_as_empty() {
        assert!(captured(&b""[..]).is_err());
        assert!(captured(&b"foo\0"[..]).is_err());
        assert_eq!(captured(&b"+"[..]).unwrap(), b"");
        assert_eq!(captured(&b"+\0-\0+"[..]).unwrap(), b"+\0-\0");
        assert!(matches!(captured(&b"failed-"[..]), Err(HachiError::Git(e)) if e == "failed"));
    }

    #[test]
    fn literal_paths_are_sorted_deduplicated_and_never_unquoted() {
        let names = parse("path/a\nb\0a=c\0-ü.rs\0path/a\nb\0".as_bytes()).unwrap();
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            ["-ü.rs", "a=c", "path/a\nb"]
        );
        for bytes in ["../outside\0", "a//b\0", "/absolute\0", ".\0", "unclosed"] {
            assert!(parse(bytes.as_bytes()).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn literal_unix_names_are_legal_but_links_and_parent_traversal_are_not() {
        use shared_platform_infrastructure::publication::temp_name;
        use std::fs;
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(temp_name("git-path"));
        fs::create_dir(&root).unwrap();
        let dir = Dir::open(&root).unwrap();
        let raw = r"foo:bar\src.kt";
        fs::write(root.join(raw), b"class Test").unwrap();
        let (_, file) = dir.tracked_file(raw, true).unwrap();
        assert_eq!(read_bytes(file.unwrap(), raw).unwrap(), b"class Test");
        symlink(&root, root.join("link")).unwrap();
        for bad in ["link/src.kt", "link", "../src.kt", "/abs", "./src.kt"] {
            assert!(dir.tracked_file(bad, false).is_err(), "{bad}");
        }
        fs::remove_dir_all(root).unwrap();
    }
}
