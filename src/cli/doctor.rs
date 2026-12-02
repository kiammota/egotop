use crate::cli::target::{TargetKind, classify_config_target, config_not_found_message};
use crate::cli::ui::{CliLogger, writeln_stderr, writeln_stdout};
use crate::packages::{
    DoctorStatus, PackagePaths, ProfileResolution, diagnose_configuration,
    resolve_installed_config, short_identity,
};
use anyhow::Result;
use clap::Args;
use std::path::{Path, PathBuf};

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Optional installed configuration name or identity hash to diagnose
    #[arg(value_name = "CONFIG")]
    pub target: Option<String>,
}

pub fn handle(args: DoctorArgs, config_override: Option<&Path>) -> Result<i32> {
    let ui = CliLogger::detect();
    let cfg_str = config_override
        .map(|p| p.to_string_lossy().into_owned())
        .or(args.target);
    run_doctor(&ui, cfg_str.as_deref())
}

pub fn run_doctor(ui: &CliLogger, config_arg: Option<&str>) -> Result<i32> {
    let mut paths = PackagePaths::default_paths();

    let resolved_target: Option<String> = match config_arg {
        None => None,
        Some(raw) => match classify_config_target(raw) {
            TargetKind::Name => match resolve_installed_config(&paths, raw) {
                Ok(ProfileResolution::Found(rec)) => Some(rec.identity_hash),
                Ok(ProfileResolution::NotFound(_)) => {
                    ui.error(&config_not_found_message(raw));
                    return Ok(1);
                }
                Ok(ProfileResolution::Ambiguous(candidates)) => {
                    let list = candidates
                        .iter()
                        .map(|c| {
                            format!(
                                "{}@{} ({})",
                                c.name,
                                c.version,
                                short_identity(&c.identity_hash)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    ui.error(&format!(
                        "ambiguous configuration '{raw}'; specify name@version or identity hash: {list}"
                    ));
                    return Ok(1);
                }
                Err(err) => {
                    ui.error(&err);
                    return Ok(1);
                }
            },
            TargetKind::Path => {
                let custom = PathBuf::from(raw);
                paths.original_config_path = custom.clone();
                if let Some(parent) = custom.parent().filter(|p| !p.as_os_str().is_empty()) {
                    paths.root_dir = parent.to_path_buf();
                    paths.configs_dir = parent.join("configs");
                }
                // Force diagnose_configuration to evaluate this explicit path rather than
                // an unrelated registry.toml sitting in the same directory.
                paths.registry_path = paths.root_dir.join(".egotop-explicit-path-no-registry.toml");
                None
            }
        },
    };

    let report = diagnose_configuration(&paths, resolved_target.as_deref());

    if !ui.is_quiet() {
        if ui.color_enabled() {
            if !writeln_stdout("\n  \x1b[1;36mEGOTOP DOCTOR\x1b[0m\n")? {
                return Ok(0);
            }
            if !writeln_stdout(
                "  \x1b[2megotop -d — installation & configuration diagnostics\x1b[0m",
            )? {
                return Ok(0);
            }
        } else {
            if !writeln_stdout("\n  EGOTOP DOCTOR\n")? {
                return Ok(0);
            }
            if !writeln_stdout("  egotop -d — installation & configuration diagnostics")? {
                return Ok(0);
            }
        }
    }

    for check in &report.checks {
        let line = match &check.detail {
            Some(detail) => format!("{} ({detail})", check.label),
            None => check.label.clone(),
        };
        match check.status {
            DoctorStatus::Ok => {
                if !ui.is_quiet() && !writeln_stdout(&format!("  [OK] {line}"))? {
                    return Ok(0);
                }
            }
            DoctorStatus::Warn => {
                if ui.color_enabled() {
                    writeln_stderr(&format!("  \x1b[33m[WARN]\x1b[0m {line}"));
                } else {
                    writeln_stderr(&format!("  [WARN] {line}"));
                }
            }
            DoctorStatus::Fail => {
                if ui.color_enabled() {
                    writeln_stderr(&format!("  \x1b[31m[FAIL]\x1b[0m {line}"));
                } else {
                    writeln_stderr(&format!("  [FAIL] {line}"));
                }
            }
        }
    }

    if !ui.is_quiet() {
        if !writeln_stdout("")? {
            return Ok(0);
        }
        if !writeln_stdout(&format!("  Configuration: {}", report.target_name))? {
            return Ok(0);
        }
        if !writeln_stdout(&format!("  Version:       {}", report.target_version))? {
            return Ok(0);
        }
    }

    let failures = report.failure_count();
    let warnings = report.warning_count();
    if failures == 0 && warnings == 0 {
        if !ui.is_quiet() {
            if ui.color_enabled() {
                let _ = writeln_stdout("\n  \x1b[1;32mNo problems detected.\x1b[0m\n")?;
            } else {
                let _ = writeln_stdout("\n  No problems detected.\n")?;
            }
        }
        Ok(0)
    } else if failures == 0 {
        if !ui.is_quiet() {
            writeln_stderr(&format!("\n  Completed with {warnings} warning(s).\n"));
        }
        Ok(0)
    } else {
        ui.error(&format!(
            "detected {failures} failure(s) and {warnings} warning(s)"
        ));
        Ok(1)
    }
}
