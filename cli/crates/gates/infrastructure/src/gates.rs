//! Supervise native gates and sealed legacy scripts for the resolved stack.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Instant;

use serde::Serialize;

use crate::python::{PythonRunner, discover_python_cancellable};
use gates_application::dispatch::{self, Interpreter, Invocation, Runtime};
use gates_domain::outcome::{Outcome, Status};
pub use gates_domain::request::ContractGate;
use gates_domain::request::{CheckOptions, Operation, ScriptRequest, StackLayout, gates};
use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::proc::{
    CancelScope, DEFAULT_TIMEOUT_SECS, ENV_GATE_TIMEOUT_SECS, ENV_GIT_TIMEOUT_SECS,
    MAX_OUTPUT_BYTES, SealedScriptCopy, check_cancelled, clear_git_repo_env, run_scoped_command,
    run_scoped_command_with_input, timeout_from_env,
};
use shared_repository_infrastructure::tracked::capture_index;
use shared_stack_infrastructure::cache::is_offline;
use shared_stack_infrastructure::resolution::{ResolutionMode, ResolvedStack};

/// Environment variable passed to repo scripts so they read stack files from the resolved stack.
pub const ENV_STACK_ROOT: &str = "HACHI_STACK_ROOT";

/// Largest gate script (2 MiB) that is read, checked and run.
const MAX_SCRIPT_BYTES: u64 = 2 * 1024 * 1024;

/// An explicit CLI --all requests the declaration source rows as well.
/// MCP has no --all option and keeps the normal per-stream bound.
const VERBOSE_CHECK_BYTES: usize = 8 * 1024 * 1024;

/// Only a host whose own executable handles supervised gate invocations may
/// register matching pins. Library consumers never accidentally run themselves.
type NativeSupport = fn(&str, &[u8]) -> bool;
static NATIVE: OnceLock<NativeSupport> = OnceLock::new();

pub fn register_native_gates(supports: NativeSupport) {
    NATIVE.set(supports).expect("one gate host per process");
}

/// A gate script's checked bytes, sealed for one run in a private temporary directory.
///
/// The script is opened once, as a regular file reached through the resolved stack's directory
/// handle (see [`shared_platform_infrastructure::dir::Dir`]; a symlink is refused), and read in full. Exactly those bytes are written
/// into a directory of this process's user alone (see [`SealedScriptCopy`]) and run from
/// there: the stack's script is never opened again, so replacing it after the check (in a
/// writable local checkout, say) changes neither the bytes that run nor the arguments chosen
/// from them. The copy keeps the script's file name; its directory is removed on drop.
struct SealedScript {
    /// The script in the stack, as diagnostics and the reported command name it.
    shown: PathBuf,
    copy: SealedScriptCopy,
}

impl SealedScript {
    /// Seal the script `name` of the stack directory `folder`, returning it with its bytes.
    fn seal(resolved: &ResolvedStack, folder: &str, name: &str) -> Result<(Self, Vec<u8>)> {
        check_cancelled()?;
        let shown = resolved.stack_root.join(folder).join(name);
        let missing = || HachiError::NotFound(format!("missing {name} at {}", shown.display()));
        let parent = resolved.stack_dir().open_dir(folder)?.ok_or_else(missing)?;
        let (file, len) = parent.open_file(name)?.ok_or_else(missing)?;
        let too_large = || {
            HachiError::InvalidManifest(format!(
                "{name} at {} exceeds {MAX_SCRIPT_BYTES} byte safety cap",
                shown.display()
            ))
        };
        if len > MAX_SCRIPT_BYTES {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        file.take(MAX_SCRIPT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| HachiError::io(&shown, e))?;
        if bytes.len() as u64 > MAX_SCRIPT_BYTES {
            return Err(too_large());
        }

        check_cancelled()?;
        let copy = SealedScriptCopy::create(name, &bytes)?;
        check_cancelled()?;
        Ok((Self { shown, copy }, bytes))
    }
}

/// Apply the environment every gate subprocess runs under.
///
/// The gate inspects `resolved.repo_root`, so the caller's git repository context (`GIT_DIR`,
/// `GIT_WORK_TREE`, `GIT_INDEX_FILE`, ... as exported by a hook of another repository) is
/// removed and git discovers the repository from the gate's working directory. Bytecode writing
/// is disabled for every Python process a gate starts, including nested ones.
fn isolate_gate_env(cmd: &mut Command) {
    clear_git_repo_env(cmd);
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
}

/// Structured result of executing a mechanical stack gate.
#[derive(Debug, Clone, Serialize)]
pub struct GateOutput {
    pub gate: String,
    pub passed: bool,
    pub exit_code: i32,
    pub stack_version: String,
    pub stack_root: String,
    pub command: String,
    pub stdout: String,
    pub stderr: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stdout_truncated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stderr_truncated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub timed_out: bool,
}

impl GateOutput {
    fn from_outcome(resolved: &ResolvedStack, outcome: Outcome) -> Self {
        let passed = outcome.passed();
        let exit_code = outcome.exit_code();
        let timed_out = outcome.timed_out();
        let truncated = outcome.truncated();
        let stderr = outcome.status.stderr(&outcome.gate, outcome.stderr);
        Self {
            gate: outcome.gate,
            passed,
            exit_code,
            stack_version: resolved.version.clone(),
            stack_root: resolved.stack_root.display().to_string(),
            command: outcome.command,
            stdout: outcome.stdout,
            stderr,
            stdout_truncated: outcome.stdout_truncated,
            stderr_truncated: outcome.stderr_truncated,
            truncated,
            timed_out,
        }
    }
}

/// Scripts retain a borrowed resolution, including any cache lease, until completion.
struct PinnedScripts<'a>(&'a ResolvedStack);

impl Runtime for PinnedScripts<'_> {
    type Sealed = SealedScript;
    type Python = (PythonRunner, bool);

    fn layout(&self) -> StackLayout<'_> {
        StackLayout {
            app: &self.0.app_root,
            stack: &self.0.stack_root,
            cache_version: self.0.cache_version_dir.as_deref(),
            legacy_subtree: self.0.mode == ResolutionMode::LegacySubtree,
        }
    }

    fn seal(&self, folder: &str, name: &str) -> Result<(Self::Sealed, Vec<u8>)> {
        SealedScript::seal(self.0, folder, name)
    }

    fn native_manifest(&self) -> Result<bool> {
        check_cancelled()?;
        let stack = self.0.stack_dir();
        let Some(dir) = stack.open_dir(gates::DIRECTORY)? else {
            return Ok(false);
        };
        if dir.kind(gates::FILE)?.is_none() {
            return Ok(false);
        }
        let (input, _) = dir.open_file(gates::FILE)?.ok_or_else(|| {
            HachiError::InvalidManifest(format!("{} must be a regular file", gates::PATH))
        })?;
        let mut bytes = Vec::new();
        input
            .take(gates::FORMAT.len() as u64 + 3)
            .read_to_end(&mut bytes)
            .map_err(|e| HachiError::io(dir.path().join(gates::FILE), e))?;
        if !gates::supported(&bytes) {
            return Err(HachiError::InvalidManifest(format!(
                "unsupported {}. Update Hachi or restore the pinned stack",
                gates::PATH
            )));
        }
        if NATIVE.get().is_none() {
            return Err(HachiError::InvalidManifest(
                "this stack requires the native Hachi executable".into(),
            ));
        }
        dir.for_each_entry(&mut |name| {
            if name != gates::FILE {
                return Err(HachiError::InvalidManifest(format!(
                    "{} conflicts with unexpected entry {:?}",
                    gates::PATH,
                    name
                )));
            }
            Ok(())
        })?;
        if let Some(scripts) = stack.open_dir("scripts")?
            && scripts.kind(Operation::Check.script())?.is_some()
        {
            return Err(HachiError::InvalidManifest(format!(
                "{} conflicts with {}",
                gates::PATH,
                Operation::Check.script()
            )));
        }
        Ok(true)
    }

    fn python(&self, offline: bool) -> Result<Self::Python> {
        let offline = is_offline(offline);
        let runner = discover_python_cancellable(CancelScope::current().as_deref())?;
        check_cancelled()?;
        Ok((runner, offline))
    }

    fn supports_native(&self, name: &str, bytes: &[u8]) -> bool {
        NATIVE.get().is_some_and(|supports| supports(name, bytes))
    }

    fn execute(&self, invocation: Invocation<'_, Self::Sealed, Self::Python>) -> Result<Outcome> {
        let resolved = self.0;
        let Invocation {
            gate,
            interpreter,
            args,
            default_timeout_secs,
        } = invocation;
        let max_bytes = if matches!(
            &interpreter,
            Interpreter::Native {
                operation: Operation::Check,
                ..
            }
        ) && args.iter().any(|a| a == "--all")
        {
            VERBOSE_CHECK_BYTES
        } else {
            MAX_OUTPUT_BYTES
        };
        // Borrow the selected program so a sealed interpreter input lives
        // through completion, cancellation and child cleanup.
        let (mut cmd, mut shown, path) = match &interpreter {
            Interpreter::Native { operation, current } => {
                let repository = *operation != Operation::Check;
                let (id, path) = if *current {
                    (operation.name(), resolved.stack_root.join(gates::PATH))
                } else {
                    let folder = if repository {
                        gates::DIRECTORY
                    } else {
                        "scripts"
                    };
                    (
                        operation.script(),
                        resolved.stack_root.join(folder).join(operation.script()),
                    )
                };
                let executable = std::env::current_exe().map_err(|e| HachiError::io(&path, e))?;
                let mut cmd = Command::new(executable);
                cmd.arg("__native-gate").arg(id).arg(&resolved.stack_root);
                isolate_gate_env(&mut cmd);
                if repository {
                    let top = ensure_work_tree_is_the_project(resolved, gate)?;
                    confine_git_discovery(&mut cmd, &top, gate)?;
                }
                check_cancelled()?;
                (cmd, vec![format!("hachi {gate} (native pin)")], path)
            }
            Interpreter::Python(script, (runner, offline)) => {
                let mut cmd = runner.command_for_script(script.copy.path(), *offline);
                isolate_gate_env(&mut cmd);
                (
                    cmd,
                    vec![runner.display_label(*offline)],
                    script.shown.clone(),
                )
            }
            Interpreter::Bash(script) => {
                let top_level = ensure_work_tree_is_the_project(resolved, gate)?;
                check_cancelled()?;
                let mut cmd = Command::new("bash");
                cmd.arg(script.copy.path())
                    .env(ENV_STACK_ROOT, &resolved.stack_root);
                isolate_gate_env(&mut cmd);
                confine_git_discovery(&mut cmd, &top_level, gate)?;
                (
                    cmd,
                    vec![
                        format!("{ENV_STACK_ROOT}={}", resolved.stack_root.display()),
                        "bash".into(),
                    ],
                    script.shown.clone(),
                )
            }
        };
        cmd.args(&args).current_dir(&resolved.repo_root);
        // Only the displayed command uses the original path and lossy text.
        shown.push(path.display().to_string());
        shown.extend(args.iter().map(|arg| arg.to_string_lossy().into_owned()));
        let timeout = timeout_from_env(ENV_GATE_TIMEOUT_SECS, default_timeout_secs);
        let started = Instant::now();
        let index = match interpreter {
            Interpreter::Native {
                operation: Operation::ModuleFiles | Operation::Boundaries,
                ..
            } => Some(capture_index(&resolved.repo_root, timeout)?),
            Interpreter::Native {
                operation: Operation::Rename,
                ..
            } if !args.is_empty() => Some(capture_index(&resolved.repo_root, timeout)?),
            _ => None,
        };
        let input = index
            .as_ref()
            .map(|snapshot| {
                fs::File::open(snapshot.path()).map_err(|e| HachiError::io(snapshot.path(), e))
            })
            .transpose()?;
        check_cancelled()?;
        let Some(remaining) = timeout.checked_sub(started.elapsed()) else {
            return Ok(Outcome {
                gate: gate.to_owned(),
                command: shown.join(" "),
                status: Status::TimedOut {
                    seconds: timeout.as_secs(),
                    open_pipe: false,
                },
                stdout: String::new(),
                stderr: String::new(),
                stdout_truncated: false,
                stderr_truncated: false,
            });
        };
        let output = run_scoped_command_with_input(&mut cmd, remaining, max_bytes, input, |e| {
            HachiError::io(&path, e)
        })?;
        let status = if output.timed_out {
            Status::TimedOut {
                seconds: timeout.as_secs(),
                open_pipe: output.stdout_pipe_timed_out || output.stderr_pipe_timed_out,
            }
        } else {
            Status::Exited(output.status.code())
        };
        Ok(Outcome {
            gate: gate.to_owned(),
            command: shown.join(" "),
            status,
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            stdout_truncated: output.stdout_truncated,
            stderr_truncated: output.stderr_truncated,
        })
    }
}

/// Execute the pinned `scripts/check_config.py` against the resolved stack.
pub fn run_check_config(
    resolved: &ResolvedStack,
    todo: bool,
    all: bool,
    binds: Option<&str>,
    offline_flag: bool,
) -> Result<GateOutput> {
    let request = ScriptRequest::Check(CheckOptions { todo, all, binds });
    let outcome = dispatch::run_script(
        &PinnedScripts(resolved),
        request,
        offline_flag,
        DEFAULT_TIMEOUT_SECS,
    )?;
    Ok(GateOutput::from_outcome(resolved, outcome))
}

/// Execute a pinned repository script with `HACHI_STACK_ROOT` set.
pub fn run_repo_script(
    resolved: &ResolvedStack,
    gate_name: &str,
    script_name: &str,
    extra_args: &[&str],
) -> Result<GateOutput> {
    let request = ScriptRequest::Repository {
        gate: gate_name,
        script: script_name,
        args: extra_args,
    };
    let outcome = dispatch::run_script(
        &PinnedScripts(resolved),
        request,
        false,
        DEFAULT_TIMEOUT_SECS,
    )?;
    Ok(GateOutput::from_outcome(resolved, outcome))
}

/// Dispatch a named gate. The host supplies its contract verification operations.
pub fn run_named_gate_with(
    resolved: &ResolvedStack,
    gate: &str,
    offline: bool,
    contracts: impl FnOnce(ContractGate) -> Result<(bool, String)>,
) -> Result<GateOutput> {
    let outcome = dispatch::run_named(
        &PinnedScripts(resolved),
        gate,
        offline,
        DEFAULT_TIMEOUT_SECS,
        contracts,
    )?;
    Ok(GateOutput::from_outcome(resolved, outcome))
}

/// Refuse a shell gate unless git identifies the project root as its work tree's top level, and
/// return that top level as git printed it.
///
/// The `repo-scripts/*.sh` gates change to `git rev-parse --show-toplevel` and inspect every
/// tracked file there. A project configured in a subdirectory of a larger repository would thus be
/// checked (or, for `rename`, rewritten) together with its sibling projects, and a project outside
/// any work tree has no tracked files to check at all, so the gate runs only when
/// `git rev-parse --show-toplevel` succeeds and names the project root itself. The gate's own
/// discovery is then kept below the directory holding it (see [`confine_git_discovery`]).
fn ensure_work_tree_is_the_project(resolved: &ResolvedStack, gate_name: &str) -> Result<PathBuf> {
    let mut cmd = Command::new("git");
    cmd.args(["rev-parse", "--show-toplevel"])
        .current_dir(&resolved.repo_root);
    isolate_gate_env(&mut cmd);
    let timeout = timeout_from_env(ENV_GIT_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS);
    let out = run_scoped_command(&mut cmd, timeout, MAX_OUTPUT_BYTES, |e| {
        HachiError::Git(format!(
            "failed to run git to check the scope of gate '{gate_name}': {e}"
        ))
    })?;
    if out.timed_out {
        return Err(HachiError::Git(format!(
            "git rev-parse timed out after {}s while checking the scope of gate '{gate_name}'",
            timeout.as_secs()
        )));
    }
    let project = fs::canonicalize(&resolved.repo_root)
        .map_err(|e| HachiError::io(&resolved.repo_root, e))?;
    if !out.status.success() {
        return Err(HachiError::GateScope(format!(
            "gate '{gate_name}' inspects the files git tracks, but git does not identify the project at '{}' as a work tree ({}: {}); run the gate in a git repository whose top level is the project, for example after `git init` there",
            project.display(),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let printed = parse_top_level(&out.stdout).ok_or_else(|| {
        HachiError::Git(format!(
            "git reported an unreadable work-tree top level for gate '{gate_name}'"
        ))
    })?;
    let top_level = fs::canonicalize(&printed).map_err(|e| HachiError::io(&printed, e))?;
    if top_level == project {
        return Ok(printed);
    }
    Err(HachiError::GateScope(format!(
        "gate '{gate_name}' inspects every tracked file of the git work tree at '{}', which is larger than the project at '{}'; refusing to run it over other projects (run the gate in a repository whose top level is the project, for example after `git init` there)",
        top_level.display(),
        project.display()
    )))
}

/// Keep git's repository discovery in the gate `cmd` at or below the project whose work-tree top
/// level git printed as `top_level` (see [`ensure_work_tree_is_the_project`]).
///
/// The gate finds its repository again by itself (`git rev-parse --show-toplevel`), after that
/// check. `GIT_CEILING_DIRECTORIES` names the directory holding the project, which git never
/// enters while it looks for a repository, so should the project's git metadata be moved or
/// removed in between, the gate's git fails instead of finding an enclosing repository and
/// inspecting (or rewriting) its other projects. Git still discovers the repository itself, with
/// its ownership checks (`safe.directory`), which pinning `GIT_DIR` would skip. The variable is a
/// list split at the platform's path separator, which no entry can escape, so a project whose
/// parent directory's path holds that separator is refused.
fn confine_git_discovery(cmd: &mut Command, top_level: &Path, gate_name: &str) -> Result<()> {
    let Some(parent) = top_level
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    else {
        // The project is a file system root: git has nowhere above it to look.
        return Ok(());
    };
    let separator = if cfg!(windows) { b';' } else { b':' };
    if parent.as_os_str().as_encoded_bytes().contains(&separator) {
        return Err(HachiError::GateScope(format!(
            "gate '{gate_name}' cannot keep git from searching above the project at '{}': the path of the directory holding it contains '{}', which GIT_CEILING_DIRECTORIES cannot express; move the project to a directory whose path does not",
            top_level.display(),
            char::from(separator)
        )));
    }
    cmd.env("GIT_CEILING_DIRECTORIES", parent);
    Ok(())
}

/// The path `git rev-parse --show-toplevel` printed: its output without exactly one line
/// terminator.
///
/// Only that terminator is removed, so a directory whose name itself ends in a newline or
/// carriage return keeps it; on Unix the path is taken from the raw bytes, which need not be
/// UTF-8. Git ends the line with `\n` (on Windows possibly `\r\n`, where no file name can hold a
/// carriage return). Output without a terminator, or naming nothing, is unreadable.
fn parse_top_level(stdout: &[u8]) -> Option<PathBuf> {
    let line = stdout.strip_suffix(b"\n")?;
    #[cfg(not(unix))]
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.is_empty() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(PathBuf::from(std::ffi::OsStr::from_bytes(line)))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(line).ok().map(PathBuf::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolation_preserves_injected_git_config_and_drops_repo_context() {
        let mut cmd = Command::new("git");
        cmd.env("GIT_DIR", "outer")
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "init.defaultObjectFormat")
            .env("GIT_CONFIG_VALUE_0", "sha256");
        isolate_gate_env(&mut cmd);
        let env = cmd.get_envs().collect::<std::collections::HashMap<_, _>>();
        let value = |name: &str| env[std::ffi::OsStr::new(name)].and_then(|v| v.to_str());
        assert_eq!(value("GIT_DIR"), None);
        assert_eq!(value("GIT_CONFIG_COUNT"), Some("1"));
        assert_eq!(value("GIT_CONFIG_KEY_0"), Some("init.defaultObjectFormat"));
        assert_eq!(value("GIT_CONFIG_VALUE_0"), Some("sha256"));
        assert_eq!(value("PYTHONDONTWRITEBYTECODE"), Some("1"));
    }

    #[test]
    fn exactly_one_line_terminator_is_removed_from_the_top_level() {
        assert_eq!(
            parse_top_level(b"/repo/app\n"),
            Some(PathBuf::from("/repo/app"))
        );
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            // A directory whose name ends in a newline or carriage return keeps it.
            assert_eq!(
                parse_top_level(b"/repo/app\n\n"),
                Some(PathBuf::from("/repo/app\n"))
            );
            assert_eq!(
                parse_top_level(b"/repo/app\r\n"),
                Some(PathBuf::from("/repo/app\r"))
            );
            // A name that is not UTF-8 is kept byte for byte.
            assert_eq!(
                parse_top_level(b"/repo/caf\xe9\n"),
                Some(PathBuf::from(std::ffi::OsStr::from_bytes(b"/repo/caf\xe9")))
            );
        }
        for unreadable in [&b"/repo/app"[..], b"\n", b""] {
            assert_eq!(parse_top_level(unreadable), None, "{unreadable:?}");
        }
    }

    #[test]
    fn git_discovery_is_kept_below_the_directory_holding_the_project() {
        let ceiling = |top_level: &str| {
            let mut cmd = Command::new("git");
            confine_git_discovery(&mut cmd, Path::new(top_level), "module-files").map(|()| {
                cmd.get_envs()
                    .find(|(key, _)| key.to_str() == Some("GIT_CEILING_DIRECTORIES"))
                    .and_then(|(_, value)| value.map(PathBuf::from))
            })
        };
        assert_eq!(
            ceiling("/work/project").expect("confined"),
            Some(PathBuf::from("/work"))
        );
        // A file system root has nothing above it.
        assert_eq!(ceiling("/").expect("nothing above"), None);
        #[cfg(unix)]
        {
            // The variable is split at ':', so a parent holding one cannot be named.
            let err = ceiling("/work:shared/project").expect_err("an inexpressible ceiling");
            assert!(matches!(err, HachiError::GateScope(_)), "{err}");
            // Only the directory above the project is named.
            assert_eq!(
                ceiling("/work/pro:ject").expect("confined"),
                Some(PathBuf::from("/work"))
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_gate_runs_the_bytes_it_checked_from_a_private_sealed_copy() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        use std::path::Path;
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;

        let root = std::env::temp_dir()
            .canonicalize()
            .expect("resolve the temporary directory")
            .join(format!("hachi-gate-seal-{}", std::process::id()));
        let stack = root.join("stack");
        let script = stack.join("scripts/check_config.py");
        fs::create_dir_all(script.parent().expect("parent")).expect("mkdir");
        let checked = b"print('checked')  # accepts --stack-root\n";
        fs::write(&script, checked).expect("write");
        let resolved = ResolvedStack::from_local(
            root.clone(),
            root.join(".code-generation-config"),
            None,
            shared_platform_infrastructure::dir::Dir::open(&stack).expect("open the stack"),
        );
        {
            let _scope = CancelScope::enter(Arc::new(AtomicBool::new(true)));
            assert!(matches!(
                run_check_config(&resolved, false, false, None, true),
                Err(HachiError::Cancelled)
            ));
            assert!(matches!(
                run_repo_script(&resolved, "boundaries", "missing.sh", &[]),
                Err(HachiError::Cancelled)
            ));
        }
        let (sealed, bytes) =
            SealedScript::seal(&resolved, "scripts", "check_config.py").expect("seal");
        assert_eq!(bytes, checked);
        assert_eq!(sealed.shown, script);
        assert_eq!(sealed.copy.path().file_name(), script.file_name());
        // Replacing the stack's script after the check changes nothing that runs.
        fs::write(&script, b"print('swapped')\n").expect("swap");
        assert_eq!(
            fs::read(sealed.copy.path()).expect("read the copy"),
            checked
        );
        let mode = |path: &Path| fs::metadata(path).expect("stat").permissions().mode() & 0o777;
        let dir = sealed
            .copy
            .path()
            .parent()
            .expect("copy directory")
            .to_owned();
        assert_eq!(mode(&dir), 0o700, "the copy's directory is private");
        assert_eq!(mode(sealed.copy.path()) & 0o222, 0, "the copy is read-only");
        drop(sealed);
        assert!(
            fs::symlink_metadata(&dir).is_err(),
            "the copy outlived its run"
        );

        // A symlinked, missing or oversized script is refused before anything is sealed.
        fs::remove_file(&script).expect("remove");
        let refused =
            |expected: &str| match SealedScript::seal(&resolved, "scripts", "check_config.py") {
                Err(err) => assert!(err.to_string().contains(expected), "{err}"),
                Ok(_) => panic!("sealed despite: {expected}"),
            };
        refused("missing check_config.py");
        symlink(root.join("elsewhere.py"), &script).expect("symlink");
        refused("symlink");
        fs::remove_file(&script).expect("remove");
        let oversized = fs::File::create(&script).expect("create");
        oversized.set_len(MAX_SCRIPT_BYTES + 1).expect("grow");
        refused("safety cap");
        fs::remove_dir_all(&root).expect("cleanup");
    }
}
