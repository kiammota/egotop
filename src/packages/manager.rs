use crate::config::paths;
use crate::lua::load_lua_config_str;
use crate::packages::archive::is_official_dependency_available;
use crate::packages::identity::{
    FORK_DIR_PREFIX, compute_package_hash_dir, extract_hash_from_dir_name,
    extract_hash_from_fork_dir_name, normalize_metadata, read_and_parse_hash_file,
};
use crate::packages::limits::HASH_FILE_NAME;
use crate::packages::manifest::{
    CURRENT_EGOTOP_VERSION, ConfigRegistry, InstalledConfigRecord, PackageManifest, PackageOrigin,
    check_egotop_compatibility, is_valid_sha256_hex, load_origin_metadata,
};
use crate::packages::security::audit_package_directory;
use std::fs;
use std::path::{Path, PathBuf};

/// Explicit path bundle for the configuration package manager.
/// Defaults to `~/.config/egotop` and `~/.config/egotop-publishes`, and supports
/// custom temporary roots for isolated unit/integration tests.
#[derive(Debug, Clone)]
pub struct PackagePaths {
    pub root_dir: PathBuf,
    pub packages_dir: PathBuf,
    pub publishes_dir: PathBuf,
    pub original_config_path: PathBuf,
    pub user_manifest_path: PathBuf,
    pub registry_path: PathBuf,
}

impl PackagePaths {
    pub fn default_paths() -> Self {
        let root_dir = paths::original_root_path();
        Self {
            packages_dir: paths::installed_packages_path(),
            publishes_dir: paths::publishes_path(),
            original_config_path: root_dir.join("egotop.lua"),
            user_manifest_path: paths::user_manifest_path(),
            registry_path: paths::registry_path(),
            root_dir,
        }
    }

    pub fn from_roots(root_dir: PathBuf, publishes_dir: PathBuf) -> Self {
        Self {
            packages_dir: root_dir.join("packages"),
            original_config_path: root_dir.join("egotop.lua"),
            user_manifest_path: root_dir.join("manifest.toml"),
            registry_path: root_dir.join("registry.toml"),
            publishes_dir,
            root_dir,
        }
    }
}

/// Represents whether Egotop is running the user's original configuration or an isolated
/// external configuration profile.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum ActiveProfileContext {
    Original {
        config_path: PathBuf,
        resource_root: PathBuf,
    },
    External {
        record: InstalledConfigRecord,
        package_dir: PathBuf,
        config_path: PathBuf,
    },
}

impl ActiveProfileContext {
    pub fn config_path(&self) -> &Path {
        match self {
            Self::Original { config_path, .. } => config_path,
            Self::External { config_path, .. } => config_path,
        }
    }

    pub fn resource_root(&self) -> &Path {
        match self {
            Self::Original { resource_root, .. } => resource_root,
            Self::External { package_dir, .. } => package_dir,
        }
    }

    pub fn is_original(&self) -> bool {
        matches!(self, Self::Original { .. })
    }

    pub fn is_edited(&self) -> bool {
        match self {
            Self::Original { .. } => false,
            Self::External {
                record,
                package_dir,
                ..
            } => inspect_local_modifications(package_dir, Some(record))
                .map(|s| s.is_edited)
                .unwrap_or(false),
        }
    }

    pub fn display_label(&self) -> String {
        match self {
            Self::Original { .. } => "original".to_string(),
            Self::External { record, .. } => {
                if self.is_edited() {
                    format!("{}@{} [EDITED]", record.name, record.version)
                } else {
                    format!("{}@{}", record.name, record.version)
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum ProfileResolution {
    Found(InstalledConfigRecord),
    Ambiguous(Vec<InstalledConfigRecord>),
    NotFound(String),
}

/// Lists all installed configurations using individual manifests on disk as the source of truth,
/// returning `(records, active_package)`. Preserves any existing legacy `registry.toml` untouched.
pub fn list_installed_configs(
    paths: &PackagePaths,
) -> Result<(Vec<InstalledConfigRecord>, Option<String>), String> {
    let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
        .ok()
        .and_then(|r| r.active_package);
    let registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, prev_active)?;
    if paths.root_dir.is_dir()
        && (!paths.registry_path.exists()
            || ConfigRegistry::load_strict(&paths.registry_path).is_ok())
    {
        let _ = registry.save(&paths.registry_path);
    }
    Ok((registry.configs, registry.active_package))
}

/// Resolves an installed configuration by full/prefix SHA-256 package hash, `name@version`,
/// or unambiguous package `name`.
pub fn resolve_installed_config(
    paths: &PackagePaths,
    query: &str,
) -> Result<ProfileResolution, String> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Ok(ProfileResolution::NotFound(String::new()));
    }

    let (records, _) = list_installed_configs(paths)?;

    // 1. Exact or prefix match on `forked-<hash>` fork identifiers or exact dir_name.
    if q.starts_with(FORK_DIR_PREFIX) {
        let fork_matches: Vec<_> = records
            .iter()
            .filter(|r| {
                r.is_fork()
                    && (r.dir_name.eq_ignore_ascii_case(&q)
                        || r.fork_id().is_some_and(|id| {
                            id.eq_ignore_ascii_case(&q)
                                || (q.len() >= FORK_DIR_PREFIX.len() + 6
                                    && id.to_ascii_lowercase().starts_with(&q))
                        }))
            })
            .cloned()
            .collect();
        if fork_matches.len() == 1 {
            return Ok(ProfileResolution::Found(fork_matches[0].clone()));
        }
        if fork_matches.len() > 1 {
            return Ok(ProfileResolution::Ambiguous(fork_matches));
        }
    }

    // 2. Exact or prefix match on package hash (minimum 6 hex chars).
    if q.len() >= 6 {
        let hash_matches: Vec<_> = records
            .iter()
            .filter(|r| r.package_hash.starts_with(&q))
            .cloned()
            .collect();
        if hash_matches.len() == 1 {
            return Ok(ProfileResolution::Found(hash_matches[0].clone()));
        }
        if hash_matches.len() > 1 {
            return Ok(ProfileResolution::Ambiguous(hash_matches));
        }
    }

    // 3. Match `name@version` (preferring non-fork package over fork clones when both exist).
    if let Some((name_part, ver_part)) = q.split_once('@') {
        let matches: Vec<_> = records
            .iter()
            .filter(|r| {
                normalize_metadata(&r.name) == normalize_metadata(name_part)
                    && normalize_metadata(&r.version) == normalize_metadata(ver_part)
            })
            .cloned()
            .collect();
        let non_forks: Vec<_> = matches.iter().filter(|r| !r.is_fork()).cloned().collect();
        let resolved = if !non_forks.is_empty() {
            non_forks
        } else {
            matches
        };
        return match resolved.len() {
            0 => Ok(ProfileResolution::NotFound(query.to_string())),
            1 => Ok(ProfileResolution::Found(resolved[0].clone())),
            _ => Ok(ProfileResolution::Ambiguous(resolved)),
        };
    }

    // 4. Match exact package name or dir_name (preferring non-fork package over local forks when
    // querying the package name, while forks remain individually addressable via `forked-<hash>`).
    let matches: Vec<_> = records
        .iter()
        .filter(|r| normalize_metadata(&r.name) == q || r.dir_name.eq_ignore_ascii_case(&q))
        .cloned()
        .collect();
    if matches.iter().any(|r| r.dir_name.eq_ignore_ascii_case(&q)) {
        let dir_matches: Vec<_> = matches
            .iter()
            .filter(|r| r.dir_name.eq_ignore_ascii_case(&q))
            .cloned()
            .collect();
        if dir_matches.len() == 1 {
            return Ok(ProfileResolution::Found(dir_matches[0].clone()));
        }
    }
    let non_forks: Vec<_> = matches.iter().filter(|r| !r.is_fork()).cloned().collect();
    let resolved = if !non_forks.is_empty() {
        non_forks
    } else {
        matches
    };
    match resolved.len() {
        1 => return Ok(ProfileResolution::Found(resolved[0].clone())),
        n if n > 1 => return Ok(ProfileResolution::Ambiguous(resolved)),
        _ => {}
    }

    // 5. Match exact normalized origin source_url or repository (skipping local forks).
    let norm_query = q.trim_end_matches('/').trim_end_matches(".git");
    let origin_matches: Vec<_> = records
        .iter()
        .filter(|r| {
            !r.is_fork()
                && r.origin.as_ref().is_some_and(|orig| {
                    let s = orig
                        .source_url
                        .trim_end_matches('/')
                        .trim_end_matches(".git");
                    let repo = orig
                        .repository
                        .as_deref()
                        .unwrap_or("")
                        .trim_end_matches('/')
                        .trim_end_matches(".git");
                    s.eq_ignore_ascii_case(norm_query)
                        || (!repo.is_empty() && repo.eq_ignore_ascii_case(norm_query))
                })
        })
        .cloned()
        .collect();
    match origin_matches.len() {
        0 => Ok(ProfileResolution::NotFound(query.to_string())),
        1 => Ok(ProfileResolution::Found(origin_matches[0].clone())),
        _ => Ok(ProfileResolution::Ambiguous(origin_matches)),
    }
}

/// Detailed local-modification status for an installed configuration directory.
///
/// Clearly separates:
/// - `baseline_hash`: original baseline package SHA-256 captured at install time (`registry.toml` / dir suffix).
/// - `current_hash`: live aggregate package SHA-256 computed via `compute_package_hash_dir` (excluding `hash.egotop` and dotfiles).
/// - `hash_file_mismatch`: true when an installed `hash.egotop` file exists and differs from `baseline_hash` or is malformed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEditStatus {
    pub is_edited: bool,
    pub baseline_hash: String,
    pub current_hash: String,
    pub hash_file_mismatch: bool,
}

/// Inspects an installed configuration directory by computing the live package hash using
/// the canonical `compute_package_hash_dir` (excluding `hash.egotop` and dotfiles, including
/// `manifest.toml`) and comparing against the baseline hash (never mtime/permissions).
///
/// - Any content change, added/removed managed file, or modified/corrupt `hash.egotop` sets `is_edited = true`.
/// - Restoring the exact original bytes clears `is_edited` back to `false` automatically.
/// - Never mutates `registry.toml` or overwrites baseline hashes.
pub fn inspect_local_modifications(
    package_dir: &Path,
    baseline: Option<&InstalledConfigRecord>,
) -> Result<LocalEditStatus, String> {
    let manifest = PackageManifest::load_from_path(&package_dir.join("manifest.toml"))?;
    let dir_name = package_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Invalid configuration directory name".to_string())?;

    let is_fork = baseline.is_some_and(InstalledConfigRecord::is_fork)
        || load_origin_metadata(package_dir)
            .as_ref()
            .is_some_and(PackageOrigin::is_fork);

    let baseline_hash = match baseline {
        Some(rec) if is_valid_sha256_hex(&rec.package_hash) => rec.package_hash.clone(),
        _ if is_fork => extract_hash_from_fork_dir_name(dir_name).ok_or_else(|| {
            format!("Cannot determine baseline fork hash from directory name '{dir_name}'")
        })?,
        _ => extract_hash_from_dir_name(dir_name, &manifest.package.name).ok_or_else(|| {
            format!("Cannot determine baseline package hash from directory name '{dir_name}'")
        })?,
    };

    let current_hash = compute_package_hash_dir(package_dir)?;

    let hash_file_path = package_dir.join(HASH_FILE_NAME);
    let hash_file_mismatch = if hash_path_exists(&hash_file_path) {
        match read_and_parse_hash_file(&hash_file_path) {
            Ok(parsed_hex) => parsed_hex != baseline_hash,
            Err(_) => true,
        }
    } else {
        false
    };

    let is_edited = current_hash != baseline_hash || hash_file_mismatch;

    Ok(LocalEditStatus {
        is_edited,
        baseline_hash,
        current_hash,
        hash_file_mismatch,
    })
}

fn hash_path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Validates an installed package directory and returns both its manifest and `LocalEditStatus`.
///
/// Local modifications (`EDITED`) are allowed and preserved so users can customize installed
/// configurations freely, while manifest validity, Egotop compatibility, dependencies, strict
/// static security auditing, and sandboxed Lua loading are still enforced.
pub fn verify_installed_directory_with_status(
    package_dir: &Path,
    baseline: Option<&InstalledConfigRecord>,
) -> Result<(PackageManifest, LocalEditStatus), String> {
    if !package_dir.is_dir() {
        return Err(format!(
            "Installed configuration directory '{}' does not exist",
            package_dir.display()
        ));
    }
    let dir_name = package_dir
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Invalid configuration directory name".to_string())?;

    let manifest = PackageManifest::load_from_path(&package_dir.join("manifest.toml"))?;
    check_egotop_compatibility(&manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;

    let is_fork = baseline.is_some_and(InstalledConfigRecord::is_fork)
        || load_origin_metadata(package_dir)
            .as_ref()
            .is_some_and(PackageOrigin::is_fork);

    let baseline_hash = match baseline {
        Some(rec) if is_valid_sha256_hex(&rec.package_hash) => rec.package_hash.clone(),
        _ if is_fork => extract_hash_from_fork_dir_name(dir_name).ok_or_else(|| {
            format!("Fork directory name '{dir_name}' does not match forked-<64-hex> format")
        })?,
        _ => extract_hash_from_dir_name(dir_name, &manifest.package.name).ok_or_else(|| {
            format!("Directory name '{dir_name}' does not match <name>-<64-hex> format")
        })?,
    };

    if is_fork {
        let Some(extracted) = extract_hash_from_fork_dir_name(dir_name) else {
            return Err(format!(
                "Fork directory name '{dir_name}' does not match forked-<64-hex> format"
            ));
        };
        if extracted != baseline_hash {
            return Err(format!(
                "Fork directory name '{dir_name}' does not match expected hash '{baseline_hash}'"
            ));
        }
    } else {
        let expected_dir = manifest.expected_dir_name(&baseline_hash);
        if expected_dir != dir_name {
            return Err(format!(
                "Directory name '{dir_name}' does not match expected '{expected_dir}'"
            ));
        }
    }

    let lua_path = package_dir.join("egotop.lua");
    let lua_src = fs::read_to_string(&lua_path)
        .map_err(|e| format!("Missing or unreadable egotop.lua: {e}"))?;

    // Compute live EDITED status against original installed baseline (never fails on local edits).
    let edit_status = inspect_local_modifications(package_dir, baseline)?;

    // Check official dependencies.
    for dep in &manifest.dependencies.official {
        if !is_official_dependency_available(dep) {
            return Err(format!("Missing official dependency '{dep}'"));
        }
    }

    // Run strict security audit before activating or executing Lua code (even on EDITED configs).
    audit_package_directory(package_dir)?.into_result()?;

    // Verify Lua loads cleanly within this isolated package root.
    load_lua_config_str(&lua_src, "egotop.lua", Some(package_dir))
        .map_err(|e| format!("Lua configuration failed to load: {e}"))?;

    Ok((manifest, edit_status))
}

/// Validates an installed package directory (allowing legitimate local `EDITED` modifications).
pub fn verify_installed_directory(package_dir: &Path) -> Result<PackageManifest, String> {
    let (manifest, _) = verify_installed_directory_with_status(package_dir, None)?;
    Ok(manifest)
}

/// Validates and activates an installed configuration, updating `registry.toml` atomically
/// without modifying the user's original configuration or official resource directories.
pub fn activate_configuration(
    paths: &PackagePaths,
    query: &str,
) -> Result<ActiveProfileContext, String> {
    let record = match resolve_installed_config(paths, query)? {
        ProfileResolution::Found(rec) => rec,
        ProfileResolution::NotFound(q) => {
            return Err(format!("Installed configuration '{q}' not found"));
        }
        ProfileResolution::Ambiguous(candidates) => {
            let list = candidates
                .iter()
                .map(|c| {
                    let origin_note = c
                        .origin
                        .as_ref()
                        .map(|o| format!(", {}", o.short_origin()))
                        .unwrap_or_default();
                    format!(
                        "{}@{} by {} ({}{})",
                        c.name,
                        c.version,
                        c.authors_display(),
                        &c.package_hash[..c.package_hash.len().min(12)],
                        origin_note
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "Ambiguous configuration '{query}'. Specify name@version or package hash: {list}"
            ));
        }
    };

    let package_dir = paths.packages_dir.join(&record.dir_name);
    verify_installed_directory_with_status(&package_dir, Some(&record))?;

    let mut registry =
        ConfigRegistry::rebuild_from_disk(&paths.packages_dir, Some(record.package_hash.clone()))?;
    registry.active_package = Some(record.package_hash.clone());
    registry.save(&paths.registry_path)?;

    Ok(ActiveProfileContext::External {
        config_path: package_dir.join("egotop.lua"),
        package_dir,
        record,
    })
}

/// Deactivates any external configuration and restores the original user configuration context
/// without deleting or modifying any installed packages.
pub fn deactivate_to_original(paths: &PackagePaths) -> Result<ActiveProfileContext, String> {
    let mut registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, None)?;
    registry.active_package = None;
    if paths.root_dir.is_dir() {
        registry.save(&paths.registry_path)?;
    }
    Ok(ActiveProfileContext::Original {
        config_path: paths.original_config_path.clone(),
        resource_root: paths.root_dir.clone(),
    })
}

/// Resolves which configuration profile is currently active according to `registry.toml`
/// and on-disk manifests. Falls back cleanly to `Original` if none is active.
pub fn resolve_active_profile(paths: &PackagePaths) -> ActiveProfileContext {
    if let Ok(reg) = ConfigRegistry::load_or_default(&paths.registry_path)
        && let Some(active_hash) = reg.active_package
        && let Ok(rebuilt) =
            ConfigRegistry::rebuild_from_disk(&paths.packages_dir, Some(active_hash.clone()))
        && let Some(record) = rebuilt
            .configs
            .into_iter()
            .find(|r| r.package_hash == active_hash)
    {
        let package_dir = paths.packages_dir.join(&record.dir_name);
        if package_dir.join("egotop.lua").is_file() {
            return ActiveProfileContext::External {
                config_path: package_dir.join("egotop.lua"),
                package_dir,
                record,
            };
        }
    }

    ActiveProfileContext::Original {
        config_path: paths.original_config_path.clone(),
        resource_root: paths.root_dir.clone(),
    }
}

/// Safely removes an installed configuration.
/// - Never removes the user's original configuration.
/// - Never removes published ZIP archives.
/// - If the target configuration is currently active, restores the original configuration first.
///
/// Returns `(removed_record, restored_to_original)`.
pub fn remove_configuration(
    paths: &PackagePaths,
    query: &str,
) -> Result<(InstalledConfigRecord, bool), String> {
    let trimmed = query.trim();
    if trimmed.eq_ignore_ascii_case("original") || trimmed.eq_ignore_ascii_case("default") {
        return Err("Cannot remove the original user configuration".into());
    }

    let record = match resolve_installed_config(paths, trimmed)? {
        ProfileResolution::Found(rec) => rec,
        ProfileResolution::NotFound(q) => {
            return Err(format!("Installed configuration '{q}' not found"));
        }
        ProfileResolution::Ambiguous(candidates) => {
            let list = candidates
                .iter()
                .map(|c| {
                    let origin_note = c
                        .origin
                        .as_ref()
                        .map(|o| format!(", {}", o.short_origin()))
                        .unwrap_or_default();
                    format!(
                        "{}@{} by {} ({}{})",
                        c.name,
                        c.version,
                        c.authors_display(),
                        &c.package_hash[..c.package_hash.len().min(12)],
                        origin_note
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "Ambiguous configuration '{trimmed}'. Specify name@version or package hash: {list}"
            ));
        }
    };

    let current_reg = ConfigRegistry::load_or_default(&paths.registry_path).unwrap_or_default();
    let was_active = current_reg.active_package.as_deref() == Some(&record.package_hash);

    if was_active {
        deactivate_to_original(paths)?;
    }

    let target_dir = paths.packages_dir.join(&record.dir_name);
    if target_dir.is_dir() {
        fs::remove_dir_all(&target_dir).map_err(|e| {
            format!(
                "Failed to remove configuration directory '{}': {e}",
                target_dir.display()
            )
        })?;
    }

    let keep_active = if was_active {
        None
    } else {
        current_reg.active_package
    };
    let rebuilt = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, keep_active)?;
    rebuilt.save(&paths.registry_path)?;

    Ok((record, was_active))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoctorStatus {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone)]
pub struct DoctorCheck {
    pub label: String,
    pub status: DoctorStatus,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DoctorReport {
    pub target_name: String,
    pub target_version: String,
    pub checks: Vec<DoctorCheck>,
}

impl DoctorReport {
    pub fn failure_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.status == DoctorStatus::Fail)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.status == DoctorStatus::Warn)
            .count()
    }
}

/// Runs comprehensive health diagnostics for Egotop and either a specific installed
/// configuration or the currently active configuration.
pub fn diagnose_configuration(paths: &PackagePaths, target: Option<&str>) -> DoctorReport {
    let mut checks = Vec::new();
    checks.push(DoctorCheck {
        label: "Egotop installation".into(),
        status: DoctorStatus::Ok,
        detail: Some(format!("v{CURRENT_EGOTOP_VERSION}")),
    });

    let reg_result = ConfigRegistry::load_or_default(&paths.registry_path);
    match &reg_result {
        Ok(reg) => {
            let issues = reg.verify_consistency(&paths.packages_dir);
            if issues.is_empty() {
                checks.push(DoctorCheck {
                    label: "Registry consistency".into(),
                    status: DoctorStatus::Ok,
                    detail: Some(format!("{} installed", reg.configs.len())),
                });
            } else {
                checks.push(DoctorCheck {
                    label: "Registry consistency".into(),
                    status: DoctorStatus::Fail,
                    detail: Some(issues.join("; ")),
                });
            }
        }
        Err(err) => {
            checks.push(DoctorCheck {
                label: "Registry consistency".into(),
                status: DoctorStatus::Fail,
                detail: Some(err.clone()),
            });
        }
    }

    let profile = if let Some(q) = target {
        match resolve_installed_config(paths, q) {
            Ok(ProfileResolution::Found(rec)) => {
                let package_dir = paths.packages_dir.join(&rec.dir_name);
                ActiveProfileContext::External {
                    config_path: package_dir.join("egotop.lua"),
                    package_dir,
                    record: rec,
                }
            }
            Ok(ProfileResolution::NotFound(_)) => {
                checks.push(DoctorCheck {
                    label: "Target configuration".into(),
                    status: DoctorStatus::Fail,
                    detail: Some(format!("Configuration '{q}' is not installed")),
                });
                return DoctorReport {
                    target_name: q.to_string(),
                    target_version: "unknown".into(),
                    checks,
                };
            }
            Ok(ProfileResolution::Ambiguous(list)) => {
                checks.push(DoctorCheck {
                    label: "Target configuration".into(),
                    status: DoctorStatus::Fail,
                    detail: Some(format!(
                        "Ambiguous configuration '{q}' ({} matches)",
                        list.len()
                    )),
                });
                return DoctorReport {
                    target_name: q.to_string(),
                    target_version: "ambiguous".into(),
                    checks,
                };
            }
            Err(err) => {
                checks.push(DoctorCheck {
                    label: "Target configuration".into(),
                    status: DoctorStatus::Fail,
                    detail: Some(err),
                });
                return DoctorReport {
                    target_name: q.to_string(),
                    target_version: "error".into(),
                    checks,
                };
            }
        }
    } else {
        resolve_active_profile(paths)
    };

    match profile {
        ActiveProfileContext::Original {
            config_path,
            resource_root,
        } => {
            if config_path.is_file() {
                match fs::read_to_string(&config_path)
                    .map_err(|e| e.to_string())
                    .and_then(|src| load_lua_config_str(&src, "egotop.lua", Some(&resource_root)))
                    .and_then(|b| b.config.validate().map_err(|e| e.to_string()))
                {
                    Ok(_) => checks.push(DoctorCheck {
                        label: "Lua configuration".into(),
                        status: DoctorStatus::Ok,
                        detail: Some(config_path.display().to_string()),
                    }),
                    Err(err) => checks.push(DoctorCheck {
                        label: "Lua configuration".into(),
                        status: DoctorStatus::Fail,
                        detail: Some(err),
                    }),
                }
            } else {
                checks.push(DoctorCheck {
                    label: "Lua configuration".into(),
                    status: DoctorStatus::Warn,
                    detail: Some("Original egotop.lua not created yet (defaults active)".into()),
                });
            }
            checks.push(DoctorCheck {
                label: "Theme resources".into(),
                status: DoctorStatus::Ok,
                detail: None,
            });
            checks.push(DoctorCheck {
                label: "Animation resources".into(),
                status: DoctorStatus::Ok,
                detail: None,
            });
            checks.push(DoctorCheck {
                label: "Font resources".into(),
                status: DoctorStatus::Ok,
                detail: None,
            });
            DoctorReport {
                target_name: "original".into(),
                target_version: CURRENT_EGOTOP_VERSION.into(),
                checks,
            }
        }
        ActiveProfileContext::External {
            record,
            package_dir,
            config_path,
        } => {
            let manifest_res = PackageManifest::load_from_path(&package_dir.join("manifest.toml"));
            let manifest = match manifest_res {
                Ok(m) => {
                    checks.push(DoctorCheck {
                        label: "Configuration manifest".into(),
                        status: DoctorStatus::Ok,
                        detail: None,
                    });
                    Some(m)
                }
                Err(err) => {
                    checks.push(DoctorCheck {
                        label: "Configuration manifest".into(),
                        status: DoctorStatus::Fail,
                        detail: Some(err),
                    });
                    None
                }
            };

            let lua_src = fs::read_to_string(&config_path).ok();
            if let (Some(m), Some(src)) = (&manifest, &lua_src) {
                match check_egotop_compatibility(&m.egotop.min_version, CURRENT_EGOTOP_VERSION) {
                    Ok(()) => checks.push(DoctorCheck {
                        label: "Version compatibility".into(),
                        status: DoctorStatus::Ok,
                        detail: Some(format!(">= {}", m.egotop.min_version)),
                    }),
                    Err(err) => checks.push(DoctorCheck {
                        label: "Version compatibility".into(),
                        status: DoctorStatus::Fail,
                        detail: Some(err),
                    }),
                }

                match inspect_local_modifications(&package_dir, Some(&record)) {
                    Ok(st) if !st.is_edited => checks.push(DoctorCheck {
                        label: "Package integrity".into(),
                        status: DoctorStatus::Ok,
                        detail: Some("Matches original installed baseline".into()),
                    }),
                    Ok(_) => checks.push(DoctorCheck {
                        label: "Local modifications".into(),
                        status: DoctorStatus::Warn,
                        detail: Some("EDITED (local modifications detected)".into()),
                    }),
                    Err(err) => checks.push(DoctorCheck {
                        label: "Package integrity".into(),
                        status: DoctorStatus::Fail,
                        detail: Some(err),
                    }),
                }

                match audit_package_directory(&package_dir).and_then(|r| r.into_result()) {
                    Ok(scanned) => checks.push(DoctorCheck {
                        label: "Security audit".into(),
                        status: DoctorStatus::Ok,
                        detail: Some(format!("{scanned} file(s) clean")),
                    }),
                    Err(err) => checks.push(DoctorCheck {
                        label: "Security audit".into(),
                        status: DoctorStatus::Fail,
                        detail: Some(err),
                    }),
                }

                match load_lua_config_str(src, "egotop.lua", Some(&package_dir)) {
                    Ok(_) => checks.push(DoctorCheck {
                        label: "Lua configuration".into(),
                        status: DoctorStatus::Ok,
                        detail: None,
                    }),
                    Err(err) => checks.push(DoctorCheck {
                        label: "Lua configuration".into(),
                        status: DoctorStatus::Fail,
                        detail: Some(err),
                    }),
                }

                let missing_dep = m
                    .dependencies
                    .official
                    .iter()
                    .find(|d| !is_official_dependency_available(d));
                checks.push(DoctorCheck {
                    label: "Dependencies".into(),
                    status: if missing_dep.is_some() {
                        DoctorStatus::Fail
                    } else {
                        DoctorStatus::Ok
                    },
                    detail: missing_dep.map(|d| format!("Missing official dependency '{d}'")),
                });
            } else {
                checks.push(DoctorCheck {
                    label: "Lua configuration".into(),
                    status: DoctorStatus::Fail,
                    detail: Some("egotop.lua could not be read".into()),
                });
            }

            DoctorReport {
                target_name: record.name,
                target_version: record.version,
                checks,
            }
        }
    }
}
