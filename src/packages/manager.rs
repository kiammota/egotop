use crate::config::paths;
use crate::lua::load_lua_config_str;
use crate::packages::archive::is_official_dependency_available;
use crate::packages::identity::{
    compute_file_hashes, compute_package_integrity_hash, normalize_metadata, sha256_bytes,
};
use crate::packages::manifest::{
    CURRENT_EGOTOP_VERSION, ConfigRegistry, InstalledConfigRecord, PackageManifest,
    check_egotop_compatibility,
};
use crate::packages::security::audit_package_directory;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Explicit path bundle for the configuration package manager.
/// Defaults to `~/.config/egotop` and `~/.config/egotop-publishes`, and supports
/// custom temporary roots for isolated unit/integration tests.
#[derive(Debug, Clone)]
pub struct PackagePaths {
    pub root_dir: PathBuf,
    pub configs_dir: PathBuf,
    pub publishes_dir: PathBuf,
    pub original_config_path: PathBuf,
    pub user_manifest_path: PathBuf,
    pub registry_path: PathBuf,
}

impl PackagePaths {
    pub fn default_paths() -> Self {
        let root_dir = paths::original_root_path();
        Self {
            configs_dir: paths::installed_configs_path(),
            publishes_dir: paths::publishes_path(),
            original_config_path: root_dir.join("egotop.lua"),
            user_manifest_path: paths::user_manifest_path(),
            registry_path: paths::registry_path(),
            root_dir,
        }
    }

    pub fn from_roots(root_dir: PathBuf, publishes_dir: PathBuf) -> Self {
        Self {
            configs_dir: root_dir.join("configs"),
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
pub enum ProfileResolution {
    Found(InstalledConfigRecord),
    Ambiguous(Vec<InstalledConfigRecord>),
    NotFound(String),
}

/// Lists all installed configurations using individual manifests on disk as the source of truth,
/// returning `(records, active_identity)` and syncing `registry.toml` cleanly.
pub fn list_installed_configs(
    paths: &PackagePaths,
) -> Result<(Vec<InstalledConfigRecord>, Option<String>), String> {
    let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
        .ok()
        .and_then(|r| r.active_identity);
    let registry = ConfigRegistry::rebuild_from_disk(&paths.configs_dir, prev_active)?;
    if paths.root_dir.is_dir() {
        let _ = registry.save(&paths.registry_path);
    }
    Ok((registry.configs, registry.active_identity))
}

/// Resolves an installed configuration by full/prefix SHA-256 identity, `name@version`,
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

    // 1. Exact or prefix match on identity hash (minimum 6 hex chars).
    if q.len() >= 6 {
        let hash_matches: Vec<_> = records
            .iter()
            .filter(|r| r.identity_hash.starts_with(&q))
            .cloned()
            .collect();
        if hash_matches.len() == 1 {
            return Ok(ProfileResolution::Found(hash_matches[0].clone()));
        }
        if hash_matches.len() > 1 {
            return Ok(ProfileResolution::Ambiguous(hash_matches));
        }
    }

    // 2. Match `name@version`.
    if let Some((name_part, ver_part)) = q.split_once('@') {
        let matches: Vec<_> = records
            .iter()
            .filter(|r| {
                normalize_metadata(&r.name) == normalize_metadata(name_part)
                    && normalize_metadata(&r.version) == normalize_metadata(ver_part)
            })
            .cloned()
            .collect();
        return match matches.len() {
            0 => Ok(ProfileResolution::NotFound(query.to_string())),
            1 => Ok(ProfileResolution::Found(matches[0].clone())),
            _ => Ok(ProfileResolution::Ambiguous(matches)),
        };
    }

    // 3. Match exact package name or dir_name.
    let matches: Vec<_> = records
        .iter()
        .filter(|r| normalize_metadata(&r.name) == q || r.dir_name.eq_ignore_ascii_case(&q))
        .cloned()
        .collect();
    match matches.len() {
        0 => Ok(ProfileResolution::NotFound(query.to_string())),
        1 => Ok(ProfileResolution::Found(matches[0].clone())),
        _ => Ok(ProfileResolution::Ambiguous(matches)),
    }
}

/// Detailed local-modification status for an installed configuration directory.
///
/// Clearly separates:
/// - `published_identity_hash`: deterministic identity hash from the original published package.
/// - `installed_integrity_hash`: original baseline aggregate SHA-256 captured at install time.
/// - `current_integrity_hash`: live aggregate SHA-256 computed from actual file contents on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEditStatus {
    pub is_edited: bool,
    pub published_identity_hash: String,
    pub installed_integrity_hash: String,
    pub current_integrity_hash: String,
    pub modified_files: Vec<String>,
    pub added_files: Vec<String>,
    pub removed_files: Vec<String>,
}

fn collect_managed_file_hashes(
    root: &Path,
    current: &Path,
    out: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let entries =
        fs::read_dir(current).map_err(|e| format!("Cannot read '{}': {e}", current.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("Cannot stat '{}': {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_managed_file_hashes(root, &path, out)?;
            continue;
        }
        if !meta.file_type().is_file() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == "manifest.toml" {
            continue;
        }
        let bytes = fs::read(&path)
            .map_err(|e| format!("Cannot read '{}' for content hashing: {e}", path.display()))?;
        out.insert(rel, sha256_bytes(&bytes));
    }
    Ok(())
}

/// Inspects an installed configuration directory by hashing actual file contents on disk
/// and comparing them against the original installed baseline (never mtime-only).
///
/// - Modified, added, or removed managed files set `is_edited = true`.
/// - Restoring the exact original bytes clears `is_edited` back to `false` automatically.
/// - Never mutates `manifest.toml` or overwrites the baseline hashes.
pub fn inspect_local_modifications(
    package_dir: &Path,
    baseline: Option<&InstalledConfigRecord>,
) -> Result<LocalEditStatus, String> {
    let manifest = PackageManifest::load_from_path(&package_dir.join("manifest.toml"))?;
    let baseline_files: &BTreeMap<String, String> = match baseline {
        Some(rec) if !rec.installed_files.is_empty() => &rec.installed_files,
        _ => &manifest.integrity.files,
    };
    let installed_integrity_hash = match baseline {
        Some(rec) if !rec.integrity_hash.is_empty() => rec.integrity_hash.clone(),
        _ if !manifest.integrity.hash.is_empty() => manifest.integrity.hash.clone(),
        _ => compute_package_integrity_hash(baseline_files),
    };

    let mut current_files = BTreeMap::new();
    collect_managed_file_hashes(package_dir, package_dir, &mut current_files)?;
    let current_integrity_hash = compute_package_integrity_hash(&current_files);

    let mut modified_files = Vec::new();
    let mut added_files = Vec::new();
    let mut removed_files = Vec::new();

    for (rel, orig_hash) in baseline_files {
        match current_files.get(rel) {
            None => removed_files.push(rel.clone()),
            Some(cur_hash) if cur_hash != orig_hash => modified_files.push(rel.clone()),
            Some(_) => {}
        }
    }
    for rel in current_files.keys() {
        if !baseline_files.contains_key(rel) {
            added_files.push(rel.clone());
        }
    }

    let is_edited =
        !modified_files.is_empty() || !added_files.is_empty() || !removed_files.is_empty();

    Ok(LocalEditStatus {
        is_edited,
        published_identity_hash: manifest.identity.hash,
        installed_integrity_hash,
        current_integrity_hash,
        modified_files,
        added_files,
        removed_files,
    })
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

    let expected_dir = manifest.expected_dir_name();
    if expected_dir != dir_name {
        return Err(format!(
            "Directory name '{dir_name}' does not match calculated identity '{expected_dir}'"
        ));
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
                    format!(
                        "{}@{} by {} ({})",
                        c.name,
                        c.version,
                        c.author,
                        &c.identity_hash[..c.identity_hash.len().min(12)]
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "Ambiguous configuration '{query}'. Specify name@version or identity hash: {list}"
            ));
        }
    };

    let package_dir = paths.configs_dir.join(&record.dir_name);
    verify_installed_directory_with_status(&package_dir, Some(&record))?;

    let mut registry =
        ConfigRegistry::rebuild_from_disk(&paths.configs_dir, Some(record.identity_hash.clone()))?;
    registry.active_identity = Some(record.identity_hash.clone());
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
    let mut registry = ConfigRegistry::rebuild_from_disk(&paths.configs_dir, None)?;
    registry.active_identity = None;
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
        && let Some(active_hash) = reg.active_identity
        && let Ok(rebuilt) =
            ConfigRegistry::rebuild_from_disk(&paths.configs_dir, Some(active_hash.clone()))
        && let Some(record) = rebuilt
            .configs
            .into_iter()
            .find(|r| r.identity_hash == active_hash)
    {
        let package_dir = paths.configs_dir.join(&record.dir_name);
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
                    format!(
                        "{}@{} by {} ({})",
                        c.name,
                        c.version,
                        c.author,
                        &c.identity_hash[..c.identity_hash.len().min(12)]
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "Ambiguous configuration '{trimmed}'. Specify name@version or identity hash: {list}"
            ));
        }
    };

    let current_reg = ConfigRegistry::load_or_default(&paths.registry_path).unwrap_or_default();
    let was_active = current_reg.active_identity.as_deref() == Some(&record.identity_hash);

    if was_active {
        deactivate_to_original(paths)?;
    }

    let target_dir = paths.configs_dir.join(&record.dir_name);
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
        current_reg.active_identity
    };
    let rebuilt = ConfigRegistry::rebuild_from_disk(&paths.configs_dir, keep_active)?;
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

    // Registry consistency check.
    let reg_result = ConfigRegistry::load_or_default(&paths.registry_path);
    match &reg_result {
        Ok(reg) => {
            let issues = reg.verify_consistency(&paths.configs_dir);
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
                let package_dir = paths.configs_dir.join(&rec.dir_name);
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
                let edit_status = inspect_local_modifications(&package_dir, Some(&record)).ok();
                match m.verify_identity_against_lua(src) {
                    Ok(()) => checks.push(DoctorCheck {
                        label: "Identity verification".into(),
                        status: DoctorStatus::Ok,
                        detail: None,
                    }),
                    Err(_) if edit_status.as_ref().is_some_and(|s| s.is_edited) => {
                        checks.push(DoctorCheck {
                            label: "Identity verification".into(),
                            status: DoctorStatus::Warn,
                            detail: Some(format!(
                                "EDITED locally (original published identity: {})",
                                &m.identity.hash[..m.identity.hash.len().min(12)]
                            )),
                        });
                    }
                    Err(err) => checks.push(DoctorCheck {
                        label: "Identity verification".into(),
                        status: DoctorStatus::Fail,
                        detail: Some(err),
                    }),
                }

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

                match &edit_status {
                    Some(st) if !st.is_edited => checks.push(DoctorCheck {
                        label: "Package integrity".into(),
                        status: DoctorStatus::Ok,
                        detail: Some("Matches original installed baseline".into()),
                    }),
                    Some(st) => checks.push(DoctorCheck {
                        label: "Local modifications".into(),
                        status: DoctorStatus::Warn,
                        detail: Some(format!(
                            "EDITED ({} modified, {} added, {} removed)",
                            st.modified_files.len(),
                            st.added_files.len(),
                            st.removed_files.len()
                        )),
                    }),
                    None => {
                        let expected_files: Vec<String> =
                            m.integrity.files.keys().cloned().collect();
                        match compute_file_hashes(&package_dir, &expected_files) {
                            Ok(_) => checks.push(DoctorCheck {
                                label: "Package integrity".into(),
                                status: DoctorStatus::Ok,
                                detail: None,
                            }),
                            Err(err) => checks.push(DoctorCheck {
                                label: "Package integrity".into(),
                                status: DoctorStatus::Fail,
                                detail: Some(err),
                            }),
                        }
                    }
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

                for (label, prefix) in [
                    ("Theme resources", "themes/"),
                    ("Animation resources", "animations/"),
                    ("Font resources", "fonts/"),
                ] {
                    let missing = m
                        .integrity
                        .files
                        .keys()
                        .filter(|k| k.starts_with(prefix))
                        .find(|k| !package_dir.join(k).is_file());
                    checks.push(DoctorCheck {
                        label: label.into(),
                        status: if missing.is_some() {
                            DoctorStatus::Fail
                        } else {
                            DoctorStatus::Ok
                        },
                        detail: missing.map(|f| format!("Missing '{f}'")),
                    });
                }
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
