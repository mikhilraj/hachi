//! Hachi command-line arguments, help, terminal diagnostics and exit status.
mod arguments;
mod supervised;
pub use arguments::{BlocksAction, Cli, Command, ContractsAction, finish, print_line};
pub use supervised::CheckInvocation;
