//! CLI command composition and reporting. Stack transactions own filesystem changes.
use crate::cache::{resolve_stack, working_tree_sha256};
use crate::error::{HachiError, Result};
use crate::gates::{GateOutput, run_check_config, run_repo_script};
use crate::pin::{discover_repo_root, redact_repo_url};
pub use shared_stack_domain::release::extract_upgrade_notes;
pub use shared_stack_infrastructure::initialization::default_init_version;
use shared_stack_infrastructure::{
    initialization::{Initialization, initialize},
    upgrade::upgrade,
};
use std::io::{self, Write};
use std::path::Path;

/// Initialize `hachi.toml` and starter `config/` + `product/` templates.
pub fn cmd_init(
    repo_dir: &Path,
    version: Option<String>,
    repo_url: Option<String>,
    force: bool,
    offline: bool,
) -> Result<i32> {
    let Initialization {
        manifest: manifest_shown,
        pin,
        copied_files,
        skipped_files,
        warnings,
    } = initialize(repo_dir, version, repo_url, force, offline)?;
    write_marker_problems(&mut io::stderr(), &warnings);

    // A closed output pipe must not turn a committed initialization into a failure.
    let mut stdout = io::stdout();
    let _ = writeln!(stdout, "Initialized {}", manifest_shown.display());
    let _ = writeln!(stdout, "  repo:    {}", redact_repo_url(&pin.repo));
    let _ = writeln!(stdout, "  version: {}", pin.version);
    if let Some(sha) = &pin.sha256 {
        let _ = writeln!(stdout, "  sha256:  {sha}");
    }
    let _ = writeln!(
        stdout,
        "  templates: {copied_files} file(s) copied, {skipped_files} existing file(s) preserved"
    );
    let _ = writeln!(stdout);
    let _ = writeln!(stdout, "Next steps:");
    let _ = writeln!(
        stdout,
        "  1. Run `hachi check --todo` and complete each onboarding step."
    );
    let _ = writeln!(
        stdout,
        "  2. Run `hachi boundaries`, `hachi module-files`, and `hachi rename --check`."
    );
    Ok(0)
}

/// Marker diagnostics are best effort. A broken pipe cannot undo a committed pin.
fn write_marker_problems(out: &mut dyn Write, problems: &[String]) {
    for problem in problems {
        let _ = writeln!(
            out,
            "hachi: warning: the initialization marker could not be removed: {problem}"
        );
    }
}

/// Display the same local policy or findings that the MCP tool returns.
pub fn cmd_check_commits(
    repo: &Path,
    guidelines: bool,
    message: Option<&str>,
    base: Option<&str>,
    count: u64,
    format: &str,
) -> Result<i32> {
    let root = discover_repo_root(repo)?;
    let result = crate::commits::check(&root, guidelines, message, base, count)?;
    write_output(&mut io::stdout().lock(), "stdout", |out| {
        if format == "json" {
            writeln!(out, "{result}")?;
        } else if guidelines {
            let rules = &result["guidelines"];
            writeln!(out, "Conventional Commits")?;
            for (key, value) in rules.as_object().unwrap() {
                if let Some(text) = value.as_str() {
                    writeln!(out, "{key} = {text}")?;
                } else {
                    writeln!(out, "{key} = {value}")?;
                }
            }
        } else {
            let violations = result["violations"].as_array().unwrap();
            for v in violations {
                writeln!(
                    out,
                    "{}  {}",
                    v["commit"].as_str().unwrap_or("message"),
                    v["message"].as_str().unwrap()
                )?;
            }
            writeln!(
                out,
                "Checked {} commit messages, {} violations",
                result["checked"],
                violations.len()
            )?;
        }
        Ok(())
    })?;
    Ok(i32::from(result["valid"] == false))
}

/// Export a product tree, or print the same report without publishing it.
pub fn cmd_export(options: crate::export::Export) -> Result<i32> {
    let report = options.run()?;
    writeln!(io::stdout().lock(), "{report}").map_err(|e| HachiError::io("stdout", e))?;
    Ok(0)
}

/// Ensure the pinned stack version is cached locally (and print cache path + tree SHA-256).
pub fn cmd_fetch(
    repo_dir: &Path,
    offline: bool,
    print_sha256: bool,
    print_root: bool,
) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;

    if print_root {
        write_fetch_root(&mut io::stdout().lock(), &resolved.stack_root)?;
        return Ok(0);
    }

    let sha = match &resolved.sha256 {
        Some(existing) => existing.clone(),
        None => working_tree_sha256(resolved.stack_dir())?,
    };

    let output = if print_sha256 {
        sha
    } else {
        format!(
            "Stack ready ({:?}):\n  version: {}\n  root:    {}\n  sha256:  {sha}",
            resolved.mode,
            resolved.version,
            resolved.stack_root.display()
        )
    };
    write_fetch_line(&mut io::stdout().lock(), output.as_bytes())?;
    Ok(0)
}

fn write_fetch_root(out: &mut dyn Write, path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        write_fetch_line(out, path.as_os_str().as_bytes())
    }
    #[cfg(not(unix))]
    write_fetch_line(out, path.to_string_lossy().as_bytes())
}

fn write_fetch_line(out: &mut dyn Write, bytes: &[u8]) -> Result<()> {
    write_output(out, "stdout", |out| {
        out.write_all(bytes)?;
        out.write_all(b"\n")
    })
}

fn write_output(
    out: &mut dyn Write,
    stream: &str,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<()> {
    match write(out).and_then(|()| out.flush()) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(err) => Err(HachiError::io(stream, err)),
    }
}

/// Run the resolved configuration gate against the consumer.
pub fn cmd_check(
    repo_dir: &Path,
    todo: bool,
    all: bool,
    binds: Option<&str>,
    offline: bool,
) -> Result<i32> {
    check_configuration(repo_dir, todo, all, binds, offline, None)
}

pub fn check_configuration(
    repo_dir: &Path,
    todo: bool,
    all: bool,
    binds: Option<&str>,
    offline: bool,
    example: Option<&str>,
) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let mut resolved = resolve_stack(&repo_root, offline)?;
    if let Some(name) = example {
        resolved.select_example(name)?;
    }
    let out = run_check_config(&resolved, todo, all, binds, offline)?;
    emit_gate_output(&out)
}

/// Check tracked dependency and ownership boundaries with the pinned engine.
pub fn cmd_boundaries(repo_dir: &Path, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let out = run_repo_script(&resolved, "boundaries", "check_boundaries.sh", &[])?;
    emit_gate_output(&out)
}

/// Check module structure with the pinned engine.
pub fn cmd_module_files(repo_dir: &Path, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let out = run_repo_script(&resolved, "module-files", "check_module_files.sh", &[])?;
    emit_gate_output(&out)
}

/// Inspect the identity plan or check for remaining names with the pinned engine.
pub fn cmd_rename(repo_dir: &Path, check: bool, offline: bool) -> Result<i32> {
    let repo_root = discover_repo_root(repo_dir)?;
    let resolved = resolve_stack(&repo_root, offline)?;
    let args: &[&str] = if check { &["--check"] } else { &[] };
    let gate = if check { "rename-check" } else { "rename" };
    let out = run_repo_script(&resolved, gate, "rename.sh", args)?;
    emit_gate_output(&out)
}

/// Upgrade `hachi.toml` to `target_version`, print upgrade notes, and run `--todo`.
///
/// The optional check consumes the same verified entry that supplied the upgrade.
pub fn cmd_upgrade(
    repo_dir: &Path,
    target_version: &str,
    explicit_sha256: Option<&str>,
    no_check: bool,
    offline: bool,
) -> Result<i32> {
    let result = upgrade(repo_dir, target_version, explicit_sha256, offline)?;
    let new_pin = result.pin();
    let notes = result.sections.as_deref().unwrap_or_default();

    // Keep running the requested check even if the reader stops during the upgrade notes.
    let mut stdout = io::stdout();
    let _ = writeln!(
        stdout,
        "Upgraded {} from {} to {}",
        result.manifest.display(),
        result.previous_ref,
        new_pin.version
    );
    if let Some(sha) = &new_pin.sha256 {
        let _ = writeln!(stdout, "  sha256: {sha}");
    }

    // An unknown previous version is disclosed whether or not any section is listed: the
    // notes could not be narrowed to it.
    if result.previous_version.is_none() {
        let coverage = match (&result.sections, notes.is_empty()) {
            (None, _) => "the new stack has no readable STACK.md to take upgrade notes from",
            (Some(_), true) => "no STACK.md upgrade section can apply",
            (Some(_), false) => "every upgrade section that may apply is listed",
        };
        let _ = writeln!(stdout);
        let _ = writeln!(
            stdout,
            "note: the stack version behind the previous pin '{}' could not be determined; {coverage}.",
            result.previous_ref
        );
    }
    if !notes.is_empty() {
        let from_label = result
            .previous_version
            .map_or_else(|| result.previous_ref.clone(), |v| v.to_string());
        let to_label = result
            .new_version
            .map_or_else(|| new_pin.version.clone(), |v| v.to_string());
        let _ = writeln!(stdout);
        let _ = writeln!(
            stdout,
            "=== STACK.md upgrade notes ({from_label} -> {to_label}) ==="
        );
        for section in notes {
            let _ = writeln!(stdout);
            let _ = writeln!(stdout, "{section}");
        }
        let _ = writeln!(stdout);
        let _ = writeln!(stdout, "=== end upgrade notes ===");
    }

    if no_check {
        return Ok(0);
    }

    let _ = writeln!(stdout);
    // The verified entry's lease is kept until the check has run over it.
    let resolved = result.into_stack()?;
    let out = run_check_config(&resolved, true, false, None, offline)?;
    emit_gate_output(&out)
}

fn emit_gate_output(out: &GateOutput) -> Result<i32> {
    // Still deliver the gate's diagnostics if stdout fails.
    let stdout = write_output(&mut io::stdout().lock(), "stdout", |stream| {
        stream.write_all(out.stdout.as_bytes())
    });
    write_output(&mut io::stderr().lock(), "stderr", |stderr| {
        stderr.write_all(out.stderr.as_bytes())?;
        if !out.stdout_truncated && !out.stderr_truncated {
            return Ok(());
        }
        if !out.stderr.is_empty() && !out.stderr.ends_with('\n') {
            writeln!(stderr)?;
        }
        let which = match (out.stdout_truncated, out.stderr_truncated) {
            (true, true) => "stdout and stderr",
            (true, false) => "stdout",
            (false, true) => "stderr",
            (false, false) => unreachable!(),
        };
        writeln!(
            stderr,
            "hachi: warning: gate '{}' {which} output exceeded capture limit and was truncated",
            out.gate
        )
    })?;
    stdout?;
    Ok(out.exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::path::PathBuf;

    #[cfg(unix)]
    #[test]
    fn fetch_root_preserves_non_utf8_path_bytes() {
        use std::os::unix::ffi::OsStringExt;

        let path = PathBuf::from(std::ffi::OsString::from_vec(b"/stack-\xff".to_vec()));
        let mut output = Vec::new();
        write_fetch_root(&mut output, &path).expect("write path");
        assert_eq!(output, b"/stack-\xff\n");
    }

    #[test]
    fn fetch_ignores_only_broken_pipes() {
        struct FailingOutput(io::ErrorKind);

        impl Write for FailingOutput {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                match self.0 {
                    io::ErrorKind::WriteZero => Ok(0),
                    kind => Err(kind.into()),
                }
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        write_fetch_line(&mut FailingOutput(io::ErrorKind::BrokenPipe), b"output")
            .expect("closed pipe");
        for kind in [io::ErrorKind::Other, io::ErrorKind::WriteZero] {
            let err = write_fetch_line(&mut FailingOutput(kind), b"output").expect_err("write");
            assert!(matches!(err, HachiError::Io { source, .. } if source.kind() == kind));
        }
    }

    #[test]
    fn marker_warnings_are_best_effort_after_a_committed_init() {
        struct ClosedStderr;
        impl Write for ClosedStderr {
            fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
        }

        let warnings = vec!["first".to_string(), "second".to_string()];
        write_marker_problems(&mut ClosedStderr, &warnings);
        let mut output = Vec::new();
        write_marker_problems(&mut output, &warnings);
        assert_eq!(
            String::from_utf8(output).unwrap(),
            concat!(
                "hachi: warning: the initialization marker could not be removed: first\n",
                "hachi: warning: the initialization marker could not be removed: second\n",
            )
        );
    }
}
