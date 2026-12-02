use crate::cli::selector::prompt_select_packages;
use crate::cli::target::{TargetKind, classify_install_target};
use crate::cli::ui::{CliLogger, writeln_stderr, writeln_stdout};
use crate::packages::{
    DiscoveredPackage, FetchedPayload, InstallOutcome, InstallResolution, OriginKind,
    PackageOrigin, PackagePaths, PublishedPackageSummary, VersionPin, activate_configuration,
    discover_packages_in_dir, fetch_remote_source, install_from_directory_with_origin,
    install_from_zip_path_with_origin, is_remote_target, list_published_archives,
    normalize_metadata, short_identity, update_installed_configuration,
};
use anyhow::Result;
use std::path::Path;

fn match_published_archives(
    candidates: &[PublishedPackageSummary],
    query: &str,
) -> Vec<PublishedPackageSummary> {
    let q = query.trim().to_ascii_lowercase();

    if q.len() >= 6 {
        let hash_matches: Vec<_> = candidates
            .iter()
            .filter(|c| c.package_hash.starts_with(&q))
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

fn origin_for_discovered(base: &PackageOrigin, pkg: &DiscoveredPackage) -> PackageOrigin {
    let mut origin = base.clone();
    if pkg.rel_path != "." {
        origin.subpath = Some(pkg.rel_path.clone());
    }
    origin
}

fn handle_resolution(
    ui: &CliLogger,
    paths: &PackagePaths,
    target: &str,
    resolution: Result<InstallResolution, String>,
    no_activate: bool,
    verified_via_hash_file: bool,
) -> Result<bool> {
    match resolution {
        Ok(InstallResolution::Installed(outcome)) => {
            ui.step_ok("Validated manifest and compatibility");
            ui.step_ok("Passed static security audit (0 violations; runtime Lua sandbox enforced)");
            if verified_via_hash_file {
                ui.step_ok("Verified SHA-256 package hash (hash.egotop)");
            } else {
                ui.step_ok("Verified SHA-256 package tree identity");
            }
            ui.step_ok("Installed atomically into ~/.config/egotop/packages/");
            if !no_activate {
                match activate_configuration(paths, &outcome.record.package_hash) {
                    Ok(_) => ui.step_ok(&format!(
                        "Activated configuration: {}@{}",
                        outcome.record.name, outcome.record.version
                    )),
                    Err(err) => ui.step_warn(&format!("Installed, but activation skipped: {err}")),
                }
            }
            print_install_summary(ui, &outcome)?;
            Ok(true)
        }
        Ok(InstallResolution::AlreadyInstalled(rec)) => {
            ui.step_warn(&format!(
                "Configuration {}@{} ({}) is already installed.",
                rec.name,
                rec.version,
                short_identity(&rec.package_hash)
            ));
            if !no_activate && activate_configuration(paths, &rec.package_hash).is_ok() {
                ui.step_ok(&format!("Activated {}@{}", rec.name, rec.version));
            }
            let _ = writeln_stdout(&format!("{}@{}", rec.name, rec.version))?;
            Ok(true)
        }
        Ok(InstallResolution::Ambiguous(candidates)) => {
            ui.error(&format!(
                "multiple published packages match '{target}'; specify name@version or package hash"
            ));
            for c in candidates {
                writeln_stderr(&format!(
                    "  {}@{}  by {}  ({})",
                    c.manifest.package.name,
                    c.manifest.package.version,
                    c.manifest.package.authors_display(),
                    short_identity(&c.package_hash)
                ));
            }
            Ok(false)
        }
        Ok(InstallResolution::NotFound(query)) => {
            ui.error(&format!(
                "published package '{query}' not found in '{}'",
                paths.publishes_dir.display()
            ));
            Ok(false)
        }
        Err(err) => {
            ui.error(&err);
            Ok(false)
        }
    }
}

fn print_install_summary(ui: &CliLogger, outcome: &InstallOutcome) -> Result<()> {
    ui.success("Installed successfully!");
    ui.kv(
        "Package:",
        &format!("{}@{}", outcome.record.name, outcome.record.version),
    );
    ui.kv("Authors:", &outcome.record.authors_display());
    if let Some(orig) = &outcome.record.origin {
        let mut origin_desc = orig.short_origin().to_string();
        if let Some(sub) = &orig.subpath
            && sub != "."
        {
            origin_desc = format!("{origin_desc} ({sub})");
        }
        ui.kv("Origin:", &origin_desc);
        if orig.kind == OriginKind::Git {
            let ref_info = match &orig.resolved_commit {
                Some(sha) => format!(
                    "{} [{}]",
                    orig.version_pin.label(),
                    &sha[..sha.len().min(10)]
                ),
                None => orig.version_pin.label(),
            };
            ui.kv("Version pin:", &ref_info);
        }
    }
    ui.kv("Hash:", short_identity(&outcome.record.package_hash));
    ui.kv("Files:", &outcome.file_count.to_string());
    ui.note(&format!("Directory: {}", outcome.install_dir.display()));
    ui.note("Switch anytime with :config <name> or restore original with :configs off");

    let _ = writeln_stdout(&format!(
        "{}@{} {}",
        outcome.record.name,
        outcome.record.version,
        outcome.install_dir.display()
    ))?;
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct InstallFlags {
    force: bool,
    no_activate: bool,
    non_interactive: bool,
}

fn install_discovered_list(
    ui: &CliLogger,
    paths: &PackagePaths,
    target_label: &str,
    discovered: &[DiscoveredPackage],
    base_origin: &PackageOrigin,
    require_hash_file: bool,
    flags: InstallFlags,
) -> Result<bool> {
    let selected_indices = if discovered.len() == 1 {
        vec![0]
    } else {
        match prompt_select_packages(discovered, ui.color_enabled(), flags.non_interactive) {
            Ok(indices) => indices,
            Err(err) => {
                ui.error(&err);
                return Ok(false);
            }
        }
    };

    for &idx in &selected_indices {
        let pkg = &discovered[idx];
        let pkg_origin = origin_for_discovered(base_origin, pkg);
        let has_hash = pkg.abs_dir.join("hash.egotop").is_file();
        let res = if flags.force {
            update_installed_configuration(paths, &pkg.abs_dir, true).map(|mut outcome| {
                let mut stored = pkg_origin.clone();
                if stored.upstream_package_hash.is_none() {
                    stored.upstream_package_hash = Some(outcome.record.package_hash.clone());
                }
                let _ = crate::packages::save_origin_metadata(&outcome.install_dir, &stored);
                outcome.record.origin = Some(stored);
                InstallResolution::Installed(outcome)
            })
        } else {
            install_from_directory_with_origin(
                paths,
                &pkg.abs_dir,
                Some(&pkg_origin),
                require_hash_file,
            )
        };
        if !handle_resolution(
            ui,
            paths,
            target_label,
            res,
            flags.no_activate,
            require_hash_file || has_hash,
        )? {
            return Ok(false);
        }
    }

    Ok(true)
}

pub fn install_command(
    ui: &CliLogger,
    targets: &[String],
    rev: Option<&str>,
    force: bool,
    no_activate: bool,
    non_interactive: bool,
) -> Result<i32> {
    let paths = PackagePaths::default_paths();
    let flags = InstallFlags {
        force,
        no_activate,
        non_interactive,
    };

    for target in targets {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            ui.error("install target cannot be empty");
            return Ok(1);
        }

        ui.header("egotop -i");
        ui.subtitle(&format!("Installing {trimmed}"));

        if is_remote_target(trimmed) {
            ui.note("Fetching remote source...");
            let fetched = match fetch_remote_source(trimmed, rev) {
                Ok(f) => f,
                Err(err) => {
                    ui.error(&err);
                    return Ok(1);
                }
            };
            match &fetched.payload {
                FetchedPayload::ZipArchive { zip_path } => {
                    let res = if force {
                        update_installed_configuration(&paths, zip_path, true).map(|mut outcome| {
                            let mut stored = fetched.origin_template.clone();
                            if stored.upstream_package_hash.is_none() {
                                stored.upstream_package_hash =
                                    Some(outcome.record.package_hash.clone());
                            }
                            let _ = crate::packages::save_origin_metadata(
                                &outcome.install_dir,
                                &stored,
                            );
                            outcome.record.origin = Some(stored);
                            InstallResolution::Installed(outcome)
                        })
                    } else {
                        install_from_zip_path_with_origin(
                            &paths,
                            zip_path,
                            Some(&fetched.origin_template),
                        )
                    };
                    if !handle_resolution(ui, &paths, trimmed, res, no_activate, true)? {
                        return Ok(1);
                    }
                }
                FetchedPayload::Directory {
                    discovered,
                    require_hash_file,
                    ..
                } => {
                    if !install_discovered_list(
                        ui,
                        &paths,
                        trimmed,
                        discovered,
                        &fetched.origin_template,
                        *require_hash_file,
                        flags,
                    )? {
                        return Ok(1);
                    }
                }
            }
            continue;
        }

        if rev.is_some() {
            ui.error("'--rev' can only be used with remote Git/GitHub sources");
            return Ok(1);
        }

        match classify_install_target(trimmed) {
            TargetKind::Path => {
                let path = Path::new(trimmed);
                if path.is_dir() {
                    let canon = path
                        .canonicalize()
                        .unwrap_or_else(|_| path.to_path_buf())
                        .to_string_lossy()
                        .to_string();
                    let local_origin = PackageOrigin {
                        kind: OriginKind::LocalDir,
                        source_url: canon,
                        display_source: Some(trimmed.to_string()),
                        repository: None,
                        subpath: None,
                        version_pin: VersionPin::Latest,
                        resolved_commit: None,
                        upstream_package_hash: None,
                        fork: None,
                    };
                    if path.join("manifest.toml").is_file() {
                        let has_hash = path.join("hash.egotop").is_file();
                        let res = if force {
                            update_installed_configuration(&paths, path, true)
                                .map(InstallResolution::Installed)
                        } else {
                            install_from_directory_with_origin(
                                &paths,
                                path,
                                Some(&local_origin),
                                false,
                            )
                        };
                        if !handle_resolution(ui, &paths, trimmed, res, no_activate, has_hash)? {
                            return Ok(1);
                        }
                    } else {
                        let discovered = match discover_packages_in_dir(path, None) {
                            Ok(pkgs) => pkgs,
                            Err(err) => {
                                ui.error(&err);
                                return Ok(1);
                            }
                        };
                        if !install_discovered_list(
                            ui,
                            &paths,
                            trimmed,
                            &discovered,
                            &local_origin,
                            false,
                            flags,
                        )? {
                            return Ok(1);
                        }
                    }
                } else {
                    let local_origin = PackageOrigin {
                        kind: OriginKind::LocalZip,
                        source_url: path
                            .canonicalize()
                            .unwrap_or_else(|_| path.to_path_buf())
                            .to_string_lossy()
                            .to_string(),
                        display_source: Some(trimmed.to_string()),
                        repository: None,
                        subpath: None,
                        version_pin: VersionPin::Latest,
                        resolved_commit: None,
                        upstream_package_hash: None,
                        fork: None,
                    };
                    let res = if force {
                        update_installed_configuration(&paths, path, true)
                            .map(InstallResolution::Installed)
                    } else {
                        install_from_zip_path_with_origin(&paths, path, Some(&local_origin))
                    };
                    if !handle_resolution(ui, &paths, trimmed, res, no_activate, true)? {
                        return Ok(1);
                    }
                }
            }
            TargetKind::Name => {
                let candidates = match list_published_archives(&paths.publishes_dir) {
                    Ok(c) => c,
                    Err(err) => {
                        ui.error(&err);
                        return Ok(1);
                    }
                };
                let matches = match_published_archives(&candidates, trimmed);
                let res = match matches.len() {
                    0 => Ok(InstallResolution::NotFound(trimmed.to_string())),
                    1 => {
                        let archive = &matches[0].archive_path;
                        let pub_origin = PackageOrigin {
                            kind: OriginKind::PublishedArchive,
                            source_url: archive.to_string_lossy().to_string(),
                            display_source: Some(trimmed.to_string()),
                            repository: None,
                            subpath: None,
                            version_pin: VersionPin::Latest,
                            resolved_commit: None,
                            upstream_package_hash: None,
                            fork: None,
                        };
                        if force {
                            update_installed_configuration(&paths, archive, true)
                                .map(InstallResolution::Installed)
                        } else {
                            install_from_zip_path_with_origin(&paths, archive, Some(&pub_origin))
                        }
                    }
                    _ => Ok(InstallResolution::Ambiguous(matches)),
                };
                if !handle_resolution(ui, &paths, trimmed, res, no_activate, true)? {
                    return Ok(1);
                }
            }
        }
    }

    Ok(0)
}
