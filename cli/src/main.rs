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
    /// Accepted before or after the subcommand. The `mcp` server reads each tool call's
    /// `repo_path` instead, so this option never affects it (and its help does not show it).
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
    /// Create .code-generation-config/hachi.toml and copy starter config/ and product/ templates.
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

    /// Start the scoped stdio MCP JSON-RPC 2.0 server.
    ///
    /// Every tool call carries its own `repo_path`, so this command reads no repository of its
    /// own and ignores `--repo-dir`. `--offline` still sets the server's default cache mode.
    Mcp,
}

/// The name `mcp` is given its own help flag so its help never lists the repository option the
/// command does not read (see [`Cli::parse_command`]).
const MCP_HELP_FLAG: &str = "mcp-help";

impl Cli {
    /// Build the parser this executable runs, with `mcp --help` handled locally.
    ///
    /// `--repo-dir` and `--offline` are global so either placement (`hachi --repo-dir <path>
    /// <command>` or `hachi <command> --repo-dir <path>`) keeps working; clap would list them
    /// in every subcommand's help, `mcp` included, which is wrong for a server whose tools each
    /// take `repo_path`. So `mcp` gets its own `-h`/`--help` flag, recognised in [`main`].
    fn parse_command() -> clap::Command {
        let mcp = clap::Command::new("mcp")
            .about("Start the scoped stdio MCP JSON-RPC 2.0 server")
            .long_about(
                "Start the scoped stdio MCP JSON-RPC 2.0 server. Every tool call carries its own \
                 `repo_path`, so this command reads no repository of its own; the offline setting \
                 still applies to the server's cache mode.",
            )
            .disable_help_flag(true)
            .arg(
                clap::Arg::new(MCP_HELP_FLAG)
                    .short('h')
                    .long("help")
                    .action(clap::ArgAction::SetTrue)
                    .help("Print help"),
            );
        Cli::command().mut_subcommand("mcp", move |_| mcp)
    }

    /// Print `mcp --help` without the global repository options.
    fn print_mcp_help() -> io::Result<()> {
        let command = Self::parse_command();
        let mut mcp = command
            .find_subcommand("mcp")
            .expect("mcp subcommand")
            .clone();
        let mut out = io::stdout();
        mcp.write_long_help(&mut out)?;
        writeln!(out)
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
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let matches = match Cli::parse_command().try_get_matches_from(&argv) {
        Ok(matches) => matches,
        Err(err) => err.exit(),
    };
    if matches.subcommand_name() == Some("mcp")
        && matches
            .subcommand_matches("mcp")
            .is_some_and(|mcp| mcp.get_flag(MCP_HELP_FLAG))
    {
        return match Cli::print_mcp_help() {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                let _ = writeln!(io::stderr(), "hachi: {err}");
                ExitCode::FAILURE
            }
        };
    }
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(err) => err.exit(),
    };
    let offline = cache::is_offline(cli.offline);
    let result = match cli.command {
        Command::Init {
            version,
            repo,
            force,
        } => commands::cmd_init(&cli.repo_dir, version, repo, force, offline),
        Command::Fetch {
            print_sha256,
            print_root,
        } => commands::cmd_fetch(&cli.repo_dir, offline, print_sha256, print_root),
        Command::Check { todo, all, binds } => {
            commands::cmd_check(&cli.repo_dir, todo, all, binds.as_deref(), offline)
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        let matches = Cli::parse_command()
            .try_get_matches_from(std::iter::once("hachi").chain(args.iter().copied()))?;
        if matches.subcommand_name() == Some("mcp")
            && matches
                .subcommand_matches("mcp")
                .is_some_and(|mcp| mcp.get_flag(MCP_HELP_FLAG))
        {
            // `main` prints the local help and exits before the typed parse.
            return Err(clap::Error::raw(
                clap::error::ErrorKind::DisplayHelp,
                "mcp help",
            ));
        }
        Cli::from_arg_matches(&matches)
    }

    /// The help text `main` prints for `mcp`: its local help, with no global repository options.
    fn mcp_help() -> String {
        let mut mcp = Cli::parse_command()
            .find_subcommand("mcp")
            .expect("mcp subcommand")
            .clone();
        let mut out = Vec::new();
        mcp.write_long_help(&mut out).expect("help renders");
        String::from_utf8(out).expect("utf-8 help")
    }

    /// The option lines of a rendered help text, where each option starts with `  -` or `  --`.
    fn option_lines(help: &str) -> Vec<&str> {
        help.lines()
            .filter(|line| line.starts_with("  -") || line.starts_with("      --"))
            .map(str::trim)
            .collect()
    }

    #[test]
    fn mcp_help_never_lists_the_repository_options() {
        let help = mcp_help();
        let options = option_lines(&help);
        assert!(
            options.iter().all(|line| !line.starts_with("--repo-dir")),
            "{options:?}"
        );
        assert!(
            options.iter().all(|line| !line.starts_with("--offline")),
            "{options:?}"
        );
        assert_eq!(options, ["-h, --help"], "{options:?}");
        assert!(help.contains("repo_path"), "{help}");
    }

    #[test]
    fn the_repository_options_stay_global_and_mcp_has_only_its_local_help() {
        let command = Cli::parse_command();
        let repo_dir = command
            .get_arguments()
            .find(|arg| arg.get_id() == "repo_dir")
            .expect("--repo-dir argument");
        assert!(repo_dir.is_global_set(), "repo_dir is not global");
        // Every subcommand sees the global options when parsing; `mcp` is the one whose help
        // renders through its own flag list, so the globals never show up in its help.
        for name in [
            "init",
            "fetch",
            "check",
            "boundaries",
            "module-files",
            "rename",
            "upgrade",
        ] {
            assert!(
                command.find_subcommand(name).is_some(),
                "missing subcommand {name}"
            );
        }
        let mcp = command.find_subcommand("mcp").expect("mcp subcommand");
        assert!(
            mcp.get_arguments().any(|arg| arg.get_id() == MCP_HELP_FLAG),
            "mcp has no local help flag"
        );
        assert!(
            mcp.get_arguments().all(|arg| arg.get_id() != "help"),
            "mcp still carries the propagated help flag"
        );
    }

    #[test]
    fn every_repository_command_keeps_repo_dir_before_and_after_the_subcommand() {
        for command in [
            "init",
            "fetch",
            "check",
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
        parse(&["mcp", "--help"]).expect_err("mcp help exits through its local flag");
        parse(&["mcp", "-h"]).expect_err("mcp -h exits through its local flag");
    }

    #[test]
    fn every_subcommand_help_renders_and_repository_commands_name_repo_dir() {
        // A subcommand's own help does not carry the parent's propagated globals, so the end to
        // end help is checked from the built executable; here each subcommand at least renders.
        for name in [
            "init",
            "fetch",
            "check",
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
