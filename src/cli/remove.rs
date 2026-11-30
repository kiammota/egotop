use crate::cli::ui::CliLogger;
use crate::packages::{PackagePaths, remove_configuration, short_identity};
use anyhow::Result;
use clap::Args;

#[derive(Debug, Args)]
pub struct RemoveArgs {
    /// Installed configuration name, name@version, or SHA-256 identity hash
    pub target: String,
}

pub fn handle(args: RemoveArgs) -> Result<i32> {
    let ui = CliLogger::detect();
    let paths = PackagePaths::default_paths();

    ui.header("egotop remove");

    match remove_configuration(&paths, &args.target) {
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
            Ok(0)
        }
        Err(err) => {
            ui.step_err(&err);
            Ok(1)
        }
    }
}
