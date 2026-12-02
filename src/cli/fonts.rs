use crate::cli::ui::{CliLogger, writeln_stdout};
use crate::ui::fonts::available_fonts;
use anyhow::Result;

pub fn list_command(ui: &CliLogger) -> Result<i32> {
    if ui.is_quiet() {
        for font in crate::lua::list_lua_fonts() {
            if !writeln_stdout(&font)? {
                return Ok(0);
            }
        }
        for font in available_fonts() {
            if !writeln_stdout(font)? {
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
