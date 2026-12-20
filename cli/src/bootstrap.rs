//! Connect each parsed command to the local stack, repository and service adapters.
use hachi::error::{HachiError, Result};
use hachi::{cache, commands, mcp};
use shared_cli_presentation::{BlocksAction, Cli, Command, ContractsAction, print_line};
use shared_serialization_infrastructure::{serde, serde_json};

pub fn dispatch(cli: Cli) -> Result<i32> {
    let offline = cache::is_offline(cli.offline);
    match cli.command {
        Command::Init {
            version,
            repo,
            force,
        } => commands::cmd_init(&cli.repo_dir, version, repo, force, offline),
        Command::Export {
            output,
            git_init,
            tag,
            author_name,
            author_email,
            dry_run,
        } => commands::cmd_export(hachi::export::Export {
            repo_dir: cli.repo_dir,
            output_dir: output,
            git_init,
            tag,
            author_name,
            author_email,
            approve: !dry_run,
        }),
        Command::Fetch {
            print_sha256,
            print_root,
        } => commands::cmd_fetch(&cli.repo_dir, offline, print_sha256, print_root),
        Command::Check {
            todo,
            all,
            binds,
            example,
        } => commands::check_configuration(
            &cli.repo_dir,
            todo,
            all,
            binds.as_deref(),
            offline,
            example.as_deref(),
        ),
        Command::CheckCommits {
            guidelines,
            message,
            base,
            count,
            format,
        } => commands::cmd_check_commits(
            &cli.repo_dir,
            guidelines,
            message.as_deref(),
            base.as_deref(),
            count,
            &format,
        ),
        Command::Boundaries => commands::cmd_boundaries(&cli.repo_dir, offline),
        Command::ModuleFiles => commands::cmd_module_files(&cli.repo_dir, offline),
        Command::Rename { check } => commands::cmd_rename(&cli.repo_dir, check, offline),
        Command::Upgrade {
            version,
            sha256,
            no_check,
        } => commands::cmd_upgrade(
            &cli.repo_dir,
            &version,
            sha256.as_deref(),
            no_check,
            offline,
        ),
        Command::Audit {
            scope,
            target,
            module,
            feature,
            paths,
            from,
            to,
            format,
            fail_on,
        } => {
            let args = serde_json::json!({"scope":scope,"target":target,"module":module,"feature":feature,"paths":paths,"from":from,"to":to});
            hachi::graph::audit_cli(
                &cli.repo_dir,
                args.as_object().unwrap().clone(),
                &format,
                &fail_on,
            )
        }
        Command::Blocks { action } => run_blocks_action(&cli.repo_dir, offline, action),
        Command::Contracts { action } => run_contracts_action(&cli.repo_dir, offline, action),
        Command::Expand {
            ids,
            snapshot,
            max_bytes,
        } => hachi::query::expand_sections(&cli.repo_dir, &ids, snapshot.as_deref(), max_bytes)
            .and_then(|out| display(out, true)),
        Command::Mcp => mcp::serve_stdio(offline).map(|()| 0),
    }
}

fn display(output: String, ok: bool) -> Result<i32> {
    print_line(&output).map_err(|e| HachiError::io("stdout", e))?;
    Ok(i32::from(!ok))
}

fn display_report(report: &impl serde::Serialize, ok: bool) -> Result<i32> {
    let output = serde_json::to_string_pretty(report)
        .map_err(|e| HachiError::InvalidManifest(e.to_string()))?;
    display(output, ok)
}

fn run_blocks_action(
    repo_dir: &std::path::Path,
    offline: bool,
    action: BlocksAction,
) -> Result<i32> {
    let (rendered, ok) = hachi::blocks::run_blocks_action(repo_dir, offline, action)?;
    display(rendered, ok)
}

fn run_contracts_action(
    repo_dir: &std::path::Path,
    offline: bool,
    action: ContractsAction,
) -> Result<i32> {
    match action {
        ContractsAction::Fetch { strict_pin } => {
            let report = hachi::contracts_artifact::fetch_or_sync(
                repo_dir, offline, strict_pin, false, false,
            )?;
            display_report(&report, report.ok)
        }
        ContractsAction::Sync {
            strict_pin,
            write_lock,
            allow_downgrade,
        } => {
            let report = hachi::contracts_artifact::fetch_or_sync_with_options(
                repo_dir,
                offline,
                strict_pin,
                true,
                write_lock,
                allow_downgrade,
            )?;
            display_report(&report, report.ok)
        }
        ContractsAction::Verify {
            strict_pin,
            previous_version,
            allow_downgrade,
        } => {
            let report = hachi::contracts_artifact::verify_contracts(
                repo_dir,
                offline,
                strict_pin,
                previous_version.as_deref(),
                allow_downgrade,
            )?;
            display_report(&report, report.ok)
        }
        ContractsAction::CheckCompat { baseline, current } => {
            let report = hachi::contracts_artifact::check_compat(&baseline, &current)?;
            display_report(&report, report.ok)
        }
        ContractsAction::CheckDrift { strict_pin } => {
            let report = hachi::contracts_artifact::check_drift(repo_dir, offline, strict_pin)?;
            display_report(&report, report.ok)
        }
        ContractsAction::CheckFixtures {
            receipt,
            strict_pin,
            language,
            suites,
        } => {
            let report = hachi::contracts_artifact::check_fixtures_with_options(
                repo_dir,
                &receipt,
                offline,
                strict_pin,
                language.as_deref(),
                &suites,
            )?;
            display_report(&report, report.ok)
        }
    }
}
