use crate::cli::ui::writeln_stdout;
use anyhow::Result;
use clap::{Args, Subcommand};

#[derive(Debug, Args)]
pub struct ContextArgs {
    #[command(subcommand)]
    pub command: ContextCommand,
}

#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    /// List declared runtime contexts (when supported)
    List,
}

pub fn handle(args: ContextArgs) -> Result<i32> {
    match args.command {
        ContextCommand::List => list_command(),
    }
}

pub fn list_command() -> Result<i32> {
    let _ = writeln_stdout(
        "No contexts available: runtime contexts are not implemented in this version of egotop.",
    )?;
    Ok(0)
}
