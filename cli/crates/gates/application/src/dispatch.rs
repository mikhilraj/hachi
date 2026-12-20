//! Orchestrate script sealing, interpreter discovery and dispatch.

use std::ffi::OsString;

use gates_domain::outcome::Outcome;
use gates_domain::request::{ContractGate, NamedGate, ScriptRequest, StackLayout};
use shared_kernel_domain::error::Result;

pub enum Interpreter<P> {
    Python(P),
    Bash,
    Native { repository: bool },
}

pub struct Invocation<'a, P> {
    pub gate: &'a str,
    pub interpreter: Interpreter<P>,
    pub args: Vec<OsString>,
    pub default_timeout_secs: u64,
}

/// A sealed copy and the bytes used for compatibility checks belong to one invocation.
pub trait Runtime {
    type Sealed;
    type Python;

    fn layout(&self) -> StackLayout<'_>;
    fn seal(&self, folder: &str, name: &str) -> Result<(Self::Sealed, Vec<u8>)>;
    fn supports_native(&self, _name: &str, _bytes: &[u8]) -> bool {
        false
    }
    fn python(&self, offline: bool) -> Result<Self::Python>;
    fn execute(
        &self,
        script: Self::Sealed,
        invocation: Invocation<'_, Self::Python>,
    ) -> Result<Outcome>;
}

/// The pinned bytes select the engine once. A native failure is final.
/// For older or customized pins preserve interpreter discovery and diagnostics.
pub fn run_script<R: Runtime>(
    runtime: &R,
    request: ScriptRequest<'_>,
    offline: bool,
    standard_timeout_secs: u64,
) -> Result<Outcome> {
    let (script, interpreter, args) = match request {
        ScriptRequest::Check(options) => {
            let (sealed, bytes) = runtime.seal("scripts", "check_config.py")?;
            let interpreter = if runtime.supports_native("check_config.py", &bytes) {
                Interpreter::Native { repository: false }
            } else {
                Interpreter::Python(runtime.python(offline)?)
            };
            let args = options.arguments(runtime.layout(), &bytes)?;
            (sealed, interpreter, args)
        }
        ScriptRequest::Repository { script, args, .. } => {
            let (sealed, bytes) = runtime.seal("repo-scripts", script)?;
            let interpreter = if runtime.supports_native(script, &bytes) {
                Interpreter::Native { repository: true }
            } else {
                Interpreter::Bash
            };
            (
                sealed,
                interpreter,
                args.iter().map(OsString::from).collect(),
            )
        }
    };
    runtime.execute(
        script,
        Invocation {
            gate: request.name(),
            interpreter,
            args,
            default_timeout_secs: request.default_timeout_secs(standard_timeout_secs),
        },
    )
}

/// Contracts are owned by the host and never need an interpreter or script.
pub fn run_named<R: Runtime>(
    runtime: &R,
    name: &str,
    offline: bool,
    standard_timeout_secs: u64,
    contracts: impl FnOnce(ContractGate) -> Result<(bool, String)>,
) -> Result<Outcome> {
    match NamedGate::parse(name)? {
        NamedGate::Script(request) => run_script(runtime, request, offline, standard_timeout_secs),
        NamedGate::Contracts(kind) => {
            let (passed, report) = contracts(kind)?;
            Ok(Outcome::contracts(kind, passed, report))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gates_domain::outcome::Status;
    use shared_kernel_domain::error::HachiError;

    use super::*;

    struct CheckRuntime;

    impl Runtime for CheckRuntime {
        type Sealed = &'static str;
        type Python = bool;

        fn layout(&self) -> StackLayout<'_> {
            StackLayout {
                app: Path::new("app"),
                stack: Path::new("checkout"),
                cache_version: None,
                legacy_subtree: false,
            }
        }

        fn seal(&self, folder: &str, name: &str) -> Result<(Self::Sealed, Vec<u8>)> {
            assert_eq!((folder, name), ("scripts", "check_config.py"));
            Ok(("copy", b"--stack-root".to_vec()))
        }

        fn python(&self, offline: bool) -> Result<Self::Python> {
            Ok(offline)
        }

        fn execute(
            &self,
            script: Self::Sealed,
            invocation: Invocation<'_, Self::Python>,
        ) -> Result<Outcome> {
            assert_eq!(script, "copy");
            assert!(matches!(invocation.interpreter, Interpreter::Python(true)));
            assert_eq!(
                invocation.args,
                [
                    "--config-root",
                    "app",
                    "--stack-root",
                    "checkout",
                    "--app-root",
                    "app",
                    "--todo"
                ]
            );
            assert_eq!(invocation.default_timeout_secs, 600);
            Ok(Outcome {
                gate: invocation.gate.into(),
                command: script.into(),
                status: Status::Exited(Some(0)),
                stdout: String::new(),
                stderr: String::new(),
                stdout_truncated: false,
                stderr_truncated: false,
            })
        }
    }

    #[test]
    fn todo_uses_the_sealed_bytes_and_forwards_offline_mode() {
        let out = run_named(&CheckRuntime, "todo", true, 120, |_| {
            panic!("not a contract gate")
        })
        .unwrap();
        assert_eq!(out.gate, "todo");
        assert!(out.passed());
    }

    #[test]
    fn contracts_and_unknown_gates_do_not_run_scripts() {
        for (name, kind) in [
            ("contracts-verify", ContractGate::Verify),
            ("contracts-drift", ContractGate::Drift),
        ] {
            let out = run_named(&CheckRuntime, name, false, 120, |gate| {
                assert_eq!(gate, kind);
                Ok((false, "report".into()))
            })
            .unwrap();
            assert_eq!(out.gate, name);
            assert_eq!(out.command, kind.command());
            assert_eq!(out.stdout, "report");
            assert_eq!(out.exit_code(), 1);
            assert!(!out.passed());
        }
        assert!(matches!(
            run_named(&CheckRuntime, "rename", false, 120, |_| panic!(
                "unknown gate"
            )),
            Err(HachiError::InvalidArgument(_))
        ));
    }
}
