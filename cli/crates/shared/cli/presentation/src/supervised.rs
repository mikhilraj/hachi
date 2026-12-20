//! Internal arguments for a supervised check. All three roots are explicit
//! so there is no current-directory or executable-directory discovery.
use clap::Parser;
use std::{ffi::OsString, path::PathBuf};

#[derive(Parser)]
#[command(no_binary_name = true, disable_help_flag = true)]
pub struct CheckInvocation {
    #[arg(long)]
    pub config_root: PathBuf,
    #[arg(long)]
    pub app_root: PathBuf,
    #[arg(long)]
    pub stack_root: PathBuf,
    #[arg(long, conflicts_with = "binds")]
    pub todo: bool,
    #[arg(long)]
    pub binds: Option<String>,
    #[arg(long)]
    pub all: bool,
}
impl CheckInvocation {
    pub fn parse_gate(args: &[OsString]) -> Result<Self, String> {
        Self::try_parse_from(args).map_err(|err| err.to_string())
    }
}
