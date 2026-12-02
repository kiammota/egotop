use crate::cli::ui::CliLogger;
use anyhow::Result;

pub fn update_command(
    ui: &CliLogger,
    _targets: &[String],
    _rev: Option<&str>,
    _force: bool,
    _non_interactive: bool,
) -> Result<i32> {
    ui.error("Package update command not yet wired");
    Ok(1)
}
