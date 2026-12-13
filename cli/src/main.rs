use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use hachi::{cache, commands, mcp};

#[derive(Debug, Parser)]
#[command(
    name = "hachi",
    version,
    about = "Clone-independent CLI and scoped MCP server for the hachi stack"
)]
struct Cli {
    /// Path to the consumer repository (defaults to current working directory).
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
    Mcp,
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
    let cli = Cli::parse();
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
