//! Process wiring for the CLI and stdio MCP service.
mod bootstrap;

fn main() -> std::process::ExitCode {
    hachi::install_termination_handling();
    let cli = shared_cli_presentation::Cli::from_process();
    let result = bootstrap::dispatch(cli).map_err(|err| (err.to_string(), err.exit_code()));
    shared_cli_presentation::finish(result)
}
