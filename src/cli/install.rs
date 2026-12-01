use crate::cli::ui::CliLogger;
use crate::packages::{
    InstallResolution, PackagePaths, activate_configuration, install_configuration,
    short_identity, update_installed_configuration,
};
use anyhow::Result;
use clap::Args;

#[derive(Debug, Args)]
pub struct InstallArgs {
    /// Package name, name@version, SHA-256 identity hash, .zip path, or package directory
    pub target: String,

    /// Install without automatically activating the configuration
    #[arg(long)]
    pub no_activate: bool,

    /// Overwrite an existing locally EDITED configuration when updating
    #[arg(long)]
    pub force: bool,
}

pub fn handle(args: InstallArgs) -> Result<i32> {
    let ui = CliLogger::detect();
    let paths = PackagePaths::default_paths();

    ui.header("egotop install");
    ui.subtitle(&format!("Installing {}", args.target));

    let resolution = if args.force && std::path::Path::new(&args.target).exists() {
        update_installed_configuration(&paths, std::path::Path::new(&args.target), true)
            .map(InstallResolution::Installed)
    } else {
        install_configuration(&paths, &args.target)
    };
    match resolution {
        Ok(InstallResolution::Installed(outcome)) => {
            ui.step_ok("Validated manifest and compatibility");
            ui.step_ok("Passed static security audit (0 violations; runtime Lua sandbox enforced)");
            ui.step_ok("Verified SHA-256 identity and file checksums");
            ui.step_ok("Installed atomically into ~/.config/egotop/configs/");
            if !args.no_activate {
                match activate_configuration(&paths, &outcome.record.identity_hash) {
                    Ok(_) => ui.step_ok(&format!(
                        "Activated configuration: {}@{}",
                        outcome.record.name, outcome.record.version
                    )),
                    Err(err) => ui.step_warn(&format!("Installed, but activation skipped: {err}")),
                }
            }
            ui.success("Installed successfully!");
            ui.kv(
                "Package:",
                &format!("{}@{}", outcome.record.name, outcome.record.version),
            );
            ui.kv("Author:", &outcome.record.author);
            ui.kv("Identity:", short_identity(&outcome.record.identity_hash));
            ui.kv("Files:", &outcome.file_count.to_string());
            println!("\n  Directory:\n  {}\n", outcome.install_dir.display());
            ui.note("Switch anytime with :config <name> or restore original with :configs off");
            Ok(0)
        }
        Ok(InstallResolution::AlreadyInstalled(rec)) => {
            ui.step_warn(&format!(
                "Configuration {}@{} ({}) is already installed.",
                rec.name,
                rec.version,
                short_identity(&rec.identity_hash)
            ));
            if !args.no_activate {
                if let Ok(_) = activate_configuration(&paths, &rec.identity_hash) {
                    ui.step_ok(&format!("Activated {}@{}", rec.name, rec.version));
                }
            }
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
