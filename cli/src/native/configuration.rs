//! Compose two independent features. Only owned reports and snippets
//! survive the transition from configuration to declaration checking.
use configuration_application::Report;
use configuration_infrastructure::{checks, inventory::Inventory, options::Plan};
use configuration_presentation::{options as render, report};
use declarations_infrastructure::{self as declarations, Input};
use hachi::error::{HachiError, Result};
use shared_cli_presentation::CheckInvocation;
use std::{ffi::OsString, path::Path};

pub fn run(stack: &Path, args: &[OsString], current: bool) -> Result<u8> {
    let command = if current {
        "hachi check"
    } else {
        "check_config.py"
    };
    let args = CheckInvocation::parse_gate(args).map_err(HachiError::InvalidArgument)?;
    if args.stack_root != stack || !args.config_root.is_absolute() || !args.app_root.is_absolute() {
        return Err(HachiError::InvalidArgument(
            "invalid configuration roots".into(),
        ));
    }
    let app = &args.app_root;
    if !Inventory::has_project(app)? {
        let label = if *app == args.config_root {
            "a config"
        } else {
            "an app"
        };
        eprintln!(
            "{command}: {} is not {label} root (no config/project.toml)",
            app.display()
        );
        return Ok(2);
    }
    if let Some(target) = args.binds {
        let (code, out, err) =
            render::bindings(command, &target, Inventory::bindings(stack, app, &target));
        print!("{out}");
        eprint!("{err}");
        return Ok(code);
    }
    let inventory = Inventory::open(stack, app)?;
    let ctx = inventory.primary();
    let mut text = report::roots(command, &args.config_root, app, args.todo);
    let plan = if args.todo {
        match Plan::prepare(&ctx) {
            Ok(plan) => Some(plan),
            Err(errors) => {
                let (code, _, err) = render::todo(command, Err(errors), &[]);
                print!("{text}");
                eprint!("{err}");
                return Ok(code);
            }
        }
    } else {
        report::inventory(&mut text, checks::inventory(&ctx));
        None
    };
    let mut reports = checks::app(&ctx);
    drop(ctx);
    reports.push(inventory.examples(checks::app));
    let prepared = {
        let sources = inventory.declaration_sources();
        declarations::prepare(&Input {
            files: sources.files,
            toml: sources.toml,
            targets: &sources.targets,
        })
    };
    drop(inventory);
    let result = prepared.check(args.all);
    reports.push(Report {
        name: result.name,
        summary: result.summary,
        failures: result.failures,
        findings: result.findings,
        notes: result.notes,
        pending: Vec::new(),
    });
    let code = if let Some(plan) = plan {
        let (code, out, _) = render::todo(command, Ok(plan.finish(&reports)), &reports);
        text.push_str(&out);
        code
    } else {
        report::results(&mut text, &reports, args.all)
    };
    print!("{text}");
    Ok(code)
}
