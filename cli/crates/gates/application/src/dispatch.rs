//! Choose the pinned gate engine before launching a process.
use std::ffi::OsString;

use gates_domain::outcome::Outcome;
use gates_domain::request::{
    ContractGate, NamedGate, Operation, ScriptRequest, StackLayout, gates,
};
use shared_kernel_domain::error::{HachiError, Result};

pub enum Interpreter<S, P> {
    Python(S, P),
    Bash(S),
    Native { operation: Operation, current: bool },
}

pub struct Invocation<'a, S, P> {
    pub gate: &'a str,
    pub interpreter: Interpreter<S, P>,
    pub args: Vec<OsString>,
    pub default_timeout_secs: u64,
}

pub trait Runtime {
    type Sealed;
    type Python;

    fn layout(&self) -> StackLayout<'_>;
    /// True only for a valid native manifest and a capable executable.
    fn native_manifest(&self) -> Result<bool> {
        Ok(false)
    }
    fn seal(&self, folder: &str, name: &str) -> Result<(Self::Sealed, Vec<u8>)>;
    fn supports_native(&self, _name: &str, _bytes: &[u8]) -> bool {
        false
    }
    fn python(&self, offline: bool) -> Result<Self::Python>;
    fn execute(&self, invocation: Invocation<'_, Self::Sealed, Self::Python>) -> Result<Outcome>;
}

/// Current stacks dispatch fixed operations without an executable stack file.
/// For historical pins inspect the same bytes that the interpreter would run.
/// Engine selection is final, including on a validation failure or cancellation.
pub fn run_script<R: Runtime>(
    runtime: &R,
    request: ScriptRequest<'_>,
    offline: bool,
    standard_timeout_secs: u64,
) -> Result<Outcome> {
    let operation = request.operation();
    let repository_args = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
    let (interpreter, args) = if runtime.native_manifest()? {
        let operation = operation.ok_or_else(|| {
            HachiError::InvalidArgument(format!(
                "unsupported native gate or arguments for '{}'",
                request.name()
            ))
        })?;
        let args = match request {
            ScriptRequest::Check(options) => options.native_arguments(runtime.layout()),
            ScriptRequest::Repository { args, .. } => repository_args(args),
        };
        (
            Interpreter::Native {
                operation,
                current: true,
            },
            args,
        )
    } else {
        let (folder, name) = match request {
            ScriptRequest::Check(_) => ("scripts", Operation::Check.script()),
            ScriptRequest::Repository { script, .. } => (gates::DIRECTORY, script),
        };
        let (sealed, bytes) = runtime.seal(folder, name)?;
        let interpreter =
            if let Some(operation) = operation.filter(|_| runtime.supports_native(name, &bytes)) {
                Interpreter::Native {
                    operation,
                    current: false,
                }
            } else if matches!(request, ScriptRequest::Check(_)) {
                Interpreter::Python(sealed, runtime.python(offline)?)
            } else {
                Interpreter::Bash(sealed)
            };
        let args = match request {
            ScriptRequest::Check(options) => options.arguments(runtime.layout(), &bytes)?,
            ScriptRequest::Repository { args, .. } => repository_args(args),
        };
        (interpreter, args)
    };
    runtime.execute(Invocation {
        gate: request.name(),
        interpreter,
        args,
        default_timeout_secs: request.default_timeout_secs(standard_timeout_secs),
    })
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
            invocation: Invocation<'_, Self::Sealed, Self::Python>,
        ) -> Result<Outcome> {
            let Interpreter::Python(script, true) = invocation.interpreter else {
                panic!("expected python")
            };
            assert_eq!(script, "copy");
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
