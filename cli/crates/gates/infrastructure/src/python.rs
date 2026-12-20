use std::env;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use shared_kernel_domain::error::{HachiError, Result};
use shared_platform_infrastructure::proc::{run_command_bounded, run_command_bounded_cancellable};
use shared_stack_infrastructure::pin::absolutize_path;

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_MAX_BYTES: usize = 8 * 1024;

/// Environment variable allowing explicit selection of the Python >= 3.11 interpreter.
pub const ENV_PYTHON: &str = "HACHI_PYTHON";

/// Discovered Python >= 3.11 runner for `scripts/check_config.py`.
#[derive(Debug, Clone)]
pub enum PythonRunner {
    Direct(PathBuf),
    Uv(PathBuf),
}

impl PythonRunner {
    /// Construct a `Command` ready to execute a Python script with bytecode writing disabled.
    ///
    /// When `offline` is true and `uv` is used as a fallback, passes `--offline` and
    /// `--no-python-downloads` so `uv` fails closed without network access.
    pub fn command_for_script(&self, script: &std::path::Path, offline: bool) -> Command {
        let mut cmd = match self {
            PythonRunner::Direct(bin) => {
                let mut c = Command::new(bin);
                c.arg(script);
                c
            }
            PythonRunner::Uv(uv_bin) => {
                let mut c = Command::new(uv_bin);
                c.arg("run").arg("--no-project");
                if offline {
                    c.arg("--offline").arg("--no-python-downloads");
                }
                c.args(["--python", ">=3.11", "python"]).arg(script);
                c
            }
        };
        cmd.env("PYTHONDONTWRITEBYTECODE", "1");
        cmd
    }

    pub fn display_label(&self, offline: bool) -> String {
        match self {
            PythonRunner::Direct(bin) => bin.display().to_string(),
            PythonRunner::Uv(uv_bin) => {
                if offline {
                    format!(
                        "{} run --no-project --offline --no-python-downloads --python >=3.11 python",
                        uv_bin.display()
                    )
                } else {
                    format!(
                        "{} run --no-project --python >=3.11 python",
                        uv_bin.display()
                    )
                }
            }
        }
    }
}

/// Auto-discover a Python >= 3.11 interpreter (or `uv` fallback).
pub fn discover_python() -> Result<PythonRunner> {
    discover_python_cancellable(None)
}

pub(crate) fn discover_python_cancellable(cancel: Option<&AtomicBool>) -> Result<PythonRunner> {
    if let Ok(explicit) = env::var(ENV_PYTHON) {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            let path = explicit_interpreter_path(trimmed)?;
            if probe_python_311(&path, cancel)? {
                return Ok(PythonRunner::Direct(path));
            }
            return Err(HachiError::PythonNotFound(format!(
                "{ENV_PYTHON}='{trimmed}' is not an executable Python >= 3.11 interpreter"
            )));
        }
    }

    let candidates = [
        "python3.15",
        "python3.14",
        "python3.13",
        "python3.12",
        "python3.11",
        "/opt/homebrew/bin/python3",
        "/usr/local/bin/python3",
        "python3",
    ];

    for cand in candidates {
        let path = PathBuf::from(cand);
        if probe_python_311(&path, cancel)? {
            return Ok(PythonRunner::Direct(path));
        }
    }

    for uv_cand in ["uv", "/opt/homebrew/bin/uv", "/usr/local/bin/uv"] {
        let uv_path = PathBuf::from(uv_cand);
        let mut cmd = Command::new(&uv_path);
        cmd.arg("--version");
        if probe(&mut cmd, cancel)? {
            return Ok(PythonRunner::Uv(uv_path));
        }
    }

    Err(HachiError::PythonNotFound(
        "no Python >= 3.11 interpreter or `uv` found on PATH; install Python 3.11+ or set HACHI_PYTHON"
            .to_string(),
    ))
}

/// The interpreter path for an explicit `HACHI_PYTHON` value.
///
/// A relative path with a directory component (`.venv/bin/python`) is anchored to the current
/// directory now, because the gate later runs from the consumer repository root, where the same
/// relative path would name a different file or none. It is not canonicalized: a virtual
/// environment is identified by the path of its `python` symlink. A bare command name stays a
/// `PATH` lookup.
fn explicit_interpreter_path(raw: &str) -> Result<PathBuf> {
    let path = PathBuf::from(raw);
    if path.is_relative() && path.components().count() > 1 {
        absolutize_path(&path)
    } else {
        Ok(path)
    }
}

fn probe_python_311(candidate: &PathBuf, cancel: Option<&AtomicBool>) -> Result<bool> {
    let mut cmd = Command::new(candidate);
    cmd.args([
        "-c",
        "import sys; sys.exit(0 if sys.version_info >= (3, 11) else 1)",
    ])
    .env("PYTHONDONTWRITEBYTECODE", "1");
    probe(&mut cmd, cancel)
}

fn probe(cmd: &mut Command, cancel: Option<&AtomicBool>) -> Result<bool> {
    let result = match cancel {
        Some(flag) if flag.load(Ordering::SeqCst) => return Err(HachiError::Cancelled),
        Some(flag) => run_command_bounded_cancellable(cmd, PROBE_TIMEOUT, PROBE_MAX_BYTES, flag),
        None => run_command_bounded(cmd, PROBE_TIMEOUT, PROBE_MAX_BYTES),
    };
    if cancel.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
        return Err(HachiError::Cancelled);
    }
    Ok(result.is_ok_and(|out| !out.timed_out && out.status.success()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uv_disables_network_and_interpreter_downloads() {
        let uv = PythonRunner::Uv("uv".into());
        let script = std::path::Path::new("private copy.py");
        let command = uv.command_for_script(script, true);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(
            args,
            [
                "run",
                "--no-project",
                "--offline",
                "--no-python-downloads",
                "--python",
                ">=3.11",
                "python",
                "private copy.py"
            ]
        );
        assert_eq!(
            uv.display_label(true),
            "uv run --no-project --offline --no-python-downloads --python >=3.11 python"
        );
    }
}
