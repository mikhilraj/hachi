//! Bind built-in readers to the exact pinned script revisions they implement.
//! A supervised child runs one gate and cannot dispatch another CLI command.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hachi::error::{HachiError, Result};
use shared_digest_infrastructure::{Digest, Sha256};
mod configuration;

const PINS: &[(&str, &str)] = &[
    (
        "check_config.py",
        "7d9e62dd73fc626e536c1ee8e37bdf8064c6c3f2e02255600c4ca183c744e50a",
    ),
    (
        "check_boundaries.sh",
        "17790d032a4aaabef64f90d68f419182e01c275a66fa3828f17b7ddbdde4193b",
    ),
    (
        "check_module_files.sh",
        "0f166ae837014434874f1dca08eafabf9f3dc0039b0259ded0bdc2d5e7b09448",
    ),
    (
        "rename.sh",
        "883e0aec244e2db7abec7971a52b3b23dff2852b00cf3cf0598bc272b819f0f6",
    ),
];

pub fn supports(name: &str, bytes: &[u8]) -> bool {
    PINS.iter()
        .any(|&(file, digest)| name == file && format!("{:x}", Sha256::digest(bytes)) == digest)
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
        "check_config.py" => configuration::run(stack, args),
        "check_boundaries.sh" if args.is_empty() => {
            let report = boundaries_infrastructure::repository::run(&root, stack)?;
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
        "check_module_files.sh" if args.is_empty() => {
            let issues = module_files_infrastructure::repository::run(&root)?;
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
        "rename.sh" if args.is_empty() || args == ["--check"] => {
            let debug = std::env::var_os("RENAME_CHECK_DEBUG").is_some_and(|s| !s.is_empty());
            let report = rename_infrastructure::run(&root, stack, !args.is_empty(), debug)?;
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
    #[test]
    fn supported_pins_match_the_tree_and_reject_modified_or_misnamed_sources() {
        for &(name, _) in PINS {
            let folder = if name.ends_with(".py") {
                "scripts"
            } else {
                "repo-scripts"
            };
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(folder)
                .join(name);
            let mut bytes = std::fs::read(path).unwrap();
            assert!(
                supports(name, &bytes),
                "{name} changed. Verify parity before registering its new fingerprint."
            );
            assert!(!supports("other", &bytes));
            bytes.push(b' ');
            assert!(!supports(name, &bytes));
        }
    }
}
