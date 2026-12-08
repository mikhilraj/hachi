use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde::Serialize;

use crate::cache::is_offline;
use crate::error::{HachiError, Result};
use crate::pin::{ResolutionMode, ResolvedStack, read_regular_capped};
use crate::proc::{
    DEFAULT_TIMEOUT_SECS, ENV_GATE_TIMEOUT_SECS, ENV_GIT_TIMEOUT_SECS, MAX_OUTPUT_BYTES,
    clear_git_repo_env, run_command_bounded, timeout_from_env,
};
use crate::python::discover_python;
use crate::query::safe_join_under;

/// Environment variable passed to repo scripts so they read stack files from the resolved stack.
pub const ENV_STACK_ROOT: &str = "HACHI_STACK_ROOT";

const MAX_SCRIPT_INSPECT_BYTES: u64 = 2 * 1024 * 1024;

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

/// Execute `scripts/check_config.py` against `resolved`.
pub fn run_check_config(
    resolved: &ResolvedStack,
    todo: bool,
    all: bool,
    binds: Option<&str>,
    offline_flag: bool,
) -> Result<GateOutput> {
    let script = safe_join_under(&resolved.stack_root, "scripts/check_config.py")?;
    let meta = fs::symlink_metadata(&script).map_err(|_| {
        HachiError::NotFound(format!("missing check_config.py at {}", script.display()))
    })?;
    if meta.file_type().is_symlink() {
        return Err(HachiError::PathEscape(format!(
            "refusing to execute symlinked script {}",
            script.display()
        )));
    }
    if !meta.is_file() {
        return Err(HachiError::NotFound(format!(
            "missing check_config.py at {}",
            script.display()
        )));
    }
    if meta.len() > MAX_SCRIPT_INSPECT_BYTES {
        return Err(HachiError::InvalidManifest(format!(
            "check_config.py at {} exceeds {} byte safety cap",
            script.display(),
            MAX_SCRIPT_INSPECT_BYTES
        )));
    }

    let script_text = read_regular_capped(&script, MAX_SCRIPT_INSPECT_BYTES)?;
    let supports_stack_root = script_text.contains("--stack-root");
    let offline = is_offline(offline_flag);

    let runner = discover_python()?;
    let mut cmd = runner.command_for_script(&script, offline);
    cmd.current_dir(&resolved.repo_root);
    isolate_gate_env(&mut cmd);

    let mut args_display = vec![runner.display_label(offline), script.display().to_string()];
    if supports_stack_root {
        // Explicitly anchor --config-root to app_root so check_config.py never infers a parent
        // directory outside the repository or cache (C3).
        cmd.arg("--config-root")
            .arg(&resolved.app_root)
            .arg("--stack-root")
            .arg(&resolved.stack_root)
            .arg("--app-root")
            .arg(&resolved.app_root);
        args_display.extend([
            "--config-root".to_string(),
            resolved.app_root.display().to_string(),
            "--stack-root".to_string(),
            resolved.stack_root.display().to_string(),
            "--app-root".to_string(),
            resolved.app_root.display().to_string(),
        ]);
    } else if let Some(cache_ver_dir) = &resolved.cache_version_dir {
        // Backward compatibility for stack releases prior to `--stack-root` (e.g. v0.8.0):
        // the shared cache stores only `stack/` inside `<cache_ver_dir>/`.
        cmd.arg("--config-root")
            .arg(cache_ver_dir)
            .arg("--app-root")
            .arg(&resolved.app_root);
        args_display.extend([
            "--config-root".to_string(),
            cache_ver_dir.display().to_string(),
            "--app-root".to_string(),
            resolved.app_root.display().to_string(),
        ]);
    } else if resolved.mode == ResolutionMode::LegacySubtree {
        cmd.arg("--config-root").arg(&resolved.app_root);
        args_display.extend([
            "--config-root".to_string(),
            resolved.app_root.display().to_string(),
        ]);
    } else if resolved.stack_root.file_name().and_then(|n| n.to_str()) == Some("stack") {
        let parent = resolved.stack_root.parent().ok_or_else(|| {
            HachiError::NotFound("stack root has no parent directory".to_string())
        })?;
        cmd.arg("--config-root")
            .arg(parent)
            .arg("--app-root")
            .arg(&resolved.app_root);
        args_display.extend([
            "--config-root".to_string(),
            parent.display().to_string(),
            "--app-root".to_string(),
            resolved.app_root.display().to_string(),
        ]);
    } else {
        return Err(HachiError::InvalidManifest(format!(
            "stack at {} predates --stack-root and is not inside a 'stack/' parent directory",
            resolved.stack_root.display()
        )));
    }

    if todo {
        cmd.arg("--todo");
        args_display.push("--todo".to_string());
    }
    if all {
        cmd.arg("--all");
        args_display.push("--all".to_string());
    }
    if let Some(target_id) = binds {
        cmd.arg("--binds").arg(target_id);
        args_display.push("--binds".to_string());
        args_display.push(target_id.to_string());
    }

    let timeout = timeout_from_env(ENV_GATE_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS);
    let output = run_command_bounded(&mut cmd, timeout, MAX_OUTPUT_BYTES)
        .map_err(|e| HachiError::io(&script, e))?;
    let gate_name = if todo { "todo" } else { "check" };
    Ok(build_gate_output(
        gate_name,
        resolved,
        args_display.join(" "),
        output,
        timeout.as_secs(),
    ))
}

/// Execute one of the stack's `repo-scripts/*.sh` scripts with `HACHI_STACK_ROOT` set.
pub fn run_repo_script(
    resolved: &ResolvedStack,
    gate_name: &str,
    script_name: &str,
    extra_args: &[&str],
) -> Result<GateOutput> {
    let script = safe_join_under(&resolved.stack_root, &format!("repo-scripts/{script_name}"))?;
    let meta = fs::symlink_metadata(&script).map_err(|_| {
        HachiError::NotFound(format!("missing repo-script at {}", script.display()))
    })?;
    if meta.file_type().is_symlink() {
        return Err(HachiError::PathEscape(format!(
            "refusing to execute symlinked repo-script {}",
            script.display()
        )));
    }
    if !meta.is_file() {
        return Err(HachiError::NotFound(format!(
            "missing repo-script at {}",
            script.display()
        )));
    }

    ensure_work_tree_is_the_project(resolved, gate_name)?;

    let mut cmd = Command::new("bash");
    cmd.arg(&script)
        .args(extra_args)
        .current_dir(&resolved.repo_root)
        .env(ENV_STACK_ROOT, &resolved.stack_root);
    isolate_gate_env(&mut cmd);

    let timeout = timeout_from_env(ENV_GATE_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS);
    let output = run_command_bounded(&mut cmd, timeout, MAX_OUTPUT_BYTES)
        .map_err(|e| HachiError::io(&script, e))?;
    let mut cmd_parts = vec![
        format!("{ENV_STACK_ROOT}={}", resolved.stack_root.display()),
        "bash".to_string(),
        script.display().to_string(),
    ];
    cmd_parts.extend(extra_args.iter().map(|s| (*s).to_string()));

    Ok(build_gate_output(
        gate_name,
        resolved,
        cmd_parts.join(" "),
        output,
        timeout.as_secs(),
    ))
}

/// Refuse a shell gate unless git identifies the project root as its work tree's top level.
///
/// The `repo-scripts/*.sh` gates change to `git rev-parse --show-toplevel` and inspect every
/// tracked file there. A project configured in a subdirectory of a larger repository would thus be
/// checked (or, for `rename`, rewritten) together with its sibling projects, and a project outside
/// any work tree has no tracked files to check at all, so the gate runs only when
/// `git rev-parse --show-toplevel` succeeds and names the project root itself.
fn ensure_work_tree_is_the_project(resolved: &ResolvedStack, gate_name: &str) -> Result<()> {
    let mut cmd = Command::new("git");
    cmd.args(["rev-parse", "--show-toplevel"])
        .current_dir(&resolved.repo_root);
    isolate_gate_env(&mut cmd);
    let timeout = timeout_from_env(ENV_GIT_TIMEOUT_SECS, DEFAULT_TIMEOUT_SECS);
    let out = run_command_bounded(&mut cmd, timeout, MAX_OUTPUT_BYTES).map_err(|e| {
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
    let top_level = parse_top_level(&out.stdout).ok_or_else(|| {
        HachiError::Git(format!(
            "git reported an unreadable work-tree top level for gate '{gate_name}'"
        ))
    })?;
    let top_level = fs::canonicalize(&top_level).map_err(|e| HachiError::io(&top_level, e))?;
    if top_level == project {
        return Ok(());
    }
    Err(HachiError::GateScope(format!(
        "gate '{gate_name}' inspects every tracked file of the git work tree at '{}', which is larger than the project at '{}'; refusing to run it over other projects (run the gate in a repository whose top level is the project, for example after `git init` there)",
        top_level.display(),
        project.display()
    )))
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

fn build_gate_output(
    gate_name: &str,
    resolved: &ResolvedStack,
    command: String,
    output: crate::proc::BoundedOutput,
    timeout_secs: u64,
) -> GateOutput {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let exit_code = if output.timed_out {
        if !stderr.is_empty() && !stderr.ends_with('\n') {
            stderr.push('\n');
        }
        if output.stdout_pipe_timed_out || output.stderr_pipe_timed_out {
            stderr.push_str(&format!(
                "hachi: gate '{gate_name}' timed out after {timeout_secs}s (a detached process still holds its output open; output may be incomplete)\n"
            ));
        } else {
            stderr.push_str(&format!(
                "hachi: gate '{gate_name}' timed out after {timeout_secs}s\n"
            ));
        }
        124
    } else {
        output.status.code().unwrap_or(2)
    };
    let truncated = output.stdout_truncated || output.stderr_truncated;

    GateOutput {
        gate: gate_name.to_string(),
        passed: !output.timed_out && exit_code == 0,
        exit_code,
        stack_version: resolved.version.clone(),
        stack_root: resolved.stack_root.display().to_string(),
        command,
        stdout,
        stderr,
        stdout_truncated: output.stdout_truncated,
        stderr_truncated: output.stderr_truncated,
        truncated,
        timed_out: output.timed_out,
    }
}

/// Dispatch one of the five named MCP gates (`check`, `todo`, `boundaries`, `module-files`, `rename-check`).
pub fn run_named_gate(resolved: &ResolvedStack, gate: &str, offline: bool) -> Result<GateOutput> {
    match gate {
        "check" => run_check_config(resolved, false, false, None, offline),
        "todo" => run_check_config(resolved, true, false, None, offline),
        "boundaries" => run_repo_script(resolved, "boundaries", "check_boundaries.sh", &[]),
        "module-files" => run_repo_script(resolved, "module-files", "check_module_files.sh", &[]),
        "rename-check" => run_repo_script(resolved, "rename-check", "rename.sh", &["--check"]),
        other => Err(HachiError::InvalidArgument(format!(
            "unknown gate '{other}'; expected one of: check, todo, boundaries, module-files, rename-check"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
