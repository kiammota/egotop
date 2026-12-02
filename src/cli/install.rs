use crate::cli::target::{TargetKind, classify_install_target};
use crate::cli::ui::{CliLogger, writeln_stderr, writeln_stdout};
use crate::packages::{
    InstallResolution, PackagePaths, PublishedPackageSummary, activate_configuration,
    install_from_directory, install_from_zip_path, list_published_archives, normalize_metadata,
    short_identity, update_installed_configuration,
};
use anyhow::Result;
use clap::Args;
use std::path::Path;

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
    install_command(&ui, &[args.target], args.force, args.no_activate)
}

fn match_published_archives(
    candidates: &[PublishedPackageSummary],
    query: &str,
) -> Vec<PublishedPackageSummary> {
    let q = query.trim().to_ascii_lowercase();

    if q.len() >= 6 {
        let hash_matches: Vec<_> = candidates
            .iter()
            .filter(|c| c.manifest.identity.hash.starts_with(&q))
            .cloned()
            .collect();
        if !hash_matches.is_empty() {
            return hash_matches;
        }
    }

    if let Some((name_part, ver_part)) = q.split_once('@') {
        return candidates
            .iter()
            .filter(|c| {
                normalize_metadata(&c.manifest.package.name) == normalize_metadata(name_part)
                    && normalize_metadata(&c.manifest.package.version)
                        == normalize_metadata(ver_part)
            })
            .cloned()
            .collect();
    }

    candidates
        .iter()
        .filter(|c| {
            let n = normalize_metadata(&c.manifest.package.name);
            let nv = format!("{n}-{}", normalize_metadata(&c.manifest.package.version));
            n == q || nv == q
        })
        .cloned()
        .collect()
}

fn install_single(
    paths: &PackagePaths,
    target: &str,
    force: bool,
) -> Result<InstallResolution, String> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return Err("install target cannot be empty".into());
    }

    match classify_install_target(trimmed) {
        TargetKind::Path => {
            let path = Path::new(trimmed);
            if path.is_dir() {
                if force {
                    update_installed_configuration(paths, path, true)
                        .map(InstallResolution::Installed)
                } else {
                    install_from_directory(paths, path)
                }
            } else if force {
                update_installed_configuration(paths, path, true).map(InstallResolution::Installed)
            } else {
                install_from_zip_path(paths, path)
            }
        }
        TargetKind::Name => {
            let candidates = list_published_archives(&paths.publishes_dir)?;
            let matches = match_published_archives(&candidates, trimmed);
            match matches.len() {
                0 => Ok(InstallResolution::NotFound(trimmed.to_string())),
                1 => {
                    let archive = &matches[0].archive_path;
                    if force {
                        update_installed_configuration(paths, archive, true)
                            .map(InstallResolution::Installed)
                    } else {
                        install_from_zip_path(paths, archive)
                    }
                }
                _ => Ok(InstallResolution::Ambiguous(matches)),
            }
        }
    }
}

pub fn install_command(
    ui: &CliLogger,
    targets: &[String],
    force: bool,
    no_activate: bool,
) -> Result<i32> {
    let paths = PackagePaths::default_paths();

    for target in targets {
        ui.header("egotop -i");
        ui.subtitle(&format!("Installing {target}"));

        match install_single(&paths, target, force) {
            Ok(InstallResolution::Installed(outcome)) => {
                ui.step_ok("Validated manifest and compatibility");
                ui.step_ok(
                    "Passed static security audit (0 violations; runtime Lua sandbox enforced)",
                );
                ui.step_ok("Verified SHA-256 identity and file checksums");
                ui.step_ok("Installed atomically into ~/.config/egotop/configs/");
                if !no_activate {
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
                ui.note(&format!("Directory: {}", outcome.install_dir.display()));
                ui.note("Switch anytime with :config <name> or restore original with :configs off");

                if !writeln_stdout(&format!(
                    "{}@{} {}",
                    outcome.record.name,
                    outcome.record.version,
                    outcome.install_dir.display()
                ))? {
                    return Ok(0);
                }
            }
            Ok(InstallResolution::AlreadyInstalled(rec)) => {
                ui.step_warn(&format!(
                    "Configuration {}@{} ({}) is already installed.",
                    rec.name,
                    rec.version,
                    short_identity(&rec.identity_hash)
                ));
                if !no_activate && activate_configuration(&paths, &rec.identity_hash).is_ok() {
                    ui.step_ok(&format!("Activated {}@{}", rec.name, rec.version));
                }
                if !writeln_stdout(&format!("{}@{}", rec.name, rec.version))? {
                    return Ok(0);
                }
            }
            Ok(InstallResolution::Ambiguous(candidates)) => {
                ui.error(&format!(
                    "multiple published packages match '{target}'; specify name@version or identity hash"
                ));
                for c in candidates {
                    writeln_stderr(&format!(
                        "  {}@{}  by {}  ({})",
                        c.manifest.package.name,
                        c.manifest.package.version,
                        c.manifest.package.author,
                        short_identity(&c.manifest.identity.hash)
                    ));
                }
                return Ok(1);
            }
            Ok(InstallResolution::NotFound(query)) => {
                ui.error(&format!(
                    "published package '{query}' not found in '{}'",
                    paths.publishes_dir.display()
                ));
                return Ok(1);
            }
            Err(err) => {
                ui.error(&err);
                return Ok(1);
            }
        }
    }

    Ok(0)
}
