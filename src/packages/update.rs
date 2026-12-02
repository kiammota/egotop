use crate::lua::load_lua_config_str;
use crate::packages::archive::{
    copy_managed_package_tree, count_regular_files, extract_and_verify_zip_with_limits,
    is_official_dependency_available, next_temp_suffix,
};
use crate::packages::identity::{
    compute_package_hash_dir, compute_package_hash_dir_with_deadline, config_dir_name,
    fork_dir_name, format_hash_file_contents, hash_mismatch_error, hash_missing_error,
    is_managed_rel_path, read_and_parse_hash_file, sha256_bytes,
};
use crate::packages::limits::{DEFAULT_SECURITY_LIMITS, HASH_FILE_NAME};
use crate::packages::manager::{
    PackagePaths, ProfileResolution, inspect_local_modifications, list_installed_configs,
    resolve_installed_config,
};
use crate::packages::manifest::{
    CURRENT_EGOTOP_VERSION, ConfigRegistry, ForkMetadata, InstalledConfigRecord, OriginKind,
    PackageManifest, PackageOrigin, VersionPin, check_egotop_compatibility, save_origin_metadata,
};
use crate::packages::remote::{
    FetchedPayload, RemoteStagingDir, checkout_git_ref, fetch_remote_source, run_git,
};
use crate::packages::security::audit_package_directory_with_limits;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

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
    let mut seen_dirs = BTreeSet::new();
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
        if seen_dirs.insert(rec.dir_name.clone()) {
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalChangeSummary {
    pub modified: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub hash_file_modified: bool,
    pub fallback_edited: bool,
}

impl LocalChangeSummary {
    pub fn is_empty(&self) -> bool {
        self.modified.is_empty()
            && self.added.is_empty()
            && self.removed.is_empty()
            && !self.hash_file_modified
            && !self.fallback_edited
    }

    pub fn format_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for f in &self.added {
            lines.push(format!("+ {f}"));
        }
        for f in &self.modified {
            lines.push(format!("~ {f}"));
        }
        for f in &self.removed {
            lines.push(format!("- {f}"));
        }
        if self.hash_file_modified {
            lines.push("~ hash.egotop".to_string());
        }
        if lines.is_empty() && self.fallback_edited {
            lines.push("~ local file(s) differ from installed baseline".to_string());
        }
        lines
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchUpdatePolicy {
    ForkModified,
    ReplaceAll,
    Abort,
}

#[derive(Debug, Clone)]
pub struct ForkCreationOutcome {
    pub fork_id: String,
    pub fork_record: InstalledConfigRecord,
    pub fork_dir: PathBuf,
    pub file_count: usize,
}

#[derive(Debug)]
pub struct PreparedRemoteUpdate {
    pub record: InstalledConfigRecord,
    pub staged_dir: PathBuf,
    pub _staging: RemoteStagingDir,
    pub upstream_hash: String,
    pub new_origin: PackageOrigin,
    pub upstream_changes: GitChangeSummary,
    pub is_edited: bool,
    pub local_changes: LocalChangeSummary,
    pub file_count: usize,
}

#[derive(Debug)]
pub struct PreparedUpdateBatch {
    pub explicit_target: bool,
    pub pending: Vec<PreparedRemoteUpdate>,
    pub up_to_date: Vec<(InstalledConfigRecord, String)>,
    pub skipped_local: Vec<(InstalledConfigRecord, String)>,
    pub skipped_forks: Vec<(InstalledConfigRecord, String)>,
}

impl PreparedUpdateBatch {
    pub fn modified_updates(&self) -> Vec<&PreparedRemoteUpdate> {
        self.pending.iter().filter(|u| u.is_edited).collect()
    }
}

#[derive(Debug, Default)]
pub struct BatchExecutionReport {
    pub forks_created: Vec<ForkCreationOutcome>,
    pub updates_applied: Vec<UpdateResult>,
    pub discarded_modified: Vec<InstalledConfigRecord>,
    pub aborted: bool,
}

struct StagingCleanupGuard {
    path: PathBuf,
    active: bool,
}

impl StagingCleanupGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for StagingCleanupGuard {
    fn drop(&mut self) {
        if self.active && self.path.exists() {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn collect_managed_file_digests(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, cur: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = fs::read_dir(cur) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.is_file() {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if is_managed_rel_path(&rel)
                    && let Ok(bytes) = fs::read(&path)
                {
                    out.insert(rel, sha256_bytes(&bytes));
                }
            }
        }
    }
    let mut map = BTreeMap::new();
    walk(root, root, &mut map);
    map
}

fn diff_managed_dirs(
    base_dir: &Path,
    current_dir: &Path,
    hash_file_modified: bool,
) -> LocalChangeSummary {
    let base_map = collect_managed_file_digests(base_dir);
    let cur_map = collect_managed_file_digests(current_dir);

    let mut summary = LocalChangeSummary {
        hash_file_modified,
        ..Default::default()
    };

    for (rel, cur_digest) in &cur_map {
        match base_map.get(rel) {
            None => summary.added.push(rel.clone()),
            Some(base_digest) if base_digest != cur_digest => summary.modified.push(rel.clone()),
            Some(_) => {}
        }
    }
    for rel in base_map.keys() {
        if !cur_map.contains_key(rel) {
            summary.removed.push(rel.clone());
        }
    }
    if summary.is_empty() {
        summary.fallback_edited = true;
    }
    summary
}

fn allocate_unique_fork_dir(
    packages_dir: &Path,
    fork_hash: &str,
) -> Result<(String, PathBuf), String> {
    let base_id = fork_dir_name(fork_hash);
    let base_path = packages_dir.join(&base_id);
    if !base_path.exists() {
        return Ok((base_id, base_path));
    }
    for seq in 2..=9999 {
        let cand = format!("{base_id}-{seq}");
        let path = packages_dir.join(&cand);
        if !path.exists() {
            return Ok((cand, path));
        }
    }
    Err(format!(
        "Exhausted unique fork directory names for hash '{fork_hash}'"
    ))
}

/// Atomically creates an independent local fork (`forked-<package-hash>`) from an installed
/// (typically locally modified) package directory without mutating the source package.
pub fn create_local_fork(
    paths: &PackagePaths,
    source_record: &InstalledConfigRecord,
) -> Result<ForkCreationOutcome, String> {
    let source_dir = paths.packages_dir.join(&source_record.dir_name);
    if !source_dir.is_dir() {
        return Err(format!(
            "Cannot fork '{}': source directory '{}' does not exist",
            source_record.name,
            source_dir.display()
        ));
    }

    fs::create_dir_all(&paths.packages_dir).map_err(|e| {
        format!(
            "Cannot create packages directory '{}': {e}",
            paths.packages_dir.display()
        )
    })?;

    let staging_dir = paths
        .packages_dir
        .join(format!(".fork-tmp-{}", next_temp_suffix()));
    let mut staging_guard = StagingCleanupGuard::new(staging_dir.clone());

    fs::create_dir_all(&staging_dir).map_err(|e| format!("Cannot create fork staging dir: {e}"))?;
    copy_managed_package_tree(&source_dir, &staging_dir, &DEFAULT_SECURITY_LIMITS)?;

    let manifest = PackageManifest::load_from_path(&staging_dir.join("manifest.toml"))?;
    check_egotop_compatibility(&manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;

    // Enforce static security audit on the fork snapshot before committing it.
    audit_package_directory_with_limits(&staging_dir, &DEFAULT_SECURITY_LIMITS)?.into_result()?;

    let fork_hash = compute_package_hash_dir(&staging_dir)?;
    let hash_contents = format_hash_file_contents(&fork_hash);
    fs::write(staging_dir.join(HASH_FILE_NAME), hash_contents)
        .map_err(|e| format!("Failed writing fork hash.egotop: {e}"))?;

    let file_count = count_regular_files(&staging_dir);
    let (fork_id, fork_final_dir) = allocate_unique_fork_dir(&paths.packages_dir, &fork_hash)?;

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let fork_meta = ForkMetadata {
        fork_id: fork_id.clone(),
        parent_name: source_record.name.clone(),
        parent_version: source_record.version.clone(),
        parent_package_hash: source_record.package_hash.clone(),
        parent_dir_name: source_record.dir_name.clone(),
        parent_origin_url: source_record.origin.as_ref().map(|o| o.source_url.clone()),
        parent_version_pin: source_record.origin.as_ref().map(|o| o.version_pin.clone()),
        parent_commit: source_record
            .origin
            .as_ref()
            .and_then(|o| o.resolved_commit.clone()),
        created_at_secs: now_secs,
    };

    let fork_origin = PackageOrigin {
        kind: OriginKind::LocalFork,
        source_url: source_record
            .origin
            .as_ref()
            .map(|o| o.source_url.clone())
            .unwrap_or_else(|| source_record.dir_name.clone()),
        display_source: Some(fork_id.clone()),
        repository: source_record
            .origin
            .as_ref()
            .and_then(|o| o.repository.clone()),
        subpath: source_record
            .origin
            .as_ref()
            .and_then(|o| o.subpath.clone()),
        version_pin: source_record
            .origin
            .as_ref()
            .map(|o| o.version_pin.clone())
            .unwrap_or(VersionPin::Latest),
        resolved_commit: source_record
            .origin
            .as_ref()
            .and_then(|o| o.resolved_commit.clone()),
        upstream_package_hash: Some(fork_hash.clone()),
        fork: Some(fork_meta),
    };

    fs::rename(&staging_dir, &fork_final_dir).map_err(|e| {
        format!(
            "Failed finalizing local fork '{}': {e}",
            fork_final_dir.display()
        )
    })?;
    staging_guard.disarm();

    if let Err(err) = save_origin_metadata(&fork_final_dir, &fork_origin) {
        let _ = fs::remove_dir_all(&fork_final_dir);
        return Err(err);
    }

    let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
        .ok()
        .and_then(|r| r.active_package);
    let registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, prev_active)?;
    registry.save(&paths.registry_path)?;

    let fork_record = InstalledConfigRecord {
        name: manifest.package.name,
        version: manifest.package.version,
        authors: manifest.package.authors,
        description: manifest.package.description,
        license: manifest.package.license,
        package_hash: fork_hash,
        dir_name: fork_id.clone(),
        origin: Some(fork_origin),
    };

    Ok(ForkCreationOutcome {
        fork_id,
        fork_record,
        fork_dir: fork_final_dir,
        file_count,
    })
}

fn validate_clean_staged_upstream(staged_dir: &Path) -> Result<(PackageManifest, usize), String> {
    let manifest = PackageManifest::load_from_path(&staged_dir.join("manifest.toml"))?;
    check_egotop_compatibility(&manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;
    audit_package_directory_with_limits(staged_dir, &DEFAULT_SECURITY_LIMITS)?.into_result()?;
    for dep in &manifest.dependencies.official {
        if !is_official_dependency_available(dep) {
            return Err(format!("Missing official dependency '{dep}'"));
        }
    }
    let lua_path = staged_dir.join("egotop.lua");
    let lua_src = fs::read_to_string(&lua_path)
        .map_err(|e| format!("Upstream package missing egotop.lua: {e}"))?;
    load_lua_config_str(&lua_src, "egotop.lua", Some(staged_dir))
        .map_err(|e| format!("Upstream package Lua validation failed: {e}"))?;
    Ok((manifest, count_regular_files(staged_dir)))
}

/// Phase 1 of `egotop -u`: pre-fetches and validates all upstream updates in isolated temporary
/// workspaces without touching `~/.config/egotop/packages/`, detecting any locally modified packages
/// that risk being overwritten so the caller can decide before making any changes on disk.
pub fn prepare_update_batch(
    paths: &PackagePaths,
    targets: &[String],
    rev_override: Option<&str>,
) -> Result<PreparedUpdateBatch, String> {
    let records = select_update_targets(paths, targets)?;
    let explicit_target = !targets.is_empty();
    let mut batch = PreparedUpdateBatch {
        explicit_target,
        pending: Vec::new(),
        up_to_date: Vec::new(),
        skipped_local: Vec::new(),
        skipped_forks: Vec::new(),
    };

    for record in records {
        if record.is_fork() {
            let reason = format!(
                "local fork '{}' is independent and never updated automatically",
                record.fork_id().unwrap_or(&record.dir_name)
            );
            if explicit_target {
                return Err(format!(
                    "Configuration '{}' ({}) is an independent local fork and cannot be updated from upstream.",
                    record.name,
                    record.fork_id().unwrap_or(&record.dir_name)
                ));
            }
            batch.skipped_forks.push((record, reason));
            continue;
        }

        let Some(origin) = record.origin.clone() else {
            let reason = format!(
                "Configuration '{}' has no recorded remote origin.",
                record.name
            );
            if explicit_target {
                return Err(reason);
            }
            batch.skipped_local.push((record, reason));
            continue;
        };

        if !origin.is_remote_updatable() {
            let reason = format!(
                "Configuration '{}' was installed from a local source ({}) and cannot be updated remotely.",
                record.name, origin.source_url
            );
            if explicit_target {
                return Err(reason);
            }
            batch.skipped_local.push((record, reason));
            continue;
        }

        let installed_dir = paths.packages_dir.join(&record.dir_name);
        let edit_status = inspect_local_modifications(&installed_dir, Some(&record))?;

        match origin.kind {
            OriginKind::Git => {
                if rev_override.is_none() {
                    match &origin.version_pin {
                        VersionPin::Commit(c) => {
                            batch.up_to_date.push((
                                record,
                                format!(
                                    "pinned to commit {} (pass --rev <ref> to switch)",
                                    &c[..c.len().min(10)]
                                ),
                            ));
                            continue;
                        }
                        VersionPin::Tag(t) if origin.resolved_commit.is_some() => {
                            batch.up_to_date.push((
                                record,
                                format!("pinned to tag '{t}' (pass --rev <ref> to upgrade)"),
                            ));
                            continue;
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

                let ws = RemoteStagingDir::create("egotop-preflight-git")?;
                let target_repo = ws.path().join("upstream");
                let (new_commit, new_pin) =
                    checkout_git_ref(repo_url, &target_repo, target_ref_storage.as_deref())?;

                if rev_override.is_none()
                    && origin.resolved_commit.as_deref() == Some(new_commit.as_str())
                {
                    batch.up_to_date.push((
                        record,
                        format!(
                            "already up to date at {} [{}]",
                            origin.version_pin.label(),
                            &new_commit[..new_commit.len().min(10)]
                        ),
                    ));
                    continue;
                }

                let upstream_pkg_dir = resolve_pkg_subdir(&target_repo, origin.subpath.as_deref())?;
                let staged_dir = ws.path().join("staged_pkg");
                fs::create_dir_all(&staged_dir)
                    .map_err(|e| format!("Cannot create staging dir: {e}"))?;
                copy_managed_package_tree(
                    &upstream_pkg_dir,
                    &staged_dir,
                    &DEFAULT_SECURITY_LIMITS,
                )?;

                let started = Instant::now();
                let upstream_hash = compute_package_hash_dir_with_deadline(
                    &staged_dir,
                    started,
                    DEFAULT_SECURITY_LIMITS.max_validation_ms,
                )?;
                let hp = staged_dir.join(HASH_FILE_NAME);
                if hp.exists() {
                    let expected = read_and_parse_hash_file(&hp)?;
                    if upstream_hash != expected {
                        return Err(hash_mismatch_error(&expected, &upstream_hash));
                    }
                }

                let (_, file_count) = validate_clean_staged_upstream(&staged_dir)?;

                let upstream_changes = match origin.resolved_commit.as_deref() {
                    Some(base_commit) if base_commit != new_commit => compute_git_diff_summary(
                        repo_url,
                        base_commit,
                        &new_commit,
                        origin.subpath.as_deref(),
                    )
                    .unwrap_or_default(),
                    _ => GitChangeSummary::default(),
                };

                let local_changes = if edit_status.is_edited {
                    if let Some(base_commit) = origin.resolved_commit.as_deref() {
                        let base_repo = ws.path().join("base");
                        if checkout_git_ref(repo_url, &base_repo, Some(base_commit)).is_ok()
                            && let Ok(base_pkg) =
                                resolve_pkg_subdir(&base_repo, origin.subpath.as_deref())
                        {
                            diff_managed_dirs(
                                &base_pkg,
                                &installed_dir,
                                edit_status.hash_file_mismatch,
                            )
                        } else {
                            LocalChangeSummary {
                                hash_file_modified: edit_status.hash_file_mismatch,
                                fallback_edited: true,
                                ..Default::default()
                            }
                        }
                    } else {
                        LocalChangeSummary {
                            hash_file_modified: edit_status.hash_file_mismatch,
                            fallback_edited: true,
                            ..Default::default()
                        }
                    }
                } else {
                    LocalChangeSummary::default()
                };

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

                batch.pending.push(PreparedRemoteUpdate {
                    record,
                    staged_dir,
                    _staging: ws,
                    upstream_hash,
                    new_origin,
                    upstream_changes,
                    is_edited: edit_status.is_edited,
                    local_changes,
                    file_count,
                });
            }
            OriginKind::DirectZip | OriginKind::DirectHosted => {
                if rev_override.is_some() {
                    return Err(format!(
                        "'--rev' cannot be used with non-Git remote package '{}'",
                        record.name
                    ));
                }

                let fetched = fetch_remote_source(&origin.source_url, None)?;
                let ws = RemoteStagingDir::create("egotop-preflight-http")?;
                let staged_dir = ws.path().join("staged_pkg");
                let started = Instant::now();

                let upstream_hash = match &fetched.payload {
                    FetchedPayload::ZipArchive { zip_path } => {
                        let (_m, h) = extract_and_verify_zip_with_limits(
                            zip_path,
                            &staged_dir,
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
                        fs::create_dir_all(&staged_dir)
                            .map_err(|e| format!("Cannot create staging dir: {e}"))?;
                        copy_managed_package_tree(
                            &pkg.abs_dir,
                            &staged_dir,
                            &DEFAULT_SECURITY_LIMITS,
                        )?;
                        let h = compute_package_hash_dir_with_deadline(
                            &staged_dir,
                            started,
                            DEFAULT_SECURITY_LIMITS.max_validation_ms,
                        )?;
                        let hp = staged_dir.join(HASH_FILE_NAME);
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
                    batch
                        .up_to_date
                        .push((record, "already up to date (hash unchanged)".to_string()));
                    continue;
                }

                let (_, file_count) = validate_clean_staged_upstream(&staged_dir)?;

                let local_changes = if edit_status.is_edited {
                    LocalChangeSummary {
                        hash_file_modified: edit_status.hash_file_mismatch,
                        fallback_edited: true,
                        ..Default::default()
                    }
                } else {
                    LocalChangeSummary::default()
                };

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

                batch.pending.push(PreparedRemoteUpdate {
                    record,
                    staged_dir,
                    _staging: ws,
                    upstream_hash,
                    new_origin,
                    upstream_changes: GitChangeSummary::default(),
                    is_edited: edit_status.is_edited,
                    local_changes,
                    file_count,
                });
            }
            OriginKind::LocalFork
            | OriginKind::LocalDir
            | OriginKind::LocalZip
            | OriginKind::PublishedArchive => unreachable!(),
        }
    }

    Ok(batch)
}

/// Phase 2 of `egotop -u`: executes an approved `BatchUpdatePolicy` transactionally.
/// - `Abort` leaves the filesystem completely untouched.
/// - `ForkModified` creates all independent local forks FIRST (with rollback if any fork fails)
///   and only then atomically updates all original packages to upstream.
/// - `ReplaceAll` atomically updates all originals, discarding local changes.
pub fn execute_update_batch(
    paths: &PackagePaths,
    batch: PreparedUpdateBatch,
    policy: BatchUpdatePolicy,
) -> Result<BatchExecutionReport, String> {
    let mut report = BatchExecutionReport::default();
    if policy == BatchUpdatePolicy::Abort {
        report.aborted = true;
        return Ok(report);
    }

    if policy == BatchUpdatePolicy::ForkModified {
        for upd in &batch.pending {
            if !upd.is_edited {
                continue;
            }
            match create_local_fork(paths, &upd.record) {
                Ok(fork_out) => report.forks_created.push(fork_out),
                Err(err) => {
                    for created in &report.forks_created {
                        let _ = fs::remove_dir_all(&created.fork_dir);
                    }
                    let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
                        .ok()
                        .and_then(|r| r.active_package);
                    if let Ok(rebuilt) =
                        ConfigRegistry::rebuild_from_disk(&paths.packages_dir, prev_active)
                    {
                        let _ = rebuilt.save(&paths.registry_path);
                    }
                    return Err(format!(
                        "Update aborted safely because forking '{}' failed: {err}",
                        upd.record.name
                    ));
                }
            }
        }
    } else if policy == BatchUpdatePolicy::ReplaceAll {
        for upd in &batch.pending {
            if upd.is_edited {
                report.discarded_modified.push(upd.record.clone());
            }
        }
    }

    for upd in batch.pending {
        let tmp_dir = paths
            .packages_dir
            .join(format!(".update-tmp-{}", next_temp_suffix()));
        let mut guard = StagingCleanupGuard::new(tmp_dir.clone());
        fs::create_dir_all(&tmp_dir)
            .map_err(|e| format!("Cannot create staging directory: {e}"))?;
        copy_managed_package_tree(&upd.staged_dir, &tmp_dir, &DEFAULT_SECURITY_LIMITS)?;

        let res = validate_and_swap_staged_update(
            paths,
            &upd.record,
            &tmp_dir,
            upd.new_origin,
            &upd.upstream_hash,
            upd.upstream_changes,
            false,
        )?;
        guard.disarm();
        report.updates_applied.push(res);
    }

    Ok(report)
}
