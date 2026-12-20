//! Process wiring for the CLI and stdio MCP service.
mod bootstrap;
mod native;

fn main() -> std::process::ExitCode {
    hachi::install_termination_handling();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__native-gate")) {
        return native::run(std::env::args_os().skip(2));
    }
    gates_infrastructure::gates::register_native_gates(native::supports);
    let cli = shared_cli_presentation::Cli::from_process();
    let result = bootstrap::dispatch(cli).map_err(|err| (err.to_string(), err.exit_code()));
    shared_cli_presentation::finish(result)
}
