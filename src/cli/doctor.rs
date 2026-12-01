use crate::cli::ui::CliLogger;
use crate::packages::{DoctorStatus, PackagePaths, diagnose_configuration};
use anyhow::Result;
use clap::Args;
use std::path::Path;

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Optional installed configuration name or identity hash to diagnose
    #[arg(value_name = "CONFIG")]
    pub target: Option<String>,
}

pub fn handle(args: DoctorArgs, config_override: Option<&Path>) -> Result<i32> {
    let ui = CliLogger::detect();
    let mut paths = PackagePaths::default_paths();
    if let Some(custom) = config_override {
        paths.original_config_path = custom.to_path_buf();
        if let Some(parent) = custom.parent().filter(|p| !p.as_os_str().is_empty()) {
            paths.root_dir = parent.to_path_buf();
            paths.configs_dir = parent.join("configs");
            paths.registry_path = parent.join("registry.toml");
        }
    }
    let report = diagnose_configuration(&paths, args.target.as_deref());

    ui.header("EGOTOP DOCTOR");
    ui.note("egotop doctor — installation & configuration diagnostics");

    for check in &report.checks {
        let line = match &check.detail {
            Some(detail) => format!("{} ({detail})", check.label),
            None => check.label.clone(),
        };
        match check.status {
            DoctorStatus::Ok => println!("  [OK] {line}"),
            DoctorStatus::Warn => println!("  [WARN] {line}"),
            DoctorStatus::Fail => println!("  [FAIL] {line}"),
        }
    }

    println!();
    ui.kv("Configuration:", &report.target_name);
    ui.kv("Version:", &report.target_version);

    let failures = report.failure_count();
    let warnings = report.warning_count();
    if failures == 0 && warnings == 0 {
        ui.success("No problems detected.");
        Ok(0)
    } else if failures == 0 {
        println!("\n  Completed with {warnings} warning(s).\n");
        Ok(0)
    } else {
        println!("\n  Detected {failures} failure(s) and {warnings} warning(s).\n");
        Ok(1)
    }
}
