//! Workspace-only maintenance commands. No installed consumer command
//! dispatches to these generators.
use std::{env, path::PathBuf, process::ExitCode};
use structures_application::generate::{Result, generate};
use structures_domain::maps::OUTPUT;
use structures_infrastructure::{preview::serve, stack::Stack};

const HELP: &str = "Usage: hachi-devtools structures [--check] --stack-root PATH\n       hachi-devtools serve --stack-root PATH";

fn run() -> Result<u8> {
    let mut args = env::args_os().skip(1);
    let action = args.next();
    let preview = match action.as_deref().and_then(|a| a.to_str()) {
        Some("structures") => false,
        Some("serve") => true,
        Some("--help" | "-h") => {
            println!("{HELP}");
            return Ok(0);
        }
        _ => return Err(HELP.into()),
    };
    let mut check = false;
    let mut root = None;
    while let Some(arg) = args.next() {
        if arg == "--check" && !preview && !check {
            check = true;
        } else if arg == "--stack-root" && root.is_none() {
            root = Some(PathBuf::from(args.next().ok_or(HELP)?));
        } else {
            return Err(HELP.into());
        }
    }
    let path = root.ok_or(HELP)?;
    let stack = Stack::open(&path)?;
    if preview {
        serve(&stack)?;
        return Ok(0);
    }
    let report = generate(&stack, check)?;
    for (name, bytes) in &report.changed {
        println!(
            "{} {OUTPUT}/{name} ({bytes} bytes)",
            if check { "stale" } else { "wrote" }
        );
    }
    println!(
        "{} pages, {} source files, {} changed",
        report.pages,
        report.paths,
        report.changed.len()
    );
    Ok(u8::from(check && !report.changed.is_empty()))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("hachi-devtools: {error}");
            ExitCode::from(2)
        }
    }
}
