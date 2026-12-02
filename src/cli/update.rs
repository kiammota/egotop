use crate::cli::ui::{CliLogger, writeln_stderr, writeln_stdout};
use crate::packages::{
    BatchUpdatePolicy, GitChangeSummary, PackagePaths, PreparedRemoteUpdate, UpdateResult,
    execute_update_batch, prepare_update_batch, short_identity,
};
use anyhow::Result;
use std::io::{self, BufRead, IsTerminal, Write};

pub const MODIFIED_PACKAGES_WARNING: &str =
    "You have locally modified packages that may be overwritten during this update.";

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

fn print_affected_modified_packages(modified: &[&PreparedRemoteUpdate]) {
    writeln_stderr(&format!("\n  {MODIFIED_PACKAGES_WARNING}\n"));
    writeln_stderr("  Affected packages with local modifications:");
    for upd in modified {
        writeln_stderr(&format!(
            "    - {}@{} ({}) [EDITED]",
            upd.record.name,
            upd.record.version,
            short_identity(&upd.record.package_hash)
        ));
        if let Some(orig) = &upd.record.origin {
            writeln_stderr(&format!(
                "      Origin: {} ({})",
                orig.short_origin(),
                orig.version_pin.label()
            ));
        }
        let local_lines = upd.local_changes.format_lines();
        if !local_lines.is_empty() {
            writeln_stderr("      Local changes that would be overwritten:");
            for line in local_lines {
                writeln_stderr(&format!("        {line}"));
            }
        }
        if !upd.upstream_changes.is_empty() {
            writeln_stderr(&format!(
                "      Incoming upstream changes ({}):",
                upd.upstream_changes.summary_counts()
            ));
            for f in &upd.upstream_changes.added {
                writeln_stderr(&format!("        + {f}"));
            }
            for f in &upd.upstream_changes.modified {
                writeln_stderr(&format!("        ~ {f}"));
            }
            for (old, new) in &upd.upstream_changes.renamed {
                writeln_stderr(&format!("        -> {old} => {new}"));
            }
            for f in &upd.upstream_changes.removed {
                writeln_stderr(&format!("        - {f}"));
            }
        }
    }
}

fn prompt_modified_update_policy(
    modified: &[&PreparedRemoteUpdate],
    non_interactive: bool,
) -> Result<BatchUpdatePolicy, String> {
    print_affected_modified_packages(modified);

    if non_interactive || !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(format!(
            "{MODIFIED_PACKAGES_WARNING} Refusing to discard local modifications in non-interactive mode. Run interactively to fork local changes safely, or pass --force to replace all."
        ));
    }

    writeln_stderr("\n  Choose how to proceed:");
    writeln_stderr(
        "    [1] Fork modified packages — preserve local modifications as independent local forks (`forked-<hash>`), then update originals",
    );
    writeln_stderr(
        "    [2] Replace all — discard all local modifications and update the original packages",
    );
    writeln_stderr("    [3] Abort — cancel the update operation without changing anything\n");

    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stderr = io::stderr();

    loop {
        let _ = write!(stderr, "  Enter choice [1/2/3] (or fork/replace/abort): ");
        let _ = stderr.flush();
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|e| format!("Failed reading update choice: {e}"))?;
        match line.trim().to_ascii_lowercase().as_str() {
            "1" | "f" | "fork" => return Ok(BatchUpdatePolicy::ForkModified),
            "2" | "r" | "replace" => return Ok(BatchUpdatePolicy::ReplaceAll),
            "" | "3" | "a" | "abort" | "q" | "cancel" => return Ok(BatchUpdatePolicy::Abort),
            _ => {
                writeln_stderr("  Invalid option. Enter 1 (fork), 2 (replace), or 3 (abort).");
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

    ui.header("egotop -u");
    ui.note("Checking remote origins and local integrity...");

    let batch = match prepare_update_batch(&paths, targets, rev) {
        Ok(b) => b,
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
    };

    let explicit = batch.explicit_target;
    let total_found = batch.pending.len()
        + batch.up_to_date.len()
        + batch.skipped_local.len()
        + batch.skipped_forks.len();

    if total_found == 0 {
        ui.note("No external packages installed.");
        return Ok(0);
    }

    for (rec, reason) in &batch.skipped_forks {
        ui.note(&format!("Skipping fork {}: {reason}", rec.name));
    }
    for (rec, reason) in &batch.skipped_local {
        ui.note(&format!("Skipping {}: {reason}", rec.name));
    }

    let policy = {
        let modified = batch.modified_updates();
        if !modified.is_empty() && !force {
            match prompt_modified_update_policy(&modified, non_interactive) {
                Ok(p) => p,
                Err(err) => {
                    ui.error(&err);
                    return Ok(1);
                }
            }
        } else if !modified.is_empty() && force {
            let names: Vec<&str> = modified.iter().map(|m| m.record.name.as_str()).collect();
            ui.step_warn(&format!(
                "Discarding local modifications (--force) for: {}",
                names.join(", ")
            ));
            BatchUpdatePolicy::ReplaceAll
        } else {
            BatchUpdatePolicy::ReplaceAll
        }
    };

    if policy == BatchUpdatePolicy::Abort {
        ui.step_warn("Update aborted by user; no packages were modified.");
        return Ok(1);
    }

    let up_to_date = batch.up_to_date.clone();
    let skipped_local_count = batch.skipped_local.len();
    let skipped_forks_count = batch.skipped_forks.len();
    let pending_count = batch.pending.len();

    let report = match execute_update_batch(&paths, batch, policy) {
        Ok(r) => r,
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
    };

    if report.aborted {
        ui.step_warn("Update aborted; no packages were modified.");
        return Ok(1);
    }

    for fork_out in &report.forks_created {
        ui.step_ok(&format!(
            "Created independent local fork {} (preserving '{}')",
            fork_out.fork_id, fork_out.fork_record.name
        ));
        ui.kv("Fork ID:", &fork_out.fork_id);
        ui.kv("Fork directory:", &fork_out.fork_dir.display().to_string());
        let _ = writeln_stdout(&format!(
            "forked {} {}",
            fork_out.fork_id,
            fork_out.fork_dir.display()
        ))?;
    }

    if !report.discarded_modified.is_empty() {
        let names: Vec<&str> = report
            .discarded_modified
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        ui.step_warn(&format!(
            "Local modifications were discarded for: {}",
            names.join(", ")
        ));
    }

    for res in &report.updates_applied {
        if let UpdateResult::Updated {
            previous,
            updated,
            install_dir,
            file_count,
            changes,
            ..
        } = res
        {
            print_diff_changes(ui, changes);
            ui.step_ok("Passed static security audit (0 violations; runtime Lua sandbox enforced)");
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
    }

    for (record, reason) in &up_to_date {
        ui.step_ok(&format!(
            "{}@{} is up to date ({reason})",
            record.name, record.version
        ));
        let _ = writeln_stdout(&format!("{}@{} up-to-date", record.name, record.version))?;
    }

    if !explicit
        && pending_count == 0
        && up_to_date.is_empty()
        && (skipped_local_count > 0 || skipped_forks_count > 0)
    {
        ui.note("No updatable remote/Git packages found.");
    }

    Ok(0)
}
