use crate::cli::target::config_not_found_message;
use crate::cli::ui::{CliLogger, writeln_stdout};
use crate::packages::{
    PackagePaths, ProfileResolution, remove_configuration, resolve_installed_config, short_identity,
};
use anyhow::Result;
use clap::Args;

#[derive(Debug, Args)]
pub struct RemoveArgs {
    /// Installed configuration name, name@version, or SHA-256 identity hash
    pub target: String,
}

pub fn handle(args: RemoveArgs) -> Result<i32> {
    let ui = CliLogger::detect();
    remove_command(&ui, &[args.target])
}

pub fn remove_command(ui: &CliLogger, targets: &[String]) -> Result<i32> {
    let paths = PackagePaths::default_paths();

    for target in targets {
        ui.header("egotop -r");

        let trimmed = target.trim();
        if !trimmed.eq_ignore_ascii_case("original")
            && !trimmed.eq_ignore_ascii_case("default")
            && let Ok(ProfileResolution::NotFound(_)) = resolve_installed_config(&paths, trimmed)
        {
            ui.error(&config_not_found_message(trimmed));
            return Ok(1);
        }

        match remove_configuration(&paths, target) {
            Ok((record, restored_original)) => {
                if restored_original {
                    ui.step_ok("Restored original user configuration before removal");
                }
                ui.step_ok(&format!(
                    "Removed {}@{} ({})",
                    record.name,
                    record.version,
                    short_identity(&record.identity_hash)
                ));
                ui.step_ok("Updated registry.toml");
                ui.success("Configuration removed safely.");

                if !writeln_stdout(&format!("{}@{}", record.name, record.version))? {
                    return Ok(0);
                }
            }
            Err(err) => {
                ui.error(&err);
                return Ok(1);
            }
        }
    }

    Ok(0)
}
