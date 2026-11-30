use crate::cli::ui::CliLogger;
use crate::packages::{DoctorStatus, PackagePaths, diagnose_configuration};
use anyhow::Result;
use clap::Args;

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Optional installed configuration name or identity hash to diagnose
    pub config: Option<String>,
}

pub fn handle(args: DoctorArgs) -> Result<i32> {
    let ui = CliLogger::detect();
    let paths = PackagePaths::default_paths();
    let report = diagnose_configuration(&paths, args.config.as_deref());

    ui.header("EGOTOP DOCTOR");

    for check in &report.checks {
        let line = match &check.detail {
            Some(detail) => format!("{} ({detail})", check.label),
            None => check.label.clone(),
        };
        match check.status {
            DoctorStatus::Ok => ui.step_ok(&line),
            DoctorStatus::Warn => ui.step_warn(&line),
            DoctorStatus::Fail => ui.step_err(&line),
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
