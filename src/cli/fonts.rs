use crate::cli::ui::{CliLogger, writeln_stdout};
use crate::ui::fonts::available_fonts;
use anyhow::Result;
use clap::{Args, Subcommand};

#[derive(Debug, Args)]
pub struct FontsArgs {
    #[command(subcommand)]
    pub command: FontsCommand,
}

#[derive(Debug, Subcommand)]
pub enum FontsCommand {
    /// List embedded FIGlet/ASCII fonts
    List,
}

pub fn handle(args: FontsArgs) -> Result<i32> {
    let ui = CliLogger::detect();
    match args.command {
        FontsCommand::List => list_command(&ui),
    }
}

pub fn list_command(ui: &CliLogger) -> Result<i32> {
    if ui.is_quiet() {
        for font in crate::lua::list_lua_fonts() {
            if !writeln_stdout(&font)? {
                return Ok(0);
            }
        }
        for font in available_fonts() {
            if !writeln_stdout(&font)? {
                return Ok(0);
            }
        }
        return Ok(0);
    }

    if !writeln_stdout("Available Lua fonts:")? {
        return Ok(0);
    }
    for font in crate::lua::list_lua_fonts() {
        if !writeln_stdout(&format!("  - {font} [lua]"))? {
            return Ok(0);
        }
    }
    for font in available_fonts() {
        if !writeln_stdout(&format!("  - {font} [builtin]"))? {
            return Ok(0);
        }
    }
    Ok(0)
}
