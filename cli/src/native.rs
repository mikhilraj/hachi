//! Native gates for current stacks and compatible script-era pins.
//! A supervised child runs one gate and cannot dispatch another CLI command.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hachi::error::{HachiError, Result};
use shared_digest_infrastructure::{Digest, Sha256};
mod configuration;

use shared_architecture_domain::gates::Operation;
use shared_repository_infrastructure::tracked::Index;

pub fn supports(name: &str, bytes: &[u8]) -> bool {
    [Operation::Check]
        .into_iter()
        .chain(Operation::REPOSITORY)
        .any(|op| op.script() == name && format!("{:x}", Sha256::digest(bytes)) == op.digest())
}

pub fn run(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let Some((file, stack)) = args.next().zip(args.next()) else {
        return ExitCode::from(2);
    };
    let Some(file) = file.to_str() else {
        return ExitCode::from(2);
    };
    let stack = PathBuf::from(stack);
    if !stack.is_absolute() {
        return ExitCode::from(2);
    }
    match dispatch(file, &stack, &args.collect::<Vec<_>>()) {
        Ok(code) => ExitCode::from(code),
        Err(err) => {
            eprintln!("{file}: {err}");
            ExitCode::from(2)
        }
    }
}

fn dispatch(file: &str, stack: &Path, args: &[OsString]) -> Result<u8> {
    let root = std::env::current_dir().map_err(|e| HachiError::io(".", e))?;
    match file {
        "check" | "check_config.py" => configuration::run(stack, args, file == "check"),
        "boundaries" | "check_boundaries.sh" if args.is_empty() => {
            let report = boundaries_infrastructure::repository::run_with_index(
                &root,
                stack,
                file == "boundaries",
                Index::Captured,
            )?;
            for message in &report.violations {
                println!(
                    "VIOLATION: {}",
                    message.replace('\n', "\\n").replace('\r', "\\r")
                );
            }
            if report.violations.is_empty() {
                println!("check-boundaries: OK");
                Ok(0)
            } else {
                println!("check-boundaries: {} violation(s)", report.violations.len());
                Ok(1)
            }
        }
        "module-files" | "check_module_files.sh" if args.is_empty() => {
            let issues =
                module_files_infrastructure::repository::run_with_index(&root, Index::Captured)?;
            if issues.is_empty() {
                println!("check_module_files: no violations");
                Ok(0)
            } else {
                for message in &issues {
                    println!("{message}");
                }
                eprintln!(
                    "check_module_files: {} violation(s); a module file only names its children (L-148)",
                    issues.len()
                );
                Ok(1)
            }
        }
        "rename" | "rename.sh" if args.is_empty() || args == ["--check"] => {
            let debug = std::env::var_os("RENAME_CHECK_DEBUG").is_some_and(|s| !s.is_empty());
            let report = rename_infrastructure::run_with_index(
                &root,
                stack,
                !args.is_empty(),
                debug,
                Index::Captured,
            )?;
            print!("{}", report.stdout);
            eprint!("{}", report.stderr);
            Ok(u8::try_from(report.code).unwrap_or(2))
        }
        _ => Err(HachiError::InvalidArgument(
            "invalid native gate or arguments".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared_architecture_domain::gates;

    #[test]
    fn current_stack_has_a_single_gate_source() {
        let stack = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let bytes = std::fs::read(stack.join(gates::PATH)).unwrap();
        assert!(gates::supported(&bytes));
        for op in [Operation::Check].into_iter().chain(Operation::REPOSITORY) {
            let folder = if op == Operation::Check {
                "scripts"
            } else {
                gates::DIRECTORY
            };
            assert!(!stack.join(folder).join(op.script()).exists());
            assert!(!supports(op.script(), &bytes));
            assert!(!supports(op.name(), &bytes));
        }
    }
}
