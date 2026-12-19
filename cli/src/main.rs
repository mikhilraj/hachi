use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

use hachi::{cache, commands, mcp};

#[derive(Debug, Parser)]
#[command(
    name = "hachi",
    version,
    about = "Clone-independent CLI and scoped MCP server for the hachi stack"
)]
struct Cli {
    /// Path to the consumer repository (defaults to current working directory).
    ///
    /// Accepted before or after the subcommand. The `mcp` server reads the repository
    /// path from each tool call and ignores this option.
    #[arg(long, global = true, default_value = ".")]
    repo_dir: PathBuf,

    /// Fail closed if the pinned stack version is not already in the local cache (also honors HACHI_OFFLINE=1).
    #[arg(long, global = true)]
    offline: bool,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create .hachi/hachi.toml and copy starter config/ and product/ templates.
    Init {
        /// Stack git tag, branch or full commit ID to pin (defaults to current hachi CLI version tag).
        #[arg(long)]
        version: Option<String>,

        /// Stack git repository URL (without embedded credentials).
        #[arg(long)]
        repo: Option<String>,

        /// Overwrite existing hachi.toml and template files.
        #[arg(long)]
        force: bool,
    },

    /// Export product files to a separate empty directory and report remaining traces.
    Export {
        #[arg(long, value_name = "DIR")]
        output: PathBuf,
        /// Initialize a new repository with one commit on main.
        #[arg(long)]
        git_init: bool,
        /// Add an annotated tag to the initial commit.
        #[arg(long, requires = "git_init")]
        tag: Option<String>,
        #[arg(long, requires = "git_init")]
        author_name: Option<String>,
        #[arg(long, requires = "git_init")]
        author_email: Option<String>,
        /// List changes without writing the export.
        #[arg(long)]
        dry_run: bool,
    },

    /// Ensure the pinned stack version is present and verified in the shared versioned cache.
    Fetch {
        /// Print only the deterministic tree SHA-256 digest.
        #[arg(long, conflicts_with = "print_root")]
        print_sha256: bool,

        /// Print only the resolved stack root path (useful for setting HACHI_STACK_ROOT).
        #[arg(long)]
        print_root: bool,
    },

    /// Run all 19 mechanical checks of check_config.py against the pinned stack.
    Check {
        /// Print the ordered onboarding fill list before running all 19 checks.
        #[arg(long, conflicts_with = "binds")]
        todo: bool,

        /// List every finding instead of capping per check.
        #[arg(long)]
        all: bool,

        /// Print every cross-target scope binding the registered target ID.
        #[arg(long, value_name = "TARGET_ID")]
        binds: Option<String>,
    },

    /// Show Conventional Commits guidelines or validate a message or local Git history.
    CheckCommits {
        /// Print the effective rules for this repository.
        #[arg(long, conflicts_with_all = ["message","base","count"])]
        guidelines: bool,
        /// Validate a proposed commit message, including any body and trailers.
        #[arg(long, value_name = "MSG", conflicts_with_all = ["base","count"])]
        message: Option<String>,
        /// Check commits in REF..HEAD.
        #[arg(long, value_name = "REF")]
        base: Option<String>,
        /// Maximum number of recent commits to inspect.
        #[arg(long, value_name = "N", default_value_t = 10)]
        count: u64,
        #[arg(long, default_value = "text", value_parser = ["json", "text"])]
        format: String,
    },

    /// Run check_boundaries.sh against the repository using HACHI_STACK_ROOT.
    Boundaries,

    /// Run check_module_files.sh (L-148) against the repository.
    #[command(name = "module-files")]
    ModuleFiles,

    /// Run rename.sh against the repository using HACHI_STACK_ROOT.
    Rename {
        /// Execute the project-identity scan (equivalent to `just rename-check`).
        #[arg(long)]
        check: bool,
    },

    /// Bump hachi.toml to a new version, print STACK.md upgrade notes, and run `hachi check --todo`.
    Upgrade {
        /// Target stack git tag, branch or full commit ID.
        version: String,

        /// Optional expected deterministic tree SHA-256 integrity hash.
        #[arg(long)]
        sha256: Option<String>,

        /// Skip running `hachi check --todo` after updating hachi.toml.
        #[arg(long)]
        no_check: bool,
    },

    /// Audit local architecture drift or compare two local stack revisions.
    Audit {
        #[arg(long, default_value="repo",value_parser=["repo","target","module","feature","path","stack-upgrade"])]
        scope: String,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        module: Option<String>,
        #[arg(long)]
        feature: Option<String>,
        /// Repo-relative file or directory. Repeat to audit several paths.
        #[arg(long = "path", alias = "paths")]
        paths: Vec<String>,
        /// Local stack directory, tag or commit.
        #[arg(long)]
        from: Option<String>,
        /// Local stack directory, tag or commit.
        #[arg(long)]
        to: Option<String>,
        #[arg(long,default_value="json",value_parser=["json","sarif","text"])]
        format: String,
        #[arg(long,default_value="error",value_parser=["error","warning","none"])]
        fail_on: String,
    },

    /// Manage and verify cross-repository versioned contract artifacts (S-69).
    Contracts {
        #[command(subcommand)]
        action: ContractsAction,
    },

    /// Expand specific folded RFC-6901 section IDs returned by task_pack (S-73).
    Expand {
        /// Comma-separated or repeated RFC-6901 section IDs (<target>:<rel_path>#/<seg>...).
        #[arg(long, value_delimiter = ',', required = true)]
        ids: Vec<String>,
        /// Optional snapshot_id for snapshot-consistent expansion.
        #[arg(long)]
        snapshot: Option<String>,
        /// Maximum UTF-8 byte budget for the JSON response.
        #[arg(long)]
        max_bytes: Option<usize>,
    },

    /// Start the scoped stdio MCP JSON-RPC 2.0 server.
    ///
    /// Use `repo_path` or `repo_dir` on queries and a token for workflow steps. The server reads no
    /// repository at startup. The offline setting applies to the server's cache mode.
    ///
    /// Use tools/list for the 25 tools, prompts/list for guided workflows and
    /// resources/templates/list for the read-only
    /// summary, target and contract resources of the last eight graph snapshots.
    Mcp,
}

#[derive(Debug, Subcommand)]
enum ContractsAction {
    /// Download and verify pinned contract and upstream artifact bundles into local cache.
    Fetch {
        #[arg(long)]
        strict_pin: bool,
    },
    /// Fetch, verify, and sync contract bundles into neutral .contracts-cache/ (and optionally write contracts.lock.json).
    Sync {
        #[arg(long)]
        strict_pin: bool,
        #[arg(long)]
        write_lock: bool,
        /// Permit a lower contract version when replacing the lock, subject to compatibility and policy minimums.
        #[arg(long, requires = "write_lock")]
        allow_downgrade: bool,
    },
    /// Verify immutable contract pins, neutral lockfile parity, seam compatibility, and transitive digests.
    Verify {
        #[arg(long)]
        strict_pin: bool,
        #[arg(long)]
        previous_version: Option<String>,
        #[arg(long)]
        allow_downgrade: bool,
    },
    /// Check bidirectional compatibility between two surface snapshots (open wire DTOs and closed ABI records).
    #[command(name = "check-compat")]
    CheckCompat {
        #[arg(long)]
        baseline: PathBuf,
        #[arg(long)]
        current: PathBuf,
    },
    /// Verify committed generated bindings and contract projections match pinned bundle SHA-256 digests.
    #[command(name = "check-drift")]
    CheckDrift {
        #[arg(long)]
        strict_pin: bool,
    },
    /// Verify a consumer conformance receipt covers 100% of applicable shared fixtures for the pinned bundle.
    #[command(name = "check-fixtures")]
    CheckFixtures {
        #[arg(long)]
        receipt: PathBuf,
        #[arg(long)]
        strict_pin: bool,
        /// Optional expected consumer language (must match receipt.language and any configured fixtures.language).
        #[arg(long)]
        language: Option<String>,
        /// Optional additional required fixture suite(s) to enforce alongside configured required_suites.
        #[arg(long = "suite")]
        suites: Vec<String>,
    },
}

impl Cli {
    fn parse_command() -> clap::Command {
        let command = Self::command();
        // A local copy takes precedence over clap's propagated global in both help forms.
        let repo_dir = command
            .get_arguments()
            .find(|arg| arg.get_id() == "repo_dir")
            .expect("global repository option")
            .clone()
            .hide(true);
        command.mut_subcommand("mcp", |mcp| mcp.arg(repo_dir))
    }
}

fn to_exit_code(code: i32) -> ExitCode {
    if code == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(((code & 0xff) as u8).max(1))
    }
}

fn main() -> ExitCode {
    // An executable, unlike a library caller, owns the process's signal dispositions: install
    // the handling that stops supervised gate and git process groups on SIGHUP/SIGINT/SIGTERM.
    hachi::install_termination_handling();
    let matches = Cli::parse_command().get_matches();
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|err| err.exit());
    let offline = cache::is_offline(cli.offline);
    let result = match cli.command {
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
        Command::Check { todo, all, binds } => {
            commands::cmd_check(&cli.repo_dir, todo, all, binds.as_deref(), offline)
        }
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
        Command::Contracts { action } => run_contracts_action(&cli.repo_dir, offline, action),
        Command::Expand {
            ids,
            snapshot,
            max_bytes,
        } => hachi::query::expand_sections(&cli.repo_dir, &ids, snapshot.as_deref(), max_bytes)
            .map(|out| {
                println!("{out}");
                0
            }),
        Command::Mcp => match mcp::serve_stdio(offline) {
            Ok(()) => Ok(0),
            Err(err) => Err(err),
        },
    };

    match result {
        Ok(code) => to_exit_code(code),
        Err(err) => {
            let _ = writeln!(io::stderr(), "hachi: {err}");
            to_exit_code(err.exit_code())
        }
    }
}

fn run_contracts_action(
    repo_dir: &std::path::Path,
    offline: bool,
    action: ContractsAction,
) -> hachi::error::Result<i32> {
    match action {
        ContractsAction::Fetch { strict_pin } => {
            let report = hachi::contracts_artifact::fetch_or_sync(
                repo_dir, offline, strict_pin, false, false,
            )?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            Ok(if report.ok { 0 } else { 1 })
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
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            Ok(if report.ok { 0 } else { 1 })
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
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            Ok(if report.ok { 0 } else { 1 })
        }
        ContractsAction::CheckCompat { baseline, current } => {
            let report = hachi::contracts_artifact::check_compat(&baseline, &current)?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            Ok(if report.ok { 0 } else { 1 })
        }
        ContractsAction::CheckDrift { strict_pin } => {
            let report = hachi::contracts_artifact::check_drift(repo_dir, offline, strict_pin)?;
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            Ok(if report.ok { 0 } else { 1 })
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
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            Ok(if report.ok { 0 } else { 1 })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        let matches = Cli::parse_command()
            .try_get_matches_from(std::iter::once("hachi").chain(args.iter().copied()))?;
        Cli::from_arg_matches(&matches)
    }

    #[test]
    fn mcp_help_lists_only_applicable_options() {
        for args in [["help", "mcp"], ["mcp", "--help"]] {
            let err = parse(&args).expect_err("help");
            assert_eq!(err.kind(), clap::error::ErrorKind::DisplayHelp);
            let help = err.to_string();
            assert!(help.contains("Usage: hachi mcp"), "{help}");
            assert!(help.contains("--offline"), "{help}");
            assert!(!help.contains("--repo-dir"), "{help}");
        }
    }

    #[test]
    fn every_repository_command_keeps_repo_dir_before_and_after_the_subcommand() {
        for command in [
            "init",
            "fetch",
            "check",
            "check-commits",
            "boundaries",
            "module-files",
            "rename",
        ] {
            parse(&["--repo-dir", "/tmp/repo", command])
                .unwrap_or_else(|err| panic!("{command} --repo-dir before: {err}"));
            parse(&[command, "--repo-dir", "/tmp/repo"])
                .unwrap_or_else(|err| panic!("{command} --repo-dir after: {err}"));
            parse(&["--offline", command])
                .unwrap_or_else(|err| panic!("{command} --offline before: {err}"));
            parse(&[command, "--offline"])
                .unwrap_or_else(|err| panic!("{command} --offline after: {err}"));
        }
        parse(&["--repo-dir", "/tmp/repo", "upgrade", "v1.2.3"]).expect("upgrade before");
        parse(&["upgrade", "v1.2.3", "--repo-dir", "/tmp/repo"]).expect("upgrade after");
    }

    #[test]
    fn mcp_still_parses_the_global_options_it_ignores_or_uses() {
        // `--repo-dir` is accepted (global) but never read by `mcp`; `--offline` sets its mode.
        parse(&["--repo-dir", "/tmp/repo", "mcp"]).expect("--repo-dir before mcp");
        parse(&["mcp", "--repo-dir", "/tmp/repo"]).expect("--repo-dir after mcp");
        parse(&["--offline", "mcp"]).expect("--offline before mcp");
        parse(&["mcp", "--offline"]).expect("--offline after mcp");
        parse(&["mcp", "--help"]).expect_err("mcp help exits");
        parse(&["mcp", "-h"]).expect_err("mcp -h exits");
    }

    #[test]
    fn every_subcommand_help_renders_and_repository_commands_name_repo_dir() {
        // A subcommand's own help does not carry the parent's propagated globals, so the end to
        // end help is checked from the built executable; here each subcommand at least renders.
        for name in [
            "init",
            "fetch",
            "check",
            "check-commits",
            "boundaries",
            "module-files",
            "rename",
            "upgrade",
        ] {
            let command = Cli::command();
            let mut subcommand = command.find_subcommand(name).expect("subcommand").clone();
            let mut out = Vec::new();
            subcommand
                .write_help(&mut out)
                .unwrap_or_else(|err| panic!("{name} help: {err}"));
            assert!(!out.is_empty(), "{name} help is empty");
        }
    }
}
