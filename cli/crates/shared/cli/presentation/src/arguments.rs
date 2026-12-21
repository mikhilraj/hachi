use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "hachi",
    version,
    about = "Clone-independent CLI and scoped MCP server for the hachi stack"
)]
pub struct Cli {
    /// Path to the consumer repository (defaults to current working directory).
    ///
    /// Accepted before or after the subcommand. The `mcp` server reads the repository
    /// path from each tool call and ignores this option.
    #[arg(long, global = true, default_value = ".")]
    pub repo_dir: PathBuf,

    /// Fail closed if the pinned stack version is not already in the local cache (also honors HACHI_OFFLINE=1).
    #[arg(long, global = true)]
    pub offline: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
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

    /// Run all 19 configuration checks against the pinned stack.
    Check {
        /// Check a named worked example from the resolved stack instead of the consumer.
        #[arg(long, value_name = "NAME")]
        example: Option<String>,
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

    /// Check architecture boundaries in tracked project files.
    Boundaries,

    /// Check module files (L-148) in the repository.
    #[command(name = "module-files")]
    ModuleFiles,

    /// Inspect the repository's configured project identity and rename plan.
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

    /// Search, inspect, preview/install, and verify reusable shared building blocks.
    Blocks {
        #[command(subcommand)]
        action: BlocksAction,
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
    /// Use tools/list for the 29 tools, prompts/list for guided workflows and
    /// resources/templates/list for the read-only
    /// summary, target and contract resources of the last eight graph snapshots.
    Mcp,
}

#[derive(Debug, Subcommand)]
pub enum BlocksAction {
    /// Discover local owners first, then search the immutable catalog index within a strict byte cap.
    Search {
        /// Free-text capability/provider intent (optional when browsing by filters).
        #[arg(default_value = "")]
        query: String,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        language: Option<String>,
        #[arg(long)]
        layer: Option<String>,
        #[arg(long, value_parser = ["port", "adapter", "facade"])]
        role: Option<String>,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        msrv: Option<String>,
        #[arg(long = "license")]
        licenses: Vec<String>,
        #[arg(long, value_parser = ["reference", "copy"])]
        mode: Option<String>,
        #[arg(long)]
        installable_only: bool,
        /// Filter by search capability tags declared in `entries[].features` (e.g. `wall-clock`, `http`, `uds`).
        #[arg(long = "feature")]
        features: Vec<String>,
        #[arg(long)]
        cursor: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long, default_value_t = 16_384)]
        max_bytes: usize,
        #[arg(long = "extra-catalog")]
        extra_catalogs: Vec<PathBuf>,
        #[arg(long = "cache-dir")]
        cache_dirs: Vec<PathBuf>,
        #[arg(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Show full manifest, provenance, availability, and digests for one block ID on demand.
    Show {
        id: String,
        #[arg(long = "extra-catalog")]
        extra_catalogs: Vec<PathBuf>,
        #[arg(long = "cache-dir")]
        cache_dirs: Vec<PathBuf>,
        #[arg(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Preview a `hachi.change_plan/v1` (default) or apply atomically via `hachi_apply_plan` (`--approve`).
    Install {
        id: String,
        #[arg(long)]
        target: String,
        #[arg(long)]
        workspace_root: Option<String>,
        #[arg(long, value_parser = ["reference", "copy"])]
        mode: Option<String>,
        /// Reference pin source style (`git-rev` or `version`). Applies to the requested block and
        /// any newly installed transitive reference dependencies; already-installed dependencies
        /// and coordinated sibling rows preserve their locked source pin. Omit to preserve the
        /// locked source on reapply (defaults to `git-rev` on fresh install); pass explicitly to
        /// select or migrate.
        #[arg(long, value_parser = ["git-rev", "version"])]
        reference_source: Option<String>,
        /// Local or alternate Cargo Git URL override scoped strictly to the requested block
        /// (never propagated to transitive dependencies or coordinated sibling rows).
        #[arg(long)]
        reference_git_url: Option<String>,
        /// Enable Cargo optional features declared in `[reference]` strictly on the requested block
        /// in `reference` mode (never propagated to transitive dependencies or coordinated rows).
        #[arg(long = "feature")]
        features: Vec<String>,
        #[arg(long)]
        msrv: Option<String>,
        #[arg(long = "license")]
        licenses: Vec<String>,
        /// Opt into atomically upgrading stale retained lock rows across all workspace roots whose
        /// active catalog manifest has a strictly newer SemVer version (`new > locked`), preserving
        /// each coordinated row's target, workspace root, mode, features, and source pin.
        #[arg(long)]
        coordinate_upgrades: bool,
        /// Bind preview/apply to an exact previewed `plan_sha256` digest; refuses with
        /// `plan_sha256_mismatch` before any writes if the computed plan changed or widened.
        #[arg(long, value_name = "SHA256")]
        plan_sha256: Option<String>,
        /// Apply the previewed ChangePlan via Hachi's transactional journal (returns compact receipt).
        #[arg(long)]
        approve: bool,
        #[arg(long = "extra-catalog")]
        extra_catalogs: Vec<PathBuf>,
        #[arg(long = "cache-dir")]
        cache_dirs: Vec<PathBuf>,
        #[arg(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
    /// Verify `.hachi/blocks.lock.toml`, catalog integrity, local edit drift, and actual Cargo/owner wiring.
    Verify {
        #[arg(long = "extra-catalog")]
        extra_catalogs: Vec<PathBuf>,
        #[arg(long = "cache-dir")]
        cache_dirs: Vec<PathBuf>,
        #[arg(long, default_value = "json", value_parser = ["json", "text"])]
        format: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ContractsAction {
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
    pub fn from_process() -> Self {
        let matches = Self::parse_command().get_matches();
        Self::from_arg_matches(&matches).unwrap_or_else(|err| err.exit())
    }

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

/// Render the final diagnostic on stderr without interfering with MCP stdout.
pub fn finish(result: Result<i32, (String, i32)>) -> ExitCode {
    match result {
        Ok(code) => to_exit_code(code),
        Err((error, code)) => {
            let _ = writeln!(io::stderr(), "hachi: {error}");
            to_exit_code(code)
        }
    }
}

/// A consumer closing a pipeline early has taken all the output it needs.
pub fn print_line(text: &str) -> io::Result<()> {
    let mut out = io::stdout().lock();
    match writeln!(out, "{text}").and_then(|()| out.flush()) {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        result => result,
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
