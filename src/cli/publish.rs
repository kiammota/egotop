use crate::cli::target::resolve_config_source;
use crate::cli::ui::{CliLogger, writeln_stdout};
use crate::config::paths;
use crate::packages::{
    ActiveProfileContext, PackagePaths, UserPublisherManifest, publish_configuration,
    short_identity, validate_package_name,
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
    let cfg_str = config_override.map(|p| p.to_string_lossy().into_owned());
    publish_command(&mut ui, None, cfg_str.as_deref(), args.non_interactive)
}

pub fn publish_command(
    ui: &mut CliLogger,
    pkg_name_arg: Option<&str>,
    config_arg: Option<&str>,
    non_interactive: bool,
) -> Result<i32> {
    let paths = PackagePaths::default_paths();

    if let Some(name) = pkg_name_arg
        && let Err(err) = validate_package_name(name)
    {
        ui.error(&err);
        return Ok(1);
    }

    let profile = match resolve_config_source(&paths, config_arg) {
        Ok(p) => p,
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
    };

    let prev_root = paths::active_resource_root_override();
    match &profile {
        ActiveProfileContext::External { package_dir, .. } => {
            paths::set_active_resource_root(Some(package_dir.clone()));
        }
        ActiveProfileContext::Original { resource_root, .. } => {
            if *resource_root != paths::original_root_path() {
                paths::set_active_resource_root(Some(resource_root.clone()));
            } else {
                paths::set_active_resource_root(None);
            }
        }
    }

    let source_root = profile.resource_root().to_path_buf();
    let egotop_lua_path = profile.config_path().to_path_buf();

    let result = (|| -> Result<i32> {
        if !egotop_lua_path.is_file() {
            ui.error(&format!(
                "configuration file '{}' not found.",
                egotop_lua_path.display()
            ));
            return Ok(1);
        }

        let mut publisher_manifest =
            match UserPublisherManifest::load_or_default(&paths.user_manifest_path) {
                Ok(m) => m,
                Err(err) => {
                    ui.error(&err);
                    return Ok(1);
                }
            };

        if let Some(name) = pkg_name_arg {
            publisher_manifest.package.name = Some(name.trim().to_string());
        }

        if !publisher_manifest.missing_fields().is_empty() {
            if non_interactive {
                ui.error(&format!(
                    "missing required metadata in '{}': {}",
                    paths.user_manifest_path.display(),
                    publisher_manifest.missing_fields().join(", ")
                ));
                return Ok(1);
            }
            let stdin = io::stdin();
            let mut reader = stdin.lock();
            let mut stderr = io::stderr();
            match publisher_manifest.complete_missing_interactively(&mut reader, &mut stderr) {
                Ok(updated) => {
                    if updated
                        && let Err(err) = publisher_manifest.save(&paths.user_manifest_path)
                    {
                        ui.error(&err);
                        return Ok(1);
                    }
                }
                Err(err) => {
                    ui.error(&err);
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

        ui.header("egotop --publish");
        ui.subtitle(&format!("Packaging {pkg_name}@{pkg_ver}"));

        match publish_configuration(
            &paths,
            &source_root,
            &egotop_lua_path,
            &publisher_manifest,
            ui,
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
                ui.note(&format!("Location: {}", outcome.archive_path.display()));

                let _ = writeln_stdout(&outcome.archive_path.display().to_string())?;
                Ok(0)
            }
            Err(err) => {
                ui.error(&err);
                Ok(1)
            }
        }
    })();

    paths::set_active_resource_root(prev_root);
    result
}
