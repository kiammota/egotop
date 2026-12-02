use crate::cli::ui::writeln_stdout;
use anyhow::Result;

pub fn list_command() -> Result<i32> {
    let _ = writeln_stdout(
        "No contexts available: runtime contexts are not implemented in this version of egotop.",
    )?;
    Ok(0)
}
