//! Pinned gate selection and command-line compatibility.

use std::ffi::OsString;
use std::path::Path;

pub use shared_architecture_domain::gates::{self, Operation};
use shared_kernel_domain::error::{HachiError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractGate {
    Verify,
    Drift,
}

impl ContractGate {
    pub fn name(self) -> &'static str {
        match self {
            Self::Verify => "contracts-verify",
            Self::Drift => "contracts-drift",
        }
    }

    pub fn command(self) -> &'static str {
        match self {
            Self::Verify => "hachi contracts verify --strict-pin",
            Self::Drift => "hachi contracts check-drift --strict-pin",
        }
    }
}

/// The named interface permits a fixed set of scripts, including check-only rename.
#[derive(Debug, PartialEq, Eq)]
pub enum NamedGate {
    Script(ScriptRequest<'static>),
    Contracts(ContractGate),
}

impl NamedGate {
    pub fn parse(gate: &str) -> Result<Self> {
        use ScriptRequest::{Check, Repository};
        match gate {
            "check" | "todo" => Ok(Self::Script(Check(CheckOptions {
                todo: gate == "todo",
                all: false,
                binds: None,
            }))),
            "boundaries" => Ok(Self::Script(Repository {
                gate: "boundaries",
                script: "check_boundaries.sh",
                args: &[],
            })),
            "module-files" => Ok(Self::Script(Repository {
                gate: "module-files",
                script: "check_module_files.sh",
                args: &[],
            })),
            "rename-check" => Ok(Self::Script(Repository {
                gate: "rename-check",
                script: "rename.sh",
                args: &["--check"],
            })),
            "contracts-verify" => Ok(Self::Contracts(ContractGate::Verify)),
            "contracts-drift" => Ok(Self::Contracts(ContractGate::Drift)),
            other => Err(HachiError::InvalidArgument(format!(
                "unknown gate '{other}'; expected one of: check, todo, boundaries, module-files, rename-check, contracts-verify, contracts-drift"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptRequest<'a> {
    Check(CheckOptions<'a>),
    Repository {
        gate: &'a str,
        script: &'a str,
        args: &'a [&'a str],
    },
}

impl<'a> ScriptRequest<'a> {
    /// A name alone must never authorize a different operation or a write.
    pub fn operation(self) -> Option<Operation> {
        match self {
            Self::Check(_) => Some(Operation::Check),
            Self::Repository { gate, script, args } => {
                let operation = Operation::REPOSITORY
                    .into_iter()
                    .find(|op| op.script() == script)?;
                let normal = gate == operation.name() && args.is_empty();
                let check =
                    operation == Operation::Rename && gate == "rename-check" && args == ["--check"];
                (normal || check).then_some(operation)
            }
        }
    }

    pub fn name(self) -> &'a str {
        match self {
            Self::Check(options) if options.todo => "todo",
            Self::Check(_) => "check",
            Self::Repository { gate, .. } => gate,
        }
    }

    /// A check or todo scans all declarations unless it is a binding query.
    pub fn default_timeout_secs(self, standard: u64) -> u64 {
        match self {
            Self::Check(CheckOptions { binds: None, .. }) => 600,
            _ => standard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckOptions<'a> {
    pub todo: bool,
    pub all: bool,
    pub binds: Option<&'a str>,
}

/// Only paths and the layout decision enter argument selection. They remain native OS strings.
#[derive(Clone, Copy)]
pub struct StackLayout<'a> {
    pub app: &'a Path,
    pub stack: &'a Path,
    pub cache_version: Option<&'a Path>,
    pub legacy_subtree: bool,
}

impl CheckOptions<'_> {
    pub fn native_arguments(self, layout: StackLayout<'_>) -> Vec<OsString> {
        let mut args = vec![
            "--config-root".into(),
            layout.app.into(),
            "--stack-root".into(),
            layout.stack.into(),
            "--app-root".into(),
            layout.app.into(),
        ];
        self.flags(&mut args);
        args
    }

    /// Derive compatibility from the exact bytes the interpreter will execute.
    pub fn arguments(self, layout: StackLayout<'_>, script: &[u8]) -> Result<Vec<OsString>> {
        let mut args: Vec<OsString> = vec!["--config-root".into()];
        if contains(script, b"--stack-root") {
            return Ok(self.native_arguments(layout));
        } else if let Some(cache) = layout.cache_version {
            args.extend([cache.into(), "--app-root".into(), layout.app.into()]);
        } else if layout.legacy_subtree {
            args.push(layout.app.into());
        } else if layout.stack.file_name().and_then(|n| n.to_str()) == Some("stack") {
            let parent = layout.stack.parent().ok_or_else(|| {
                HachiError::NotFound("stack root has no parent directory".to_string())
            })?;
            args.extend([parent.into(), "--app-root".into(), layout.app.into()]);
        } else {
            return Err(HachiError::InvalidManifest(format!(
                "stack at {} predates --stack-root and is not inside a 'stack/' parent directory",
                layout.stack.display()
            )));
        }
        self.flags(&mut args);
        Ok(args)
    }

    fn flags(self, args: &mut Vec<OsString>) {
        if self.todo {
            args.push("--todo".into());
        }
        if self.all {
            args.push("--all".into());
        }
        if let Some(target) = self.binds {
            args.push("--binds".into());
            args.push(target.into());
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_needle_is_found_anywhere_in_the_bytes() {
        assert!(contains(b"usage: --stack-root DIR", b"--stack-root"));
        assert!(!contains(b"--stack", b"--stack-root"));
        assert!(!contains(b"", b"--stack-root"));
    }

    #[test]
    fn arguments_prefer_supported_roots_then_cache_then_vendored_then_local_parent() {
        let options = CheckOptions {
            todo: true,
            all: true,
            binds: Some("my target"),
        };
        let mut layout = StackLayout {
            app: Path::new("app"),
            stack: Path::new("checkout/stack"),
            cache_version: Some(Path::new("cache")),
            legacy_subtree: true,
        };
        assert_eq!(
            options.arguments(layout, b"uses --stack-root").unwrap(),
            [
                "--config-root",
                "app",
                "--stack-root",
                "checkout/stack",
                "--app-root",
                "app",
                "--todo",
                "--all",
                "--binds",
                "my target"
            ]
        );
        let options = CheckOptions {
            todo: false,
            all: false,
            binds: None,
        };
        assert_eq!(
            options.arguments(layout, b"old").unwrap(),
            ["--config-root", "cache", "--app-root", "app"]
        );
        layout.cache_version = None;
        assert_eq!(
            options.arguments(layout, b"old").unwrap(),
            ["--config-root", "app"]
        );
        layout.legacy_subtree = false;
        assert_eq!(
            options.arguments(layout, b"old").unwrap(),
            ["--config-root", "checkout", "--app-root", "app"]
        );
        layout.stack = Path::new("unrelated");
        assert!(matches!(
            options.arguments(layout, b"old"),
            Err(HachiError::InvalidManifest(_))
        ));
    }

    #[test]
    fn only_full_scans_extend_the_standard_timeout() {
        for todo in [true, false] {
            let mut opts = CheckOptions {
                todo,
                all: false,
                binds: None,
            };
            assert_eq!(ScriptRequest::Check(opts).default_timeout_secs(120), 600);
            opts.binds = Some("target");
            assert_eq!(ScriptRequest::Check(opts).default_timeout_secs(120), 120);
        }
        let NamedGate::Script(rename) = NamedGate::parse("rename-check").unwrap() else {
            panic!("script")
        };
        assert_eq!(rename.default_timeout_secs(120), 120);
        assert!(matches!(
            rename,
            ScriptRequest::Repository {
                script: "rename.sh",
                args: ["--check"],
                ..
            }
        ));
    }
}
