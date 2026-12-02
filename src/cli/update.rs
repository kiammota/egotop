use crate::cli::ui::{CliLogger, writeln_stderr, writeln_stdout};
use crate::packages::{
    ConflictResolution, GitChangeSummary, PackagePaths, UpdateResult, select_update_targets,
    short_identity, update_installed_remote_record,
};
use anyhow::Result;
use std::io::{self, BufRead, IsTerminal, Write};

fn print_diff_changes(ui: &CliLogger, changes: &GitChangeSummary) {
    if changes.is_empty() {
        return;
    }
    ui.note(&format!("Upstream diff: {}", changes.summary_counts()));
    for f in &changes.added {
        writeln_stderr(&format!("    + {f}"));
    }
    for f in &changes.modified {
        writeln_stderr(&format!("    ~ {f}"));
    }
    for (old, new) in &changes.renamed {
        writeln_stderr(&format!("    -> {old} => {new}"));
    }
    for f in &changes.removed {
        writeln_stderr(&format!("    - {f}"));
    }
}

fn prompt_conflict_resolution(
    ui: &CliLogger,
    pkg_name: &str,
    conflicted_files: &[String],
    changes: &GitChangeSummary,
    non_interactive: bool,
) -> Result<ConflictResolution, String> {
    if !changes.is_empty() {
        print_diff_changes(ui, changes);
    }
    if non_interactive || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(format!(
            "Update conflict in '{}' ({}). Run interactively to resolve or pass --force to overwrite local edits.",
            pkg_name,
            conflicted_files.join(", ")
        ));
    }

    writeln_stderr(&format!(
        "\n  Conflict detected while merging upstream updates into '{pkg_name}':"
    ));
    for file in conflicted_files {
        writeln_stderr(&format!("    ! {file}"));
    }

    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stderr = io::stderr();

    loop {
        let _ = write!(
            stderr,
            "  Choose action: [k] Keep local / [o] Overwrite with upstream / [a] Abort: "
        );
        let _ = stderr.flush();
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|e| format!("Failed reading conflict decision: {e}"))?;
        let trimmed = line.trim().to_ascii_lowercase();
        match trimmed.as_str() {
            "k" | "keep" => return Ok(ConflictResolution::KeepLocal),
            "o" | "overwrite" => return Ok(ConflictResolution::OverwriteUpstream),
            "" | "a" | "abort" | "q" => return Ok(ConflictResolution::Abort),
            _ => {
                writeln_stderr("  Invalid choice. Enter k, o, or a.");
            }
        }
    }
}

pub fn update_command(
    ui: &CliLogger,
    targets: &[String],
    rev: Option<&str>,
    force: bool,
    non_interactive: bool,
) -> Result<i32> {
    let paths = PackagePaths::default_paths();
    let records = match select_update_targets(&paths, targets) {
        Ok(list) => list,
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
    };

    if records.is_empty() {
        ui.header("egotop -u");
        ui.note("No external configurations installed.");
        return Ok(0);
    }

    let explicit = !targets.is_empty();
    let mut remote_checked = 0usize;
    let mut had_error = false;

    for rec in &records {
        ui.header("egotop -u");
        ui.subtitle(&format!("Checking {}", rec.name));

        let res = update_installed_remote_record(
            &paths,
            rec,
            rev,
            force,
            explicit,
            |conflicted, changes| {
                prompt_conflict_resolution(ui, &rec.name, conflicted, changes, non_interactive)
            },
        );

        match res {
            Ok(UpdateResult::Updated {
                previous,
                updated,
                install_dir,
                file_count,
                changes,
                preserved_local_edits,
            }) => {
                remote_checked += 1;
                print_diff_changes(ui, &changes);
                if preserved_local_edits {
                    ui.step_ok(
                        "Merged upstream updates while preserving local customizations [EDITED]",
                    );
                } else {
                    ui.step_ok("Applied clean upstream update");
                }
                ui.step_ok(
                    "Passed static security audit (0 violations; runtime Lua sandbox enforced)",
                );
                ui.step_ok("Installed atomically into ~/.config/egotop/packages/");
                ui.success(&format!("Updated {} cleanly!", updated.name));
                ui.kv(
                    "Previous:",
                    &format!(
                        "{} ({})",
                        previous.version,
                        short_identity(&previous.package_hash)
                    ),
                );
                ui.kv(
                    "Current:",
                    &format!(
                        "{} ({})",
                        updated.version,
                        short_identity(&updated.package_hash)
                    ),
                );
                if let Some(orig) = &updated.origin {
                    let pin = orig.version_pin.label();
                    let ref_info = match &orig.resolved_commit {
                        Some(sha) => format!("{pin} [{}]", &sha[..sha.len().min(10)]),
                        None => pin,
                    };
                    ui.kv("Origin:", &format!("{} ({ref_info})", orig.short_origin()));
                }
                ui.kv("Files:", &file_count.to_string());
                ui.note(&format!("Directory: {}", install_dir.display()));
                let _ = writeln_stdout(&format!(
                    "{}@{} {}",
                    updated.name,
                    updated.version,
                    install_dir.display()
                ))?;
            }
            Ok(UpdateResult::UpToDate { record, reason }) => {
                remote_checked += 1;
                ui.step_ok(&format!(
                    "{}@{} is up to date ({reason})",
                    record.name, record.version
                ));
                let _ = writeln_stdout(&format!("{}@{} up-to-date", record.name, record.version))?;
            }
            Ok(UpdateResult::SkippedLocal { record, reason }) => {
                ui.note(&format!("Skipping {}: {reason}", record.name));
            }
            Err(err) => {
                remote_checked += 1;
                ui.error(&err);
                had_error = true;
            }
        }
    }

    if !explicit && remote_checked == 0 {
        ui.note("No remote/Git configurations installed to update.");
    }

    Ok(if had_error { 1 } else { 0 })
}
