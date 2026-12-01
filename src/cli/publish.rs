use crate::cli::ui::CliLogger;
use crate::packages::{
    PackagePaths, UserPublisherManifest, publish_configuration, resolve_active_profile,
    short_identity,
};
use anyhow::Result;
use clap::Args;
use std::io;
use std::path::Path;

#[derive(Debug, Args)]
pub struct PublishArgs {
    /// Fail instead of launching the interactive wizard when manifest metadata is incomplete
    #[arg(long)]
    pub non_interactive: bool,
}

pub fn handle(args: PublishArgs, config_override: Option<&Path>) -> Result<i32> {
    let mut ui = CliLogger::detect();
    let paths = PackagePaths::default_paths();

    let (source_root, egotop_lua_path) = if let Some(custom) = config_override {
        let root = custom
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        (root, custom.to_path_buf())
    } else {
        let active = resolve_active_profile(&paths);
        (
            active.resource_root().to_path_buf(),
            active.config_path().to_path_buf(),
        )
    };

    if !egotop_lua_path.is_file() {
        ui.step_err(&format!(
            "Configuration file '{}' not found.",
            egotop_lua_path.display()
        ));
        return Ok(1);
    }

    let mut publisher_manifest =
        match UserPublisherManifest::load_or_default(&paths.user_manifest_path) {
            Ok(m) => m,
            Err(err) => {
                ui.step_err(&err);
                return Ok(1);
            }
        };

    if !publisher_manifest.missing_fields().is_empty() {
        if args.non_interactive {
            ui.step_err(&format!(
                "Missing required metadata in '{}': {}",
                paths.user_manifest_path.display(),
                publisher_manifest.missing_fields().join(", ")
            ));
            return Ok(1);
        }
        let stdin = io::stdin();
        let mut reader = stdin.lock();
        let mut stdout = io::stdout();
        match publisher_manifest.complete_missing_interactively(&mut reader, &mut stdout) {
            Ok(updated) => {
                if updated {
                    if let Err(err) = publisher_manifest.save(&paths.user_manifest_path) {
                        ui.step_err(&err);
                        return Ok(1);
                    }
                }
            }
            Err(err) => {
                ui.step_err(&err);
                return Ok(1);
            }
        }
    }

    let pkg_name = publisher_manifest
        .package
        .name
        .as_deref()
        .unwrap_or("config");
    let pkg_ver = publisher_manifest
        .package
        .version
        .as_deref()
        .unwrap_or("1.0.0");

    ui.header("egotop publish");
    ui.subtitle(&format!("Packaging {pkg_name}@{pkg_ver}"));

    match publish_configuration(
        &paths,
        &source_root,
        &egotop_lua_path,
        &publisher_manifest,
        &mut ui,
    ) {
        Ok(outcome) => {
            ui.success("Published successfully!");
            ui.kv(
                "Package:",
                &format!(
                    "{}@{}",
                    outcome.manifest.package.name, outcome.manifest.package.version
                ),
            );
            ui.kv("Author:", &outcome.manifest.package.author);
            ui.kv("Identity:", short_identity(&outcome.manifest.identity.hash));
            ui.kv("Files:", &outcome.file_count.to_string());
            ui.kv("Size:", &CliLogger::format_size(outcome.archive_size_bytes));
            println!("\n  Location:\n  {}\n", outcome.archive_path.display());
            Ok(0)
        }
        Err(err) => {
            ui.step_err(&err);
            Ok(1)
        }
    }
}
