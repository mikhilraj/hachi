//! Confined file handles and Git operations for release exports.
use release_application::export::{Entry, Report, Tree, build};
pub use release_domain::export::Git;
use release_domain::export::{MARKER, Patterns, TRACE, Trace, excluded};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::{
    dir::{Dir, EntryKind},
    proc,
    publication::temp_name,
};
use shared_serialization_infrastructure::serde_json::{Value, json};
use shared_stack_infrastructure::pin::absolutize_path;
use shared_text_infrastructure::regex::bytes::Regex;
use std::collections::BTreeSet;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

pub type GitSources = fn(&Dir, &BTreeSet<String>) -> Result<Option<BTreeSet<String>>>;

pub struct Export<'a> {
    pub repo_dir: &'a Path,
    pub output_dir: &'a Path,
    pub approve: bool,
    pub git: Git<'a>,
    pub git_sources: GitSources,
    pub checked_path: fn(&str) -> Result<String>,
    pub audit_summary: fn(&Path) -> Value,
}
fn invalid(message: &str) -> HachiError {
    HachiError::InvalidArgument(message.into())
}

// Resolve *before* creating anything, including missing parent directories.
// A symlinked ancestor or a ".." must not disguise a destination in the source.
fn destination(source: &Path, output: &Path) -> Result<PathBuf> {
    let absolute = absolutize_path(output)?;
    let mut ancestor = absolute.as_path();
    let mut missing = Vec::new();
    while fs::symlink_metadata(ancestor).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        missing.push(
            ancestor
                .file_name()
                .ok_or_else(|| invalid("invalid output directory"))?,
        );
        ancestor = ancestor
            .parent()
            .ok_or_else(|| invalid("invalid output directory"))?;
    }
    let mut path = ancestor
        .canonicalize()
        .map_err(|e| HachiError::io(ancestor, e))?;
    if path.starts_with(source) {
        return Err(invalid("output directory must be outside repo_dir"));
    }
    if missing.is_empty() && (absolute.is_symlink() || !Dir::open(&path)?.entry_names()?.is_empty())
    {
        return Err(invalid(
            "output must be absent or an empty, non-symlink directory",
        ));
    }
    path.extend(missing.into_iter().rev());
    Ok(path)
}

// Without a Git index (e.g. a freshly initialized project) enumerate regular
// files through the same non-following handles, never descending into metadata.
fn unversioned(root: &Dir, prefix: &str, files: &mut BTreeSet<String>) -> Result<()> {
    for name in root.entry_names()? {
        proc::check_cancelled()?;
        let name = name
            .to_str()
            .ok_or_else(|| invalid("non-UTF-8 file name"))?;
        if name == ".gitignore" {
            return Err(invalid(
                "a Git working tree is required to honor .gitignore",
            ));
        }
        let path = format!("{prefix}{name}");
        if !excluded(name)
            && root.kind(name)? == Some(EntryKind::Dir)
            && let Some(dir) = root.open_dir(name)?
        {
            unversioned(&dir, &format!("{path}/"), files)?;
        } else {
            files.insert(path);
        }
    }
    Ok(())
}

struct Matcher;
impl Patterns for Matcher {
    fn marker(&self, line: &[u8]) -> Option<usize> {
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(MARKER).unwrap());
        PATTERN.find(line).map(|m| m.start())
    }
    fn trace<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(TRACE).unwrap());
        PATTERN.find(bytes).map(|m| m.as_bytes())
    }
}

struct Files<'a> {
    options: &'a Export<'a>,
    source: &'a Dir,
    output: Option<&'a Dir>,
}
impl Tree for Files<'_> {
    fn candidates(&self) -> Result<BTreeSet<String>> {
        let source = self.source;
        Ok(
            match (self.options.git_sources)(source, &BTreeSet::from([".".into()]))? {
                Some(selected) => selected,
                None => {
                    let mut files = BTreeSet::new();
                    unversioned(source, "", &mut files)?;
                    files
                }
            },
        )
    }
    fn present(&self, name: &str) -> Result<bool> {
        Ok(self.source.kind(name)?.is_some())
    }
    fn checkpoint(&self) -> Result<()> {
        proc::check_cancelled()
    }

    fn read(&self, path: &str) -> Result<Entry> {
        let source = self.source;
        if (self.options.checked_path)(path)? != path {
            return Err(invalid("unsupported export path"));
        }
        let parts: Vec<_> = path.split('/').collect();
        let (name, parents) = parts.split_last().unwrap();
        let Some(parent) = source.walk(parents)? else {
            return Ok(Entry::Missing);
        };
        match parent.kind(name)? {
            None | Some(EntryKind::Dir) => return Ok(Entry::Missing), // deleted file or gitlink
            Some(EntryKind::File) => {}

            _ => return Ok(Entry::Unsupported),
        }
        let (mut file, _) = parent
            .open_file(name)?
            .ok_or_else(|| invalid("export source changed"))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .map_err(|e| HachiError::io(source.path().join(path), e))?;

        #[cfg(unix)]
        let mode = if self.output.is_some() {
            use std::os::unix::fs::PermissionsExt;
            file.metadata()
                .map_err(|e| HachiError::io(source.path().join(path), e))?
                .permissions()
                .mode()
                & 0o777
        } else {
            0
        };
        #[cfg(not(unix))]
        let mode = 0;
        Ok(Entry::File { bytes, mode })
    }
    fn write(&self, path: &str, bytes: &[u8], mode: u32) -> Result<()> {
        let output = self.output.ok_or_else(|| invalid("missing export stage"))?;
        let parts: Vec<_> = path.split('/').collect();
        let (name, parents) = parts.split_last().unwrap();
        let mut dst = output.try_clone()?;
        for dir in parents {
            dst = match dst.open_dir(dir)? {
                Some(existing) => existing,
                None => dst.create_dir(dir, false)?,
            };
        }
        #[cfg(unix)]
        let mut out = dst.create_file_with_mode(name, mode)?;
        #[cfg(not(unix))]
        let mut out = {
            let _ = mode;
            dst.create_file(name, false)?
        };
        out.write_all(bytes)
            .map_err(|e| HachiError::io(dst.path().join(name), e))?;
        Ok(())
    }
}

impl Export<'_> {
    fn init_git(&self, dir: &Path) -> Result<()> {
        let git = |args: &[&str]| {
            let mut cmd = Command::new("git");
            proc::clear_git_repo_env(&mut cmd);
            cmd.current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env(
                    "GIT_CONFIG_GLOBAL",
                    if cfg!(windows) { "NUL" } else { "/dev/null" },
                )
                .env("GIT_CONFIG_COUNT", "0")
                .env_remove("GIT_CONFIG_PARAMETERS")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("GIT_ATTR_NOSYSTEM", "1");
            for role in ["AUTHOR", "COMMITTER"] {
                cmd.env(
                    format!("GIT_{role}_NAME"),
                    self.git.author_name.unwrap_or("Project Authors"),
                )
                .env(
                    format!("GIT_{role}_EMAIL"),
                    self.git.author_email.unwrap_or("authors@example.invalid"),
                );
            }
            cmd.args(args);
            let out = proc::run_scoped_command(
                &mut cmd,
                proc::timeout_from_env(proc::ENV_GIT_TIMEOUT_SECS, proc::DEFAULT_TIMEOUT_SECS),
                proc::MAX_OUTPUT_BYTES,
                |e| HachiError::Git(e.to_string()),
            )?;
            if out.timed_out || !out.status.success() {
                return Err(HachiError::Git(format!("export git {} failed", args[0])));
            }
            Ok(())
        };
        git(&["init", "--template=", "--initial-branch=main"])?;
        git(&["add", "--force", "--all", "--", "."])?;

        let message = self.git.message();
        git(&["commit", "--allow-empty", "-m", &message])?;
        if let Some(tag) = self.git.tag {
            git(&["tag", "-a", tag, "-m", tag])?;
        }
        Ok(())
    }

    fn build(&self, source: &Dir, output: Option<&Dir>) -> Result<Value> {
        let report = build(
            &Files {
                options: self,
                source,
                output,
            },
            &Matcher,
            output.is_some(),
        )?;
        if self.git.git_init
            && let Some(dir) = output
        {
            self.init_git(dir.path())?;
        }

        Ok(self.render(report, (self.audit_summary)(source.path())))
    }

    fn render(&self, report: Report, audit_summary: Value) -> Value {
        let warnings = report
            .warnings
            .into_iter()
            .map(|w| {
                let mut warning = json!({"code":w.code,"path":w.path,"message":w.message});
                if let Some(line) = w.line {
                    warning["line"] = json!(line);
                }
                warning
            })
            .collect::<Vec<_>>();
        let oss_hygiene = json!({"clean":warnings.is_empty(),"warnings":warnings});
        let markers = report
            .changes
            .markers
            .into_iter()
            .map(|(path, line)| json!({"path":path,"line":line}))
            .collect::<Vec<_>>();
        let traces = report
            .changes
            .traces
            .into_iter()
            .map(|trace| match trace {
                Trace::Path(path) => json!({"path":path,"kind":"path"}),
                Trace::Content {
                    path,
                    line,
                    matched,
                } => json!({"path":path,"kind":"content","line":line,"match":matched}),
            })
            .collect::<Vec<_>>();
        json!({"dry_run":!self.approve,"output_dir":self.output_dir,
            "files_to_export":report.files,"files_stripped":report.stripped,
            "markers_stripped":markers,"clean_export":traces.is_empty(),
            "remaining_traces":traces,"oss_hygiene":oss_hygiene,
            "audit_summary":audit_summary,"git_init":self.git.git_init,"tag":self.git.tag})
    }

    pub fn run(&self) -> Result<Value> {
        self.git.validate()?;
        let repo = self
            .repo_dir
            .canonicalize()
            .map_err(|e| HachiError::io(self.repo_dir, e))?;
        let source = Dir::open(&repo)?;
        let output = destination(&repo, self.output_dir)?;
        if !self.approve {
            return self.build(&source, None);
        }
        let name = output
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| invalid("invalid output name"))?;
        let parent = output
            .parent()
            .ok_or_else(|| invalid("invalid output parent"))?;
        fs::create_dir_all(parent).map_err(|e| HachiError::io(parent, e))?;
        let parent = Dir::open(parent)?;
        let temporary = temp_name("export");
        let stage = parent.create_dir(&temporary, true)?;
        let result = self.build(&source, Some(&stage)).and_then(|report| {
            proc::check_cancelled()?;
            // Directory rename cannot replace a nonempty directory.
            if parent.open_dir(name)?.is_some() {
                parent.rename(&temporary, &parent, name)?;
            } else {
                parent.rename_new(&temporary, &parent, name)?;
            }
            Ok(report)
        });
        if result.is_err()
            && parent
                .open_dir(&temporary)?
                .is_some_and(|d| d.is_same_dir(&stage).unwrap_or(false))
        {
            parent.remove_tree(&temporary)?;
        }
        result
    }
}
