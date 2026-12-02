use crate::lua::load_lua_config_str;
use crate::packages::archive::{
    copy_managed_package_tree, count_regular_files, extract_and_verify_zip_with_limits,
    is_official_dependency_available, next_temp_suffix,
};
use crate::packages::identity::{
    compute_package_hash_dir_with_deadline, config_dir_name, hash_mismatch_error,
    hash_missing_error, read_and_parse_hash_file,
};
use crate::packages::limits::{DEFAULT_SECURITY_LIMITS, HASH_FILE_NAME};
use crate::packages::manager::{
    PackagePaths, ProfileResolution, inspect_local_modifications, list_installed_configs,
    resolve_installed_config,
};
use crate::packages::manifest::{
    CURRENT_EGOTOP_VERSION, ConfigRegistry, InstalledConfigRecord, OriginKind, PackageManifest,
    PackageOrigin, VersionPin, check_egotop_compatibility, save_origin_metadata,
};
use crate::packages::remote::{
    FetchedPayload, RemoteStagingDir, checkout_git_ref, fetch_remote_source, run_git,
};
use crate::packages::security::audit_package_directory_with_limits;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitChangeSummary {
    pub added: Vec<String>,
    pub modified: Vec<String>,
    pub renamed: Vec<(String, String)>,
    pub removed: Vec<String>,
}

impl GitChangeSummary {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.modified.is_empty()
            && self.renamed.is_empty()
            && self.removed.is_empty()
    }

    pub fn summary_counts(&self) -> String {
        let mut parts = Vec::new();
        if !self.added.is_empty() {
            parts.push(format!("+{} added", self.added.len()));
        }
        if !self.modified.is_empty() {
            parts.push(format!("~{} modified", self.modified.len()));
        }
        if !self.renamed.is_empty() {
            parts.push(format!("->{} renamed", self.renamed.len()));
        }
        if !self.removed.is_empty() {
            parts.push(format!("-{} removed", self.removed.len()));
        }
        if parts.is_empty() {
            "no file changes".to_string()
        } else {
            parts.join(", ")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictResolution {
    KeepLocal,
    OverwriteUpstream,
    Abort,
}

#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum UpdateResult {
    Updated {
        previous: InstalledConfigRecord,
        updated: InstalledConfigRecord,
        install_dir: PathBuf,
        file_count: usize,
        changes: GitChangeSummary,
        preserved_local_edits: bool,
    },
    UpToDate {
        record: InstalledConfigRecord,
        reason: String,
    },
    SkippedLocal {
        record: InstalledConfigRecord,
        reason: String,
    },
}

/// Resolves installed package records targeted by `egotop -u [targets...]`.
pub fn select_update_targets(
    paths: &PackagePaths,
    targets: &[String],
) -> Result<Vec<InstalledConfigRecord>, String> {
    if targets.is_empty() {
        let (all, _) = list_installed_configs(paths)?;
        return Ok(all);
    }

    let mut selected = Vec::new();
    let mut seen_hashes = BTreeSet::new();
    for query in targets {
        let rec = match resolve_installed_config(paths, query)? {
            ProfileResolution::Found(r) => r,
            ProfileResolution::NotFound(q) => {
                return Err(format!("Installed configuration '{q}' not found"));
            }
            ProfileResolution::Ambiguous(candidates) => {
                let list = candidates
                    .iter()
                    .map(|c| {
                        let orig = c
                            .origin
                            .as_ref()
                            .map(|o| format!(", {}", o.short_origin()))
                            .unwrap_or_default();
                        format!(
                            "{}@{} ({}{})",
                            c.name,
                            c.version,
                            &c.package_hash[..c.package_hash.len().min(12)],
                            orig
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(format!(
                    "Ambiguous configuration '{query}'; specify package hash prefix or origin: {list}"
                ));
            }
        };
        if seen_hashes.insert(rec.package_hash.clone()) {
            selected.push(rec);
        }
    }
    Ok(selected)
}

fn parse_git_diff_summary(diff_stdout: &str, subpath: Option<&str>) -> GitChangeSummary {
    let mut summary = GitChangeSummary::default();
    let sub_prefix = subpath
        .filter(|s| !s.is_empty() && *s != ".")
        .map(|s| format!("{}/", s.trim_end_matches('/')));

    let strip_sub = |p: &str| -> Option<String> {
        match &sub_prefix {
            Some(pref) => p.strip_prefix(pref).map(str::to_string),
            None => Some(p.to_string()),
        }
    };

    for line in diff_stdout.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 2 {
            continue;
        }
        let status = cols[0];
        if status.starts_with('R') && cols.len() >= 3 {
            let old_rel = strip_sub(cols[1]).unwrap_or_else(|| cols[1].to_string());
            let new_rel = strip_sub(cols[2]).unwrap_or_else(|| cols[2].to_string());
            summary.renamed.push((old_rel, new_rel));
        } else {
            let Some(rel) = strip_sub(cols[1]) else {
                continue;
            };
            if rel.starts_with('.') || rel == HASH_FILE_NAME {
                continue;
            }
            if status.starts_with('A') {
                summary.added.push(rel);
            } else if status.starts_with('M') {
                summary.modified.push(rel);
            } else if status.starts_with('D') {
                summary.removed.push(rel);
            }
        }
    }

    summary
}

fn compute_git_diff_summary(
    repo_url: &str,
    base_commit: &str,
    target_commit: &str,
    subpath: Option<&str>,
) -> Result<GitChangeSummary, String> {
    let ws = RemoteStagingDir::create("egotop-diff")?;
    let repo_dir = ws.path().join("repo");
    fs::create_dir_all(&repo_dir)
        .map_err(|e| format!("Cannot create git diff dir '{}': {e}", repo_dir.display()))?;
    run_git(Some(&repo_dir), &["init", "--quiet"])?;
    run_git(
        Some(&repo_dir),
        &["remote", "add", "origin", "--", repo_url],
    )?;

    let base_ok = run_git(
        Some(&repo_dir),
        &["fetch", "--depth", "1", "origin", base_commit],
    )
    .is_ok()
        && run_git(
            Some(&repo_dir),
            &["fetch", "--depth", "1", "origin", target_commit],
        )
        .is_ok();
    if !base_ok {
        run_git(Some(&repo_dir), &["fetch", "origin"])?;
    }

    let mut args = vec!["diff", "--name-status", "-M", base_commit, target_commit];
    if let Some(sub) = subpath
        && !sub.is_empty()
        && sub != "."
    {
        args.push("--");
        args.push(sub);
    }

    let stdout = run_git(Some(&repo_dir), &args)?;
    Ok(parse_git_diff_summary(&stdout, subpath))
}

fn resolve_pkg_subdir(repo_dir: &Path, subpath: Option<&str>) -> Result<PathBuf, String> {
    match subpath {
        Some(sub) if !sub.is_empty() && sub != "." => {
            let p = repo_dir.join(sub);
            if !p.is_dir() {
                return Err(format!(
                    "Package subpath '{sub}' no longer exists in upstream commit"
                ));
            }
            Ok(p)
        }
        _ => Ok(repo_dir.to_path_buf()),
    }
}

fn clear_non_dot_files(dir: &Path) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("Cannot read '{}': {e}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            fs::remove_dir_all(&path)
                .map_err(|e| format!("Cannot remove '{}': {e}", path.display()))?;
        } else {
            fs::remove_file(&path)
                .map_err(|e| format!("Cannot remove '{}': {e}", path.display()))?;
        }
    }
    Ok(())
}

/// Copies all managed files EXCEPT `hash.egotop` and dotfiles so Git 3-way merges
/// compare pure package content (not hash metadata files).
fn copy_content_tree_without_hash(src: &Path, dst: &Path) -> Result<(), String> {
    copy_managed_package_tree(src, dst, &DEFAULT_SECURITY_LIMITS)?;
    let hash_file = dst.join(HASH_FILE_NAME);
    if hash_file.exists() {
        fs::remove_file(&hash_file)
            .map_err(|e| format!("Cannot remove temporary hash file: {e}"))?;
    }
    Ok(())
}

fn run_git_three_way_merge<F>(
    base_pkg_dir: &Path,
    local_pkg_dir: &Path,
    upstream_pkg_dir: &Path,
    out_merged_dir: &Path,
    changes: &GitChangeSummary,
    resolve_conflict: &mut F,
) -> Result<bool, String>
where
    F: FnMut(&[String], &GitChangeSummary) -> Result<ConflictResolution, String>,
{
    let ws = RemoteStagingDir::create("egotop-merge")?;
    let work = ws.path().join("worktree");
    fs::create_dir_all(&work).map_err(|e| format!("Cannot create merge workspace: {e}"))?;

    run_git(Some(&work), &["init", "--quiet"])?;
    run_git(Some(&work), &["config", "user.name", "egotop"])?;
    run_git(Some(&work), &["config", "user.email", "egotop@localhost"])?;
    run_git(Some(&work), &["config", "merge.renames", "true"])?;
    run_git(Some(&work), &["config", "merge.renameLimit", "1000"])?;

    // Commit 1: common ancestor (`base`)
    copy_content_tree_without_hash(base_pkg_dir, &work)?;
    run_git(Some(&work), &["add", "-A"])?;
    run_git(
        Some(&work),
        &["commit", "--quiet", "--allow-empty", "-m", "base"],
    )?;

    // Branch `upstream`
    run_git(Some(&work), &["checkout", "--quiet", "-b", "upstream"])?;
    clear_non_dot_files(&work)?;
    copy_content_tree_without_hash(upstream_pkg_dir, &work)?;
    run_git(Some(&work), &["add", "-A"])?;
    run_git(
        Some(&work),
        &["commit", "--quiet", "--allow-empty", "-m", "upstream"],
    )?;

    // Branch `local` from base
    run_git(
        Some(&work),
        &["checkout", "--quiet", "-b", "local", "HEAD~1"],
    )?;
    clear_non_dot_files(&work)?;
    copy_content_tree_without_hash(local_pkg_dir, &work)?;
    run_git(Some(&work), &["add", "-A"])?;
    run_git(
        Some(&work),
        &["commit", "--quiet", "--allow-empty", "-m", "local"],
    )?;

    // 3-way merge `upstream` into `local`
    let merge_attempt = run_git(
        Some(&work),
        &["merge", "--no-commit", "--no-ff", "upstream"],
    );

    if merge_attempt.is_err() {
        let conflicted_raw = run_git(Some(&work), &["diff", "--name-only", "--diff-filter=U"])?;
        let conflicted: Vec<String> = conflicted_raw
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        if !conflicted.is_empty() {
            match resolve_conflict(&conflicted, changes)? {
                ConflictResolution::Abort => {
                    return Err("Update aborted due to merge conflicts; local configuration left untouched.".to_string());
                }
                ConflictResolution::KeepLocal => {
                    for rel in &conflicted {
                        if local_pkg_dir.join(rel).is_file() {
                            run_git(Some(&work), &["checkout", "--ours", "--", rel])?;
                        } else {
                            let _ = run_git(Some(&work), &["rm", "-f", "--quiet", "--", rel]);
                        }
                    }
                }
                ConflictResolution::OverwriteUpstream => {
                    for rel in &conflicted {
                        if upstream_pkg_dir.join(rel).is_file() {
                            run_git(Some(&work), &["checkout", "--theirs", "--", rel])?;
                        } else {
                            let _ = run_git(Some(&work), &["rm", "-f", "--quiet", "--", rel]);
                        }
                    }
                }
            }
        } else {
            return Err("Git 3-way merge failed cleanly without producing resolvable conflict list; aborting safely.".to_string());
        }
    }

    fs::create_dir_all(out_merged_dir)
        .map_err(|e| format!("Cannot create staging directory: {e}"))?;
    copy_managed_package_tree(&work, out_merged_dir, &DEFAULT_SECURITY_LIMITS)?;

    // Preserve upstream's `hash.egotop` if present so baseline identity matches upstream.
    let upstream_hash_file = upstream_pkg_dir.join(HASH_FILE_NAME);
    if upstream_hash_file.is_file() {
        fs::copy(&upstream_hash_file, out_merged_dir.join(HASH_FILE_NAME))
            .map_err(|e| format!("Failed copying upstream hash.egotop: {e}"))?;
    }

    Ok(true)
}

fn validate_and_swap_staged_update(
    paths: &PackagePaths,
    old_record: &InstalledConfigRecord,
    staging_dir: &Path,
    new_origin: PackageOrigin,
    upstream_hash: &str,
    changes: GitChangeSummary,
    preserved_local_edits: bool,
) -> Result<UpdateResult, String> {
    let manifest = PackageManifest::load_from_path(&staging_dir.join("manifest.toml"))?;
    check_egotop_compatibility(&manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;
    audit_package_directory_with_limits(staging_dir, &DEFAULT_SECURITY_LIMITS)?.into_result()?;
    for dep in &manifest.dependencies.official {
        if !is_official_dependency_available(dep) {
            return Err(format!("Missing official dependency '{dep}'"));
        }
    }
    let lua_path = staging_dir.join("egotop.lua");
    let lua_src = fs::read_to_string(&lua_path)
        .map_err(|e| format!("Updated package missing egotop.lua: {e}"))?;
    load_lua_config_str(&lua_src, "egotop.lua", Some(staging_dir))
        .map_err(|e| format!("Updated configuration Lua validation failed: {e}"))?;

    let file_count = count_regular_files(staging_dir);
    let new_dir_name = config_dir_name(&manifest.package.name, upstream_hash);
    let new_final_dir = paths.packages_dir.join(&new_dir_name);
    let old_dir = paths.packages_dir.join(&old_record.dir_name);

    let suffix = next_temp_suffix();
    let backup_new = paths.packages_dir.join(format!(".update-newbak-{suffix}"));
    let backup_old = paths.packages_dir.join(format!(".update-oldbak-{suffix}"));

    // Move aside any pre-existing directory at new_final_dir OR old_dir cleanly with rollback.
    let had_old = old_dir.is_dir();
    let old_same_as_new = old_dir == new_final_dir;
    let had_existing_new = !old_same_as_new && new_final_dir.is_dir();

    if had_old {
        fs::rename(&old_dir, &backup_old)
            .map_err(|e| format!("Failed backing up previous installation: {e}"))?;
    }
    if had_existing_new && let Err(err) = fs::rename(&new_final_dir, &backup_new) {
        if had_old {
            let _ = fs::rename(&backup_old, &old_dir);
        }
        return Err(format!("Failed preparing update destination: {err}"));
    }

    if let Err(err) = fs::rename(staging_dir, &new_final_dir) {
        if had_existing_new {
            let _ = fs::rename(&backup_new, &new_final_dir);
        }
        if had_old {
            let _ = fs::rename(&backup_old, &old_dir);
        }
        return Err(format!(
            "Failed activating updated package directory: {err}"
        ));
    }

    if let Err(err) = save_origin_metadata(&new_final_dir, &new_origin) {
        let _ = fs::remove_dir_all(&new_final_dir);
        if had_existing_new {
            let _ = fs::rename(&backup_new, &new_final_dir);
        }
        if had_old {
            let _ = fs::rename(&backup_old, &old_dir);
        }
        return Err(err);
    }

    if had_old {
        let _ = fs::remove_dir_all(&backup_old);
    }
    if had_existing_new {
        let _ = fs::remove_dir_all(&backup_new);
    }

    // Preserve active status seamlessly if the updated package was previously active.
    let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
        .ok()
        .and_then(|r| r.active_package);
    let next_active = match prev_active {
        Some(active) if active == old_record.package_hash => Some(upstream_hash.to_string()),
        other => other,
    };
    let registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, next_active)?;
    registry.save(&paths.registry_path)?;

    let updated_record = InstalledConfigRecord {
        name: manifest.package.name,
        version: manifest.package.version,
        authors: manifest.package.authors,
        description: manifest.package.description,
        license: manifest.package.license,
        package_hash: upstream_hash.to_string(),
        dir_name: new_dir_name,
        origin: Some(new_origin),
    };

    Ok(UpdateResult::Updated {
        previous: old_record.clone(),
        updated: updated_record,
        install_dir: new_final_dir,
        file_count,
        changes,
        preserved_local_edits,
    })
}

/// Updates a single installed configuration record using its stored `PackageOrigin`
/// (or switching refs if `rev_override` is supplied).
pub fn update_installed_remote_record<F>(
    paths: &PackagePaths,
    record: &InstalledConfigRecord,
    rev_override: Option<&str>,
    force: bool,
    explicit_target: bool,
    mut resolve_conflict: F,
) -> Result<UpdateResult, String>
where
    F: FnMut(&[String], &GitChangeSummary) -> Result<ConflictResolution, String>,
{
    let Some(origin) = &record.origin else {
        let msg = format!(
            "Configuration '{}' has no recorded remote origin.",
            record.name
        );
        return if explicit_target {
            Err(msg)
        } else {
            Ok(UpdateResult::SkippedLocal {
                record: record.clone(),
                reason: msg,
            })
        };
    };

    if !origin.is_remote_updatable() {
        let msg = format!(
            "Configuration '{}' was installed from a local source ({}) and cannot be updated remotely.",
            record.name, origin.source_url
        );
        return if explicit_target {
            Err(msg)
        } else {
            Ok(UpdateResult::SkippedLocal {
                record: record.clone(),
                reason: msg,
            })
        };
    }

    let installed_dir = paths.packages_dir.join(&record.dir_name);
    let edit_status = inspect_local_modifications(&installed_dir, Some(record))?;

    match origin.kind {
        OriginKind::Git => update_git_record(
            paths,
            record,
            origin,
            &installed_dir,
            edit_status.is_edited,
            rev_override,
            force,
            &mut resolve_conflict,
        ),
        OriginKind::DirectZip | OriginKind::DirectHosted => {
            if rev_override.is_some() {
                return Err(format!(
                    "'--rev' cannot be used with non-Git remote package '{}'",
                    record.name
                ));
            }
            update_direct_http_record(
                paths,
                record,
                origin,
                &installed_dir,
                edit_status.is_edited,
                force,
                &mut resolve_conflict,
            )
        }
        _ => unreachable!(),
    }
}

#[allow(clippy::too_many_arguments)]
fn update_git_record<F>(
    paths: &PackagePaths,
    record: &InstalledConfigRecord,
    origin: &PackageOrigin,
    installed_dir: &Path,
    is_edited: bool,
    rev_override: Option<&str>,
    force: bool,
    resolve_conflict: &mut F,
) -> Result<UpdateResult, String>
where
    F: FnMut(&[String], &GitChangeSummary) -> Result<ConflictResolution, String>,
{
    if rev_override.is_none() {
        match &origin.version_pin {
            VersionPin::Commit(c) => {
                return Ok(UpdateResult::UpToDate {
                    record: record.clone(),
                    reason: format!(
                        "pinned to commit {} (pass --rev <ref> to switch)",
                        &c[..c.len().min(10)]
                    ),
                });
            }
            VersionPin::Tag(t) if origin.resolved_commit.is_some() => {
                // Re-check remote tag OID only if needed? Tags are version pins; keep pinned cleanly!
                return Ok(UpdateResult::UpToDate {
                    record: record.clone(),
                    reason: format!("pinned to tag '{t}' (pass --rev <ref> to upgrade)"),
                });
            }
            _ => {}
        }
    }

    let repo_url = origin.repository.as_deref().unwrap_or(&origin.source_url);
    let target_ref_storage: Option<String> =
        rev_override
            .map(str::to_string)
            .or_else(|| match &origin.version_pin {
                VersionPin::Branch(b) => Some(b.clone()),
                VersionPin::Tag(t) => Some(t.clone()),
                VersionPin::Commit(c) => Some(c.clone()),
                VersionPin::Latest => None,
            });

    let ws = RemoteStagingDir::create("egotop-git-up")?;
    let target_repo = ws.path().join("upstream");
    let (new_commit, new_pin) =
        checkout_git_ref(repo_url, &target_repo, target_ref_storage.as_deref())?;

    if rev_override.is_none() && origin.resolved_commit.as_deref() == Some(new_commit.as_str()) {
        return Ok(UpdateResult::UpToDate {
            record: record.clone(),
            reason: format!(
                "already up to date at {} [{}]",
                origin.version_pin.label(),
                &new_commit[..new_commit.len().min(10)]
            ),
        });
    }

    let upstream_pkg_dir = resolve_pkg_subdir(&target_repo, origin.subpath.as_deref())?;
    let started = Instant::now();
    let _upstream_manifest =
        PackageManifest::load_from_path(&upstream_pkg_dir.join("manifest.toml"))?;

    // Copy clean upstream package tree to inspect upstream_hash cleanly.
    let upstream_clean_dir = ws.path().join("upstream_clean");
    fs::create_dir_all(&upstream_clean_dir)
        .map_err(|e| format!("Cannot create staging dir: {e}"))?;
    copy_managed_package_tree(
        &upstream_pkg_dir,
        &upstream_clean_dir,
        &DEFAULT_SECURITY_LIMITS,
    )?;
    let upstream_hash = compute_package_hash_dir_with_deadline(
        &upstream_clean_dir,
        started,
        DEFAULT_SECURITY_LIMITS.max_validation_ms,
    )?;
    let hp = upstream_clean_dir.join(HASH_FILE_NAME);
    if hp.exists() {
        let expected = read_and_parse_hash_file(&hp)?;
        if upstream_hash != expected {
            return Err(hash_mismatch_error(&expected, &upstream_hash));
        }
    }

    let changes = match origin.resolved_commit.as_deref() {
        Some(base_commit) if base_commit != new_commit => compute_git_diff_summary(
            repo_url,
            base_commit,
            &new_commit,
            origin.subpath.as_deref(),
        )
        .unwrap_or_default(),
        _ => GitChangeSummary::default(),
    };

    let install_staging = paths
        .packages_dir
        .join(format!(".update-tmp-{}", next_temp_suffix()));
    let result = (|| -> Result<UpdateResult, String> {
        let mut preserved_local_edits = false;

        if is_edited && !force {
            let base_commit = origin.resolved_commit.as_deref().ok_or_else(|| {
                format!(
                    "Configuration '{}' has local modifications [EDITED] but no base commit recorded for 3-way merge. Pass --force to overwrite.",
                    record.name
                )
            })?;

            let base_repo = ws.path().join("base");
            let (_, _) = checkout_git_ref(repo_url, &base_repo, Some(base_commit))?;
            let base_pkg_dir = resolve_pkg_subdir(&base_repo, origin.subpath.as_deref())?;

            run_git_three_way_merge(
                &base_pkg_dir,
                installed_dir,
                &upstream_clean_dir,
                &install_staging,
                &changes,
                resolve_conflict,
            )?;
            preserved_local_edits = true;
        } else {
            fs::create_dir_all(&install_staging)
                .map_err(|e| format!("Cannot create update staging dir: {e}"))?;
            copy_managed_package_tree(
                &upstream_clean_dir,
                &install_staging,
                &DEFAULT_SECURITY_LIMITS,
            )?;
        }

        let new_origin = PackageOrigin {
            kind: OriginKind::Git,
            source_url: origin.source_url.clone(),
            display_source: origin.display_source.clone(),
            repository: origin.repository.clone(),
            subpath: origin.subpath.clone(),
            version_pin: new_pin,
            resolved_commit: Some(new_commit),
            upstream_package_hash: Some(upstream_hash.clone()),
            fork: None,
        };

        validate_and_swap_staged_update(
            paths,
            record,
            &install_staging,
            new_origin,
            &upstream_hash,
            changes,
            preserved_local_edits,
        )
    })();

    if install_staging.exists() {
        let _ = fs::remove_dir_all(&install_staging);
    }
    result
}

fn update_direct_http_record<F>(
    paths: &PackagePaths,
    record: &InstalledConfigRecord,
    origin: &PackageOrigin,
    _installed_dir: &Path,
    is_edited: bool,
    force: bool,
    resolve_conflict: &mut F,
) -> Result<UpdateResult, String>
where
    F: FnMut(&[String], &GitChangeSummary) -> Result<ConflictResolution, String>,
{
    let fetched = fetch_remote_source(&origin.source_url, None)?;
    let install_staging = paths
        .packages_dir
        .join(format!(".update-tmp-{}", next_temp_suffix()));

    let result = (|| -> Result<UpdateResult, String> {
        let started = Instant::now();
        let upstream_hash = match &fetched.payload {
            FetchedPayload::ZipArchive { zip_path } => {
                let (_m, h) = extract_and_verify_zip_with_limits(
                    zip_path,
                    &install_staging,
                    &DEFAULT_SECURITY_LIMITS,
                )?;
                h
            }
            FetchedPayload::Directory {
                discovered,
                require_hash_file,
                ..
            } => {
                let pkg = discovered
                    .first()
                    .ok_or_else(|| "Remote directory returned no packages".to_string())?;
                fs::create_dir_all(&install_staging)
                    .map_err(|e| format!("Cannot create update staging dir: {e}"))?;
                copy_managed_package_tree(
                    &pkg.abs_dir,
                    &install_staging,
                    &DEFAULT_SECURITY_LIMITS,
                )?;
                let h = compute_package_hash_dir_with_deadline(
                    &install_staging,
                    started,
                    DEFAULT_SECURITY_LIMITS.max_validation_ms,
                )?;
                let hp = install_staging.join(HASH_FILE_NAME);
                if hp.exists() {
                    let expected = read_and_parse_hash_file(&hp)?;
                    if h != expected {
                        return Err(hash_mismatch_error(&expected, &h));
                    }
                } else if *require_hash_file {
                    return Err(hash_missing_error());
                }
                h
            }
        };

        let baseline_upstream = origin
            .upstream_package_hash
            .as_deref()
            .unwrap_or(&record.package_hash);
        if upstream_hash == baseline_upstream {
            return Ok(UpdateResult::UpToDate {
                record: record.clone(),
                reason: "already up to date (hash unchanged)".to_string(),
            });
        }

        if is_edited && !force {
            let choice = resolve_conflict(
                &["local configuration".to_string()],
                &GitChangeSummary::default(),
            )?;
            match choice {
                ConflictResolution::Abort | ConflictResolution::KeepLocal => {
                    return Err(format!(
                        "Update skipped to preserve local edits on '{}' [EDITED]. Pass --force to overwrite.",
                        record.name
                    ));
                }
                ConflictResolution::OverwriteUpstream => {}
            }
        }

        let new_origin = PackageOrigin {
            kind: origin.kind.clone(),
            source_url: origin.source_url.clone(),
            display_source: origin.display_source.clone(),
            repository: origin.repository.clone(),
            subpath: origin.subpath.clone(),
            version_pin: origin.version_pin.clone(),
            resolved_commit: None,
            upstream_package_hash: Some(upstream_hash.clone()),
            fork: None,
        };

        validate_and_swap_staged_update(
            paths,
            record,
            &install_staging,
            new_origin,
            &upstream_hash,
            GitChangeSummary::default(),
            false,
        )
    })();

    if install_staging.exists() {
        let _ = fs::remove_dir_all(&install_staging);
    }
    result
}
