use crate::cli::ui::CliLogger;
use crate::packages::{InstallResolution, PackagePaths, install_configuration, short_identity};
use anyhow::Result;
use clap::Args;

#[derive(Debug, Args)]
pub struct InstallArgs {
    /// Package name, name@version, SHA-256 identity hash, or local .zip path
    pub target: String,
}

pub fn handle(args: InstallArgs) -> Result<i32> {
    let ui = CliLogger::detect();
    let paths = PackagePaths::default_paths();

    ui.header("egotop install");
    ui.subtitle(&format!("Installing {}", args.target));

    match install_configuration(&paths, &args.target) {
        Ok(InstallResolution::Installed(outcome)) => {
            ui.step_ok("Validated manifest and compatibility");
            ui.step_ok("Verified SHA-256 identity and file checksums");
            ui.step_ok("Installed atomically into isolated configuration directory");
            ui.success("Installed successfully!");
            ui.kv(
                "Package:",
                &format!("{}@{}", outcome.record.name, outcome.record.version),
            );
            ui.kv("Author:", &outcome.record.author);
            ui.kv("Identity:", short_identity(&outcome.record.identity_hash));
            ui.kv("Files:", &outcome.file_count.to_string());
            println!("\n  Directory:\n  {}\n", outcome.install_dir.display());
            ui.note(&format!(
                "Activate with: egotop config {}",
                outcome.record.name
            ));
            Ok(0)
        }
        Ok(InstallResolution::AlreadyInstalled(rec)) => {
            ui.step_warn(&format!(
                "Configuration {}@{} ({}) is already installed.",
                rec.name,
                rec.version,
                short_identity(&rec.identity_hash)
            ));
            Ok(0)
        }
        Ok(InstallResolution::Ambiguous(candidates)) => {
            ui.step_warn(&format!(
                "Multiple published packages match '{}'. Specify name@version or identity hash:",
                args.target
            ));
            for c in candidates {
                println!(
                    "    {}@{}  by {}  ({})",
                    c.manifest.package.name,
                    c.manifest.package.version,
                    c.manifest.package.author,
                    short_identity(&c.manifest.identity.hash)
                );
            }
            Ok(1)
        }
        Ok(InstallResolution::NotFound(query)) => {
            ui.step_err(&format!(
                "No published package matching '{query}' found in '{}'.",
                paths.publishes_dir.display()
            ));
            Ok(1)
        }
        Err(err) => {
            ui.step_err(&err);
            Ok(1)
        }
    }
}
