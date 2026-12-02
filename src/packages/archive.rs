use crate::lua::builtins::find_builtin_source;
use crate::lua::load_lua_config_str;
use crate::packages::discovery::discover_configuration_resources;
use crate::packages::identity::{
    HASH_FILE_MAX_BYTES, compute_package_hash_dir_with_deadline, compute_package_hash_memory,
    config_dir_name, format_hash_file_contents, hash_malformed_error, hash_mismatch_error,
    hash_missing_error, normalize_metadata, parse_hash_file_bytes, read_and_parse_hash_file,
    validate_package_rel_path,
};
use crate::packages::limits::{
    DEFAULT_SECURITY_LIMITS, FORBIDDEN_EXECUTABLE_EXTENSIONS, HASH_FILE_NAME,
    NESTED_ARCHIVE_EXTENSIONS, PackageSecurityLimits, is_allowed_package_rel_path, security_reject,
};
use crate::packages::manager::{PackagePaths, inspect_local_modifications};
use crate::packages::manifest::{
    CURRENT_EGOTOP_VERSION, ConfigRegistry, DependenciesSection, InstalledConfigRecord,
    PackageManifest, PackageOrigin, UserPublisherManifest, check_egotop_compatibility,
    format_authors, load_origin_metadata, save_origin_metadata,
};
use crate::packages::security::{audit_lua_bytes, audit_package_directory_with_limits};
use crate::ui::fonts::available_fonts;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_temp_suffix() -> String {
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}-{seq}", std::process::id())
}

/// Callback interface for reporting real step-by-step progress during packaging/publishing.
pub trait PublishProgress {
    fn on_step(&mut self, message: &str);
}

pub struct SilentProgress;
impl PublishProgress for SilentProgress {
    fn on_step(&mut self, _message: &str) {}
}

#[derive(Debug, Clone)]
pub struct PublishOutcome {
    pub manifest: PackageManifest,
    pub package_hash: String,
    pub archive_path: PathBuf,
    pub file_count: usize,
    pub archive_size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct PublishedPackageSummary {
    pub archive_path: PathBuf,
    pub manifest: PackageManifest,
    pub package_hash: String,
}

#[derive(Debug, Clone)]
pub enum InstallResolution {
    Installed(InstallOutcome),
    AlreadyInstalled(InstalledConfigRecord),
    Ambiguous(Vec<PublishedPackageSummary>),
    NotFound(String),
}

#[derive(Debug, Clone)]
pub struct InstallOutcome {
    pub record: InstalledConfigRecord,
    pub install_dir: PathBuf,
    pub file_count: usize,
}

/// Strict path validator protecting against ZIP Slip, path traversal, absolute paths,
/// Windows drive prefixes, backslashes, and NUL bytes.
pub fn validate_archive_rel_path(raw: &str) -> Result<String, String> {
    if raw.is_empty()
        || raw.contains('\0')
        || raw.contains('\\')
        || raw.chars().any(|c| c.is_control())
    {
        return Err(security_reject(format!(
            "Path traversal attempt detected: unsafe archive entry path '{raw}'."
        )));
    }
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(security_reject("Empty archive entry path."));
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err(security_reject(format!(
            "Path traversal attempt detected: absolute path '{raw}' is forbidden."
        )));
    }
    for comp in path.components() {
        match comp {
            Component::Normal(_) => {}
            Component::CurDir => {
                return Err(security_reject(format!(
                    "Path traversal attempt detected: relative '.' component in '{raw}'."
                )));
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(security_reject(format!(
                    "Path traversal attempt detected in archive entry '{raw}'."
                )));
            }
        }
    }
    Ok(trimmed.to_string())
}

/// Lists all valid published ZIP archives found in `publishes_dir`.
pub fn list_published_archives(
    publishes_dir: &Path,
) -> Result<Vec<PublishedPackageSummary>, String> {
    let mut results = Vec::new();
    if !publishes_dir.is_dir() {
        return Ok(results);
    }
    let mut entries: Vec<_> = fs::read_dir(publishes_dir)
        .map_err(|e| {
            format!(
                "Cannot read publishes directory '{}': {e}",
                publishes_dir.display()
            )
        })?
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("zip") {
            continue;
        }
        if let Ok((manifest, Some(package_hash))) =
            inspect_zip_manifest_and_hash_with_limits(&path, &DEFAULT_SECURITY_LIMITS)
        {
            results.push(PublishedPackageSummary {
                archive_path: path,
                manifest,
                package_hash,
            });
        }
    }
    Ok(results)
}

/// Reads and validates `manifest.toml` inside a ZIP archive without extracting it.
pub fn inspect_zip_manifest(zip_path: &Path) -> Result<PackageManifest, String> {
    inspect_zip_manifest_with_limits(zip_path, &DEFAULT_SECURITY_LIMITS)
}

/// Reads and validates `manifest.toml` inside a ZIP archive under explicit resource limits.
pub fn inspect_zip_manifest_with_limits(
    zip_path: &Path,
    limits: &PackageSecurityLimits,
) -> Result<PackageManifest, String> {
    let (manifest, _) = inspect_zip_manifest_and_hash_with_limits(zip_path, limits)?;
    Ok(manifest)
}

/// Reads `manifest.toml` and (if present) `hash.egotop` from a ZIP archive without extracting it.
pub fn inspect_zip_manifest_and_hash_with_limits(
    zip_path: &Path,
    limits: &PackageSecurityLimits,
) -> Result<(PackageManifest, Option<String>), String> {
    let meta = fs::metadata(zip_path).map_err(|e| {
        security_reject(format!("Cannot stat archive '{}': {e}", zip_path.display()))
    })?;
    if meta.len() > limits.max_archive_bytes {
        return Err(security_reject(format!(
            "Archive exceeds the maximum allowed size ({} bytes > {} bytes).",
            meta.len(),
            limits.max_archive_bytes
        )));
    }

    let file = File::open(zip_path)
        .map_err(|e| security_reject(format!("Cannot open ZIP '{}': {e}", zip_path.display())))?;
    let mut archive = ZipArchive::new(file).map_err(|e| {
        security_reject(format!(
            "Corrupted or invalid ZIP archive '{}': {e}",
            zip_path.display()
        ))
    })?;

    let mut manifest: Option<PackageManifest> = None;
    let mut package_hash: Option<String> = None;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| security_reject(format!("Failed reading ZIP entry #{i}: {e}")))?;
        let raw_name = entry.name().to_string();
        if entry.is_dir() {
            continue;
        }
        if entry.enclosed_name().is_none() {
            return Err(security_reject(format!(
                "Path traversal attempt detected in archive entry '{raw_name}'."
            )));
        }
        let clean = validate_archive_rel_path(&raw_name)?;
        let stripped = strip_package_root_prefix(&clean);
        if stripped == "manifest.toml" {
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = entry
                    .read(&mut chunk)
                    .map_err(|e| security_reject(format!("Invalid manifest.toml: {e}")))?;
                if n == 0 {
                    break;
                }
                if (bytes.len() + n) as u64 > limits.max_manifest_bytes {
                    return Err(security_reject(format!(
                        "Invalid manifest.toml: exceeds maximum allowed size ({} bytes).",
                        limits.max_manifest_bytes
                    )));
                }
                bytes.extend_from_slice(&chunk[..n]);
            }
            manifest = Some(PackageManifest::from_toml_bytes_with_limits(
                &bytes, limits,
            )?);
        } else if stripped == HASH_FILE_NAME {
            let mut bytes = Vec::new();
            let mut chunk = [0u8; 256];
            loop {
                let n = entry.read(&mut chunk).map_err(|_| hash_malformed_error())?;
                if n == 0 {
                    break;
                }
                if bytes.len() + n > HASH_FILE_MAX_BYTES {
                    return Err(hash_malformed_error());
                }
                bytes.extend_from_slice(&chunk[..n]);
            }
            package_hash = Some(parse_hash_file_bytes(&bytes)?);
        }
    }

    let Some(m) = manifest else {
        return Err(security_reject(format!(
            "Invalid manifest.toml: archive '{}' does not contain manifest.toml.",
            zip_path.display()
        )));
    };
    Ok((m, package_hash))
}

pub fn ensure_not_publishing_fork(
    paths: &PackagePaths,
    source_root: &Path,
    egotop_lua_path: &Path,
) -> Result<(), String> {
    let check_dir = |dir: &Path| -> Result<(), String> {
        if load_origin_metadata(dir)
            .as_ref()
            .is_some_and(crate::packages::manifest::PackageOrigin::is_fork)
        {
            return Err(
                "Cannot publish a locally forked package directly. Local forks are independent user snapshots and cannot be published as original or official packages. Create a standalone configuration directory with your own package name and authors to publish it."
                    .to_string(),
            );
        }
        if dir
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n.starts_with(crate::packages::identity::FORK_DIR_PREFIX))
        {
            return Err(
                "Cannot publish from a local fork directory ('forked-*'). Create a standalone configuration directory with your own package name and authors to publish it."
                    .to_string(),
            );
        }
        if let (Ok(canon_dir), Ok(canon_pkgs)) =
            (dir.canonicalize(), paths.packages_dir.canonicalize())
            && let Ok(rel) = canon_dir.strip_prefix(&canon_pkgs)
            && let Some(first) = rel.components().next()
            && first
                .as_os_str()
                .to_str()
                .is_some_and(|n| n.starts_with(crate::packages::identity::FORK_DIR_PREFIX))
        {
            return Err(
                "Cannot publish files belonging to a local fork ('forked-*'). Create a standalone configuration directory with your own package name and authors to publish it."
                    .to_string(),
            );
        }
        Ok(())
    };

    check_dir(source_root)?;
    if let Some(parent) = egotop_lua_path.parent() {
        check_dir(parent)?;
    }
    Ok(())
}

/// Full publish workflow:
/// 1. Reject local forks (`forked-*` / `OriginKind::LocalFork`).
/// 2. Discover dependencies & local files.
/// 2. Collect required files and audit Lua sources.
/// 3. Validate metadata & serialize `manifest.toml`.
/// 4. Compute canonical package SHA-256 hash using `compute_package_hash_memory`.
/// 5. Generate `hash.egotop` (`sha256:<hex>\n`) and verify no duplicate hash/content/version conflicts.
/// 6. Create temporary ZIP archive containing `manifest.toml`, `hash.egotop`, and all local files.
/// 7. Extract ZIP into temporary verification directory and re-verify `hash.egotop` + computed hash.
/// 8. Atomically commit `<name>-<version>.zip` into `publishes_dir`.
pub fn publish_configuration(
    paths: &PackagePaths,
    source_root: &Path,
    egotop_lua_path: &Path,
    publisher_meta: &UserPublisherManifest,
    progress: &mut dyn PublishProgress,
) -> Result<PublishOutcome, String> {
    ensure_not_publishing_fork(paths, source_root, egotop_lua_path)?;
    progress.on_step("Reading manifest");
    let (pkg_section, egotop_section) = publisher_meta.into_package_sections()?;

    progress.on_step("Resolving dependencies");
    let discovered = discover_configuration_resources(source_root, egotop_lua_path)?;

    let lua_raw = fs::read_to_string(egotop_lua_path).map_err(|e| {
        format!(
            "Cannot read '{}' for publishing: {e}",
            egotop_lua_path.display()
        )
    })?;
    load_lua_config_str(&lua_raw, "egotop.lua", Some(source_root))
        .map_err(|e| format!("Cannot publish invalid Lua configuration: {e}"))?;

    progress.on_step(&format!(
        "Collecting {} files",
        discovered.local_files.len()
    ));
    let mut file_contents: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for rel in &discovered.local_files {
        let full = if rel == "egotop.lua" {
            egotop_lua_path.to_path_buf()
        } else {
            source_root.join(rel)
        };
        let bytes = fs::read(&full)
            .map_err(|e| format!("Missing required resource '{}': {e}", full.display()))?;
        if rel.ends_with(".lua") {
            let violations = audit_lua_bytes(rel, &bytes);
            if !violations.is_empty() {
                let msg = violations
                    .iter()
                    .take(5)
                    .map(|v| format!("  - {v}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(format!("Security audit blocked publishing '{rel}':\n{msg}"));
            }
        }
        file_contents.insert(rel.clone(), bytes);
    }

    let manifest = PackageManifest {
        package: pkg_section,
        egotop: egotop_section,
        dependencies: DependenciesSection {
            official: discovered.official_dependencies,
        },
    };
    let manifest_toml = manifest.to_toml_string()?;

    progress.on_step("Calculating package hash");
    let mut hash_inputs = file_contents.clone();
    hash_inputs.insert(
        "manifest.toml".to_string(),
        manifest_toml.as_bytes().to_vec(),
    );
    let package_hash = compute_package_hash_memory(&hash_inputs)?;
    let hash_file_contents = format_hash_file_contents(&package_hash);

    fs::create_dir_all(&paths.publishes_dir).map_err(|e| {
        format!(
            "Cannot create publishes directory '{}': {e}",
            paths.publishes_dir.display()
        )
    })?;

    // Check publication rules against all existing published archives.
    let existing = list_published_archives(&paths.publishes_dir)?;
    let norm_name = normalize_metadata(&manifest.package.name);
    let norm_authors: Vec<String> = manifest
        .package
        .authors
        .iter()
        .map(|a| normalize_metadata(a))
        .collect();
    let norm_ver = normalize_metadata(&manifest.package.version);

    for prev in &existing {
        if prev.package_hash == package_hash {
            return Err(format!(
                "Duplicate package content: '{}' ({}) is already published at '{}'",
                manifest.package.name,
                package_hash,
                prev.archive_path.display()
            ));
        }
        let prev_authors: Vec<String> = prev
            .manifest
            .package
            .authors
            .iter()
            .map(|a| normalize_metadata(a))
            .collect();
        if normalize_metadata(&prev.manifest.package.name) == norm_name
            && prev_authors == norm_authors
            && normalize_metadata(&prev.manifest.package.version) == norm_ver
        {
            return Err(format!(
                "Version {} for '{}' by '{}' is already published; bump the version before publishing",
                manifest.package.version,
                manifest.package.name,
                format_authors(&manifest.package.authors)
            ));
        }
    }

    let archive_filename = format!(
        "{}-{}.zip",
        manifest.package.name.trim(),
        manifest.package.version.trim()
    );
    let final_archive_path = paths.publishes_dir.join(&archive_filename);
    if final_archive_path.exists() {
        return Err(format!(
            "Target archive '{}' already exists (refusing to overwrite silently)",
            final_archive_path.display()
        ));
    }

    progress.on_step("Creating ZIP archive");
    let suffix = next_temp_suffix();
    let tmp_zip_path = paths
        .publishes_dir
        .join(format!(".{archive_filename}.{suffix}.tmp"));
    let verify_dir = std::env::temp_dir().join(format!("egotop-publish-verify-{suffix}"));

    let result = (|| -> Result<u64, String> {
        let zip_file = File::create(&tmp_zip_path).map_err(|e| {
            format!(
                "Cannot create temporary ZIP '{}': {e}",
                tmp_zip_path.display()
            )
        })?;
        let mut writer = ZipWriter::new(zip_file);
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let root_prefix = manifest.package.name.trim();

        writer
            .start_file(format!("{root_prefix}/manifest.toml"), opts)
            .map_err(|e| format!("Failed writing manifest.toml to ZIP: {e}"))?;
        writer
            .write_all(manifest_toml.as_bytes())
            .map_err(|e| format!("Failed writing manifest bytes to ZIP: {e}"))?;

        writer
            .start_file(format!("{root_prefix}/{HASH_FILE_NAME}"), opts)
            .map_err(|e| format!("Failed writing {HASH_FILE_NAME} to ZIP: {e}"))?;
        writer
            .write_all(hash_file_contents.as_bytes())
            .map_err(|e| format!("Failed writing {HASH_FILE_NAME} bytes to ZIP: {e}"))?;

        for (rel, bytes) in &file_contents {
            writer
                .start_file(format!("{root_prefix}/{rel}"), opts)
                .map_err(|e| format!("Failed adding '{rel}' to ZIP: {e}"))?;
            writer
                .write_all(bytes)
                .map_err(|e| format!("Failed writing '{rel}' bytes to ZIP: {e}"))?;
        }
        writer
            .finish()
            .map_err(|e| format!("Failed finalizing ZIP archive: {e}"))?;

        progress.on_step("Verifying package integrity");
        let (_, verified_hash) = extract_and_verify_zip(&tmp_zip_path, &verify_dir)?;
        if verified_hash != package_hash {
            return Err(hash_mismatch_error(&package_hash, &verified_hash));
        }

        let size = fs::metadata(&tmp_zip_path)
            .map_err(|e| format!("Failed to stat ZIP archive: {e}"))?
            .len();

        fs::rename(&tmp_zip_path, &final_archive_path).map_err(|e| {
            format!(
                "Failed to commit published archive '{}': {e}",
                final_archive_path.display()
            )
        })?;
        Ok(size)
    })();

    let _ = fs::remove_dir_all(&verify_dir);
    if result.is_err() {
        let _ = fs::remove_file(&tmp_zip_path);
    }
    let archive_size_bytes = result?;

    Ok(PublishOutcome {
        file_count: file_contents.len() + 2, // manifest.toml + hash.egotop + files
        manifest,
        package_hash,
        archive_path: final_archive_path,
        archive_size_bytes,
    })
}

/// Atomic install workflow from local publishes directory (`~/.config/egotop-publishes/`),
/// direct `.zip` path, or package directory.
pub fn install_configuration(
    paths: &PackagePaths,
    query: &str,
) -> Result<InstallResolution, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err("Install target cannot be empty".into());
    }

    if Path::new(trimmed).is_dir() && Path::new(trimmed).join("manifest.toml").is_file() {
        return install_from_directory(paths, Path::new(trimmed));
    }

    let zip_path = if trimmed.ends_with(".zip") && Path::new(trimmed).is_file() {
        PathBuf::from(trimmed)
    } else {
        let candidates = list_published_archives(&paths.publishes_dir)?;
        let matches = match_published_candidates(&candidates, trimmed);
        match matches.len() {
            0 => return Ok(InstallResolution::NotFound(trimmed.to_string())),
            1 => matches[0].archive_path.clone(),
            _ => return Ok(InstallResolution::Ambiguous(matches)),
        }
    };

    install_from_zip_path(paths, &zip_path)
}

/// Installs a configuration ZIP following the strict 8-step pipeline:
/// 1. Archive size and `manifest.toml` limits/schema
/// 2. Egotop version compatibility
/// 3. Quarantine extraction (`staging_dir`)
/// 4. `hash.egotop` presence, strict syntax, and quarantine hash comparison (ZERO Lua executed)
/// 5. Static security audit (ZERO Lua executed)
/// 6. Sandboxed Lua 5.4 VM validation
/// 7. Atomic rename into `packages/<name>-<package_hash>/` + `registry.toml` update
/// 8. Complete quarantine cleanup on any error
pub fn install_from_zip_path(
    paths: &PackagePaths,
    zip_path: &Path,
) -> Result<InstallResolution, String> {
    install_from_zip_path_with_origin(paths, zip_path, None)
}

pub fn install_from_zip_path_with_origin(
    paths: &PackagePaths,
    zip_path: &Path,
    origin: Option<&PackageOrigin>,
) -> Result<InstallResolution, String> {
    // Steps 1 & 2: Inspect manifest & limits and check compatibility before staging.
    let pre_manifest = inspect_zip_manifest(zip_path)?;
    check_egotop_compatibility(&pre_manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;

    fs::create_dir_all(&paths.packages_dir).map_err(|e| {
        format!(
            "Cannot create packages directory '{}': {e}",
            paths.packages_dir.display()
        )
    })?;

    let suffix = next_temp_suffix();
    let staging_dir = paths.packages_dir.join(format!(".install-tmp-{suffix}"));

    let install_result = (|| -> Result<InstallResolution, String> {
        // Steps 3 & 4: Extract into quarantine and verify `hash.egotop` + computed package hash
        // BEFORE running static audit or executing any Lua code.
        let (verified_manifest, package_hash) =
            extract_and_verify_zip_with_limits(zip_path, &staging_dir, &DEFAULT_SECURITY_LIMITS)?;
        check_egotop_compatibility(
            &verified_manifest.egotop.min_version,
            CURRENT_EGOTOP_VERSION,
        )?;

        let dir_name = config_dir_name(&verified_manifest.package.name, &package_hash);
        let final_dir = paths.packages_dir.join(&dir_name);
        if final_dir.is_dir() {
            let existing_manifest =
                PackageManifest::load_from_path(&final_dir.join("manifest.toml"))
                    .unwrap_or(verified_manifest);
            let mut resolved_origin = load_origin_metadata(&final_dir);
            if resolved_origin.is_none()
                && let Some(orig) = origin
            {
                save_origin_metadata(&final_dir, orig)?;
                resolved_origin = Some(orig.clone());
                let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
                    .ok()
                    .and_then(|r| r.active_package);
                let registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, prev_active)?;
                registry.save(&paths.registry_path)?;
            }
            return Ok(InstallResolution::AlreadyInstalled(InstalledConfigRecord {
                name: existing_manifest.package.name,
                version: existing_manifest.package.version,
                authors: existing_manifest.package.authors,
                description: existing_manifest.package.description,
                license: existing_manifest.package.license,
                package_hash,
                dir_name,
                origin: resolved_origin,
            }));
        }

        // Validate declared official dependencies exist in this Egotop build.
        for dep in &verified_manifest.dependencies.official {
            if !is_official_dependency_available(dep) {
                return Err(format!(
                    "Missing official Egotop dependency '{dep}' required by {}@{}",
                    verified_manifest.package.name, verified_manifest.package.version
                ));
            }
        }

        // Step 5: Static security audit (ZERO Lua executed).
        audit_package_directory_with_limits(&staging_dir, &DEFAULT_SECURITY_LIMITS)?
            .into_result()?;

        // Step 6: Validate Lua configuration cleanly within the isolated staging directory.
        let lua_path = staging_dir.join("egotop.lua");
        let lua_src = fs::read_to_string(&lua_path)
            .map_err(|e| format!("Extracted package missing egotop.lua: {e}"))?;
        load_lua_config_str(&lua_src, "egotop.lua", Some(&staging_dir))
            .map_err(|e| format!("Package Lua validation failed: {e}"))?;

        let file_count = count_regular_files(&staging_dir);

        // Step 7: Atomic move into final destination.
        fs::rename(&staging_dir, &final_dir).map_err(|e| {
            format!(
                "Failed to move staged configuration into '{}': {e}",
                final_dir.display()
            )
        })?;

        let mut stored_origin = origin.cloned();
        if let Some(ref mut orig) = stored_origin {
            if orig.upstream_package_hash.is_none() {
                orig.upstream_package_hash = Some(package_hash.clone());
            }
            save_origin_metadata(&final_dir, orig)?;
        }

        let record = InstalledConfigRecord {
            name: verified_manifest.package.name,
            version: verified_manifest.package.version,
            authors: verified_manifest.package.authors,
            description: verified_manifest.package.description,
            license: verified_manifest.package.license,
            package_hash,
            dir_name,
            origin: stored_origin,
        };

        let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
            .ok()
            .and_then(|r| r.active_package);
        let registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, prev_active)?;
        registry.save(&paths.registry_path)?;

        Ok(InstallResolution::Installed(InstallOutcome {
            file_count,
            record,
            install_dir: final_dir,
        }))
    })();

    // Step 8: Always clean quarantine staging directory on failure or AlreadyInstalled.
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }

    install_result
}

/// Extracts a ZIP archive into `dest_dir` with full ZIP Slip protection and verifies `hash.egotop`.
pub fn extract_and_verify_zip(
    zip_path: &Path,
    dest_dir: &Path,
) -> Result<(PackageManifest, String), String> {
    extract_and_verify_zip_with_limits(zip_path, dest_dir, &DEFAULT_SECURITY_LIMITS)
}

/// Extracts a ZIP archive into quarantine `dest_dir` under strict streaming limits,
/// validates `manifest.toml`, and verifies `hash.egotop` via the canonical `compute_package_hash`
/// function with ZERO static audit and ZERO Lua execution.
pub fn extract_and_verify_zip_with_limits(
    zip_path: &Path,
    dest_dir: &Path,
    limits: &PackageSecurityLimits,
) -> Result<(PackageManifest, String), String> {
    let started = Instant::now();
    let archive_meta = fs::metadata(zip_path)
        .map_err(|e| security_reject(format!("Cannot stat ZIP '{}': {e}", zip_path.display())))?;
    if archive_meta.len() > limits.max_archive_bytes {
        return Err(security_reject(format!(
            "Archive exceeds the maximum allowed size ({} bytes > {} bytes).",
            archive_meta.len(),
            limits.max_archive_bytes
        )));
    }

    if dest_dir.exists() {
        let _ = fs::remove_dir_all(dest_dir);
    }
    fs::create_dir_all(dest_dir).map_err(|e| {
        format!(
            "Cannot create staging directory '{}': {e}",
            dest_dir.display()
        )
    })?;
    let canonical_dest = fs::canonicalize(dest_dir)
        .map_err(|e| format!("Cannot canonicalize staging directory: {e}"))?;

    let file = File::open(zip_path)
        .map_err(|e| security_reject(format!("Cannot open ZIP '{}': {e}", zip_path.display())))?;
    let mut archive = ZipArchive::new(file).map_err(|e| {
        security_reject(format!(
            "Corrupted or invalid ZIP archive '{}': {e}",
            zip_path.display()
        ))
    })?;

    let mut extracted_files: BTreeSet<String> = BTreeSet::new();
    let mut seen_ci_paths: BTreeSet<String> = BTreeSet::new();
    let mut total_uncompressed: u64 = 0;

    for i in 0..archive.len() {
        if started.elapsed().as_millis() as u64 > limits.max_validation_ms {
            return Err(security_reject(format!(
                "Package validation exceeded maximum allowed time ({} ms).",
                limits.max_validation_ms
            )));
        }

        let mut entry = archive
            .by_index(i)
            .map_err(|e| security_reject(format!("Corrupted ZIP entry #{i}: {e}")))?;
        let raw_name = entry.name().to_string();

        // Reject Unix symlinks (S_IFLNK = 0o120000) and special files (FIFO/char/block/socket).
        if let Some(mode) = entry.unix_mode() {
            let file_type = mode & 0o170000;
            if file_type == 0o120000 {
                return Err(security_reject(format!(
                    "Unauthorized symbolic link detected in archive: '{raw_name}'."
                )));
            }
            if matches!(file_type, 0o010000 | 0o020000 | 0o060000 | 0o140000) {
                return Err(security_reject(format!(
                    "Special file type forbidden in archive: '{raw_name}'."
                )));
            }
        }

        if entry.enclosed_name().is_none() {
            return Err(security_reject(format!(
                "Path traversal attempt detected in archive entry '{raw_name}'."
            )));
        }
        let clean_full = validate_archive_rel_path(&raw_name)?;
        if entry.is_dir() {
            continue;
        }

        let rel = strip_package_root_prefix(&clean_full);
        let rel = validate_archive_rel_path(&rel)?;
        validate_package_rel_path(&rel)?;

        if rel.len() > limits.max_path_len {
            return Err(security_reject(format!(
                "Path '{rel}' exceeds maximum allowed length ({} bytes).",
                limits.max_path_len
            )));
        }
        let depth = rel.split('/').count();
        if depth > limits.max_dir_depth {
            return Err(security_reject(format!(
                "Path '{rel}' exceeds maximum allowed directory depth ({}).",
                limits.max_dir_depth
            )));
        }

        if extracted_files.contains(&rel) {
            return Err(security_reject(format!(
                "Duplicate file path detected in archive: '{rel}'."
            )));
        }
        let ci_key = rel.to_ascii_lowercase();
        if !seen_ci_paths.insert(ci_key) {
            return Err(security_reject(format!(
                "Case-insensitive filename collision detected in archive: '{rel}'."
            )));
        }

        if extracted_files.len() >= limits.max_file_count {
            return Err(security_reject(format!(
                "Archive exceeds the maximum allowed file count ({}).",
                limits.max_file_count
            )));
        }

        let ext = Path::new(&rel)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if NESTED_ARCHIVE_EXTENSIONS.contains(&ext.as_str()) {
            return Err(security_reject(format!(
                "Nested archive file '{rel}' is forbidden."
            )));
        }
        if FORBIDDEN_EXECUTABLE_EXTENSIONS.contains(&ext.as_str()) {
            return Err(security_reject(format!(
                "Forbidden executable or script file '{rel}' in archive."
            )));
        }
        if !is_allowed_package_rel_path(&rel) {
            return Err(security_reject(format!(
                "Unsupported file format '{rel}' (only .lua, .toml, .flf, .txt, and root hash.egotop are allowed)."
            )));
        }

        let declared_uncompressed = entry.size();
        let declared_compressed = entry.compressed_size();
        let file_cap = if rel == "manifest.toml" {
            limits.max_manifest_bytes
        } else {
            limits.max_file_bytes
        };
        if declared_uncompressed > file_cap {
            return Err(security_reject(format!(
                "File '{rel}' exceeds the maximum allowed size ({declared_uncompressed} bytes > {file_cap} bytes)."
            )));
        }
        if declared_uncompressed >= limits.compression_ratio_min_bytes {
            let denom = declared_compressed.max(1) as f64;
            let ratio = declared_uncompressed as f64 / denom;
            if ratio > limits.max_compression_ratio {
                return Err(security_reject(format!(
                    "Potential ZIP bomb detected in '{rel}' (compression ratio {ratio:.1}x exceeds limit {:.1}x).",
                    limits.max_compression_ratio
                )));
            }
        }

        let target_path = canonical_dest.join(&rel);
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create parent directory for '{rel}': {e}"))?;
            let canonical_parent = fs::canonicalize(parent)
                .map_err(|e| format!("Cannot canonicalize parent for '{rel}': {e}"))?;
            if !canonical_parent.starts_with(&canonical_dest) {
                return Err(security_reject(format!(
                    "Path traversal attempt detected: '{raw_name}' escapes target directory."
                )));
            }
        }

        let mut out_file = File::create(&target_path)
            .map_err(|e| format!("Failed creating extracted file '{rel}': {e}"))?;
        let mut buf = [0u8; 8192];
        let mut entry_written: u64 = 0;
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| security_reject(format!("Failed extracting '{rel}': {e}")))?;
            if n == 0 {
                break;
            }
            entry_written = entry_written.saturating_add(n as u64);
            if entry_written > file_cap {
                return Err(security_reject(format!(
                    "File '{rel}' exceeded maximum allowed size ({file_cap} bytes) during decompression."
                )));
            }
            total_uncompressed = total_uncompressed.saturating_add(n as u64);
            if total_uncompressed > limits.max_uncompressed_bytes {
                return Err(security_reject(format!(
                    "Archive uncompressed content exceeds the maximum allowed size ({} bytes).",
                    limits.max_uncompressed_bytes
                )));
            }
            if entry_written >= limits.compression_ratio_min_bytes {
                let denom = declared_compressed.max(1) as f64;
                let actual_ratio = entry_written as f64 / denom;
                if actual_ratio > limits.max_compression_ratio {
                    return Err(security_reject(format!(
                        "Potential ZIP bomb detected in '{rel}' during streaming decompression (ratio {actual_ratio:.1}x)."
                    )));
                }
            }
            out_file
                .write_all(&buf[..n])
                .map_err(|e| format!("Failed writing extracted file '{rel}': {e}"))?;
        }
        extracted_files.insert(rel);
    }

    if !extracted_files.contains("manifest.toml") {
        return Err(security_reject("Invalid manifest.toml: file is missing."));
    }
    if !extracted_files.contains("egotop.lua") {
        return Err(security_reject("Package is missing required egotop.lua."));
    }

    let manifest =
        PackageManifest::load_from_path_with_limits(&canonical_dest.join("manifest.toml"), limits)?;

    // Step 4: Verify `hash.egotop` strictly and compare against recomputed quarantine hash
    // before any static audit or Lua execution occurs.
    let expected_hash = read_and_parse_hash_file(&canonical_dest.join(HASH_FILE_NAME))?;
    let computed_hash =
        compute_package_hash_dir_with_deadline(&canonical_dest, started, limits.max_validation_ms)?;
    if computed_hash != expected_hash {
        return Err(hash_mismatch_error(&expected_hash, &computed_hash));
    }

    Ok((manifest, computed_hash))
}

/// Strips an optional top-level `<package-name>/` directory prefix from a ZIP entry path.
fn strip_package_root_prefix(path: &str) -> String {
    if path == "manifest.toml" || path == "egotop.lua" || path == HASH_FILE_NAME {
        return path.to_string();
    }
    let known_roots = [
        "themes/",
        "animations/",
        "effects/",
        "fonts/",
        "panels/",
        "layouts/",
    ];
    if known_roots.iter().any(|r| path.starts_with(r)) {
        return path.to_string();
    }
    if let Some((_, rest)) = path.split_once('/')
        && !rest.is_empty()
    {
        return rest.to_string();
    }
    path.to_string()
}

fn match_published_candidates(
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

pub fn is_official_dependency_available(dep: &str) -> bool {
    let trimmed = dep.trim();
    if find_builtin_source(trimmed).is_some() {
        return true;
    }
    if let Some(font_slug) = trimmed.strip_prefix("fonts.") {
        return available_fonts().iter().any(|f| {
            f.to_ascii_lowercase().replace([' ', '-'], "_") == font_slug.to_ascii_lowercase()
        });
    }
    false
}

pub(crate) fn copy_managed_package_tree(
    source_dir: &Path,
    staging_dir: &Path,
    limits: &PackageSecurityLimits,
) -> Result<(), String> {
    let mut seen_ci = BTreeSet::new();
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    copy_dir_recursive(
        source_dir,
        source_dir,
        staging_dir,
        1,
        limits,
        &mut seen_ci,
        &mut count,
        &mut total_bytes,
    )
}

#[allow(clippy::too_many_arguments)]
fn copy_dir_recursive(
    root: &Path,
    current: &Path,
    staging_root: &Path,
    depth: usize,
    limits: &PackageSecurityLimits,
    seen_ci: &mut BTreeSet<String>,
    count: &mut usize,
    total_bytes: &mut u64,
) -> Result<(), String> {
    if depth > limits.max_dir_depth {
        return Err(security_reject(format!(
            "Directory depth exceeds maximum allowed ({}).",
            limits.max_dir_depth
        )));
    }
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
            return Err(security_reject(format!(
                "Symbolic links are forbidden inside configuration packages: '{}'.",
                path.display()
            )));
        }
        if meta.is_dir() {
            copy_dir_recursive(
                root,
                &path,
                staging_root,
                depth + 1,
                limits,
                seen_ci,
                count,
                total_bytes,
            )?;
            continue;
        }
        if !meta.file_type().is_file() {
            return Err(security_reject(format!(
                "Special files are forbidden inside configuration packages: '{}'.",
                path.display()
            )));
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        validate_package_rel_path(&rel)?;
        if rel.len() > limits.max_path_len {
            return Err(security_reject(format!(
                "Path '{rel}' exceeds maximum allowed length ({}).",
                limits.max_path_len
            )));
        }
        if !is_allowed_package_rel_path(&rel) {
            return Err(security_reject(format!("Unsupported file format '{rel}'.")));
        }
        if !seen_ci.insert(rel.to_ascii_lowercase()) {
            return Err(security_reject(format!(
                "Case-insensitive filename collision detected: '{rel}'."
            )));
        }
        *count += 1;
        if *count > limits.max_file_count {
            return Err(security_reject(format!(
                "Package exceeds maximum allowed file count ({}).",
                limits.max_file_count
            )));
        }
        *total_bytes = total_bytes.saturating_add(meta.len());
        if *total_bytes > limits.max_uncompressed_bytes {
            return Err(security_reject(format!(
                "Package total size exceeds maximum allowed ({}).",
                limits.max_uncompressed_bytes
            )));
        }
        let dst = staging_root.join(&rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create parent directory for '{rel}': {e}"))?;
        }
        fs::copy(&path, &dst).map_err(|e| format!("Failed copying '{rel}': {e}"))?;
    }
    Ok(())
}

pub(crate) fn count_regular_files(root: &Path) -> usize {
    let mut total = 0usize;
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                total += count_regular_files(&p);
            } else if p.is_file() {
                total += 1;
            }
        }
    }
    total
}

/// Installs a configuration directly from a local package directory containing `manifest.toml`.
/// When `hash.egotop` is present at the root, it is verified strictly; when absent (such as
/// unbundled source trees in `packages/`), the baseline hash is computed directly from the
/// staged directory without requiring a generated `hash.egotop`.
pub fn install_from_directory(
    paths: &PackagePaths,
    source_dir: &Path,
) -> Result<InstallResolution, String> {
    install_from_directory_with_origin(paths, source_dir, None, false)
}

pub fn install_from_directory_with_origin(
    paths: &PackagePaths,
    source_dir: &Path,
    origin: Option<&PackageOrigin>,
    require_hash_file: bool,
) -> Result<InstallResolution, String> {
    let started = Instant::now();
    let manifest = PackageManifest::load_from_path(&source_dir.join("manifest.toml"))?;
    check_egotop_compatibility(&manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;

    fs::create_dir_all(&paths.packages_dir).map_err(|e| {
        format!(
            "Cannot create packages directory '{}': {e}",
            paths.packages_dir.display()
        )
    })?;

    let suffix = next_temp_suffix();
    let staging_dir = paths
        .packages_dir
        .join(format!(".install-dir-tmp-{suffix}"));

    let result = (|| -> Result<InstallResolution, String> {
        fs::create_dir_all(&staging_dir)
            .map_err(|e| format!("Cannot create staging dir '{}': {e}", staging_dir.display()))?;
        copy_managed_package_tree(source_dir, &staging_dir, &DEFAULT_SECURITY_LIMITS)?;

        let lua_path = staging_dir.join("egotop.lua");
        let lua_src =
            fs::read_to_string(&lua_path).map_err(|e| format!("Missing egotop.lua: {e}"))?;

        let package_hash = compute_package_hash_dir_with_deadline(
            &staging_dir,
            started,
            DEFAULT_SECURITY_LIMITS.max_validation_ms,
        )?;
        let hash_path = staging_dir.join(HASH_FILE_NAME);
        if hash_path.exists() || fs::symlink_metadata(&hash_path).is_ok() {
            let expected = read_and_parse_hash_file(&hash_path)?;
            if package_hash != expected {
                return Err(hash_mismatch_error(&expected, &package_hash));
            }
        } else if require_hash_file {
            return Err(hash_missing_error());
        }

        let dir_name = config_dir_name(&manifest.package.name, &package_hash);
        let final_dir = paths.packages_dir.join(&dir_name);
        if final_dir.is_dir() {
            let mut resolved_origin = load_origin_metadata(&final_dir);
            if resolved_origin.is_none()
                && let Some(orig) = origin
            {
                save_origin_metadata(&final_dir, orig)?;
                resolved_origin = Some(orig.clone());
                let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
                    .ok()
                    .and_then(|r| r.active_package);
                let registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, prev_active)?;
                registry.save(&paths.registry_path)?;
            }
            return Ok(InstallResolution::AlreadyInstalled(InstalledConfigRecord {
                name: manifest.package.name,
                version: manifest.package.version,
                authors: manifest.package.authors,
                description: manifest.package.description,
                license: manifest.package.license,
                package_hash,
                dir_name,
                origin: resolved_origin,
            }));
        }

        audit_package_directory_with_limits(&staging_dir, &DEFAULT_SECURITY_LIMITS)?
            .into_result()?;
        for dep in &manifest.dependencies.official {
            if !is_official_dependency_available(dep) {
                return Err(format!("Missing official dependency '{dep}'"));
            }
        }
        load_lua_config_str(&lua_src, "egotop.lua", Some(&staging_dir))
            .map_err(|e| format!("Package Lua validation failed: {e}"))?;

        let file_count = count_regular_files(&staging_dir);
        fs::rename(&staging_dir, &final_dir).map_err(|e| {
            format!(
                "Failed moving staged package to '{}': {e}",
                final_dir.display()
            )
        })?;

        let mut stored_origin = origin.cloned();
        if let Some(ref mut orig) = stored_origin {
            if orig.upstream_package_hash.is_none() {
                orig.upstream_package_hash = Some(package_hash.clone());
            }
            save_origin_metadata(&final_dir, orig)?;
        }

        let record = InstalledConfigRecord {
            name: manifest.package.name,
            version: manifest.package.version,
            authors: manifest.package.authors,
            description: manifest.package.description,
            license: manifest.package.license,
            package_hash,
            dir_name,
            origin: stored_origin,
        };
        let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
            .ok()
            .and_then(|r| r.active_package);
        let registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, prev_active)?;
        registry.save(&paths.registry_path)?;

        Ok(InstallResolution::Installed(InstallOutcome {
            file_count,
            record,
            install_dir: final_dir,
        }))
    })();

    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    result
}

/// Updates or reinstalls a configuration from a ZIP archive or package directory.
///
/// Refuses to overwrite local modifications (`EDITED`) unless `force == true`.
/// Validates the incoming package completely in quarantine before touching any installed directory.
pub fn update_installed_configuration(
    paths: &PackagePaths,
    source: &Path,
    force: bool,
) -> Result<InstallOutcome, String> {
    let started = Instant::now();
    let incoming_manifest = if source.is_dir() {
        PackageManifest::load_from_path(&source.join("manifest.toml"))?
    } else {
        inspect_zip_manifest(source)?
    };
    check_egotop_compatibility(
        &incoming_manifest.egotop.min_version,
        CURRENT_EGOTOP_VERSION,
    )?;

    let (installed, prev_active) = crate::packages::manager::list_installed_configs(paths)?;
    let existing_same = installed.iter().find(|r| {
        normalize_metadata(&r.name) == normalize_metadata(&incoming_manifest.package.name)
    });

    if let Some(rec) = existing_same {
        let existing_dir = paths.packages_dir.join(&rec.dir_name);
        if existing_dir.is_dir() {
            let edit_status = inspect_local_modifications(&existing_dir, Some(rec))?;
            if edit_status.is_edited && !force {
                return Err(format!(
                    "Refusing to overwrite locally modified configuration '{}' [EDITED]. Pass --force to overwrite local edits.",
                    rec.name
                ));
            }
        }
    }

    fs::create_dir_all(&paths.packages_dir)
        .map_err(|e| format!("Cannot create packages directory: {e}"))?;
    let suffix = next_temp_suffix();
    let staging_dir = paths.packages_dir.join(format!(".update-tmp-{suffix}"));

    let staged = (|| -> Result<(PackageManifest, String, PathBuf, usize), String> {
        let (verified, package_hash) = if source.is_dir() {
            fs::create_dir_all(&staging_dir)
                .map_err(|e| format!("Cannot create staging dir: {e}"))?;
            copy_managed_package_tree(source, &staging_dir, &DEFAULT_SECURITY_LIMITS)?;
            let m = PackageManifest::load_from_path(&staging_dir.join("manifest.toml"))?;
            let h = compute_package_hash_dir_with_deadline(
                &staging_dir,
                started,
                DEFAULT_SECURITY_LIMITS.max_validation_ms,
            )?;
            let hp = staging_dir.join(HASH_FILE_NAME);
            if hp.exists() || fs::symlink_metadata(&hp).is_ok() {
                let expected = read_and_parse_hash_file(&hp)?;
                if h != expected {
                    return Err(hash_mismatch_error(&expected, &h));
                }
            }
            (m, h)
        } else {
            extract_and_verify_zip_with_limits(source, &staging_dir, &DEFAULT_SECURITY_LIMITS)?
        };

        audit_package_directory_with_limits(&staging_dir, &DEFAULT_SECURITY_LIMITS)?
            .into_result()?;
        let lua_src = fs::read_to_string(staging_dir.join("egotop.lua"))
            .map_err(|e| format!("Missing egotop.lua: {e}"))?;
        load_lua_config_str(&lua_src, "egotop.lua", Some(&staging_dir))
            .map_err(|e| format!("Package Lua validation failed: {e}"))?;

        let final_dir = paths
            .packages_dir
            .join(verified.expected_dir_name(&package_hash));
        let file_count = count_regular_files(&staging_dir);
        Ok((verified, package_hash, final_dir, file_count))
    })();

    let (verified, package_hash, final_dir, file_count) = match staged {
        Ok(ok) => ok,
        Err(err) => {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err);
        }
    };

    let backup_dir = paths.packages_dir.join(format!(".update-bak-{suffix}"));
    let had_existing = final_dir.is_dir();
    if had_existing {
        fs::rename(&final_dir, &backup_dir)
            .map_err(|e| format!("Failed backing up existing installation: {e}"))?;
    }
    if let Err(err) = fs::rename(&staging_dir, &final_dir) {
        if had_existing {
            let _ = fs::rename(&backup_dir, &final_dir);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(format!("Failed installing updated configuration: {err}"));
    }
    if had_existing {
        let _ = fs::remove_dir_all(&backup_dir);
    }

    let record = InstalledConfigRecord {
        name: verified.package.name.clone(),
        version: verified.package.version.clone(),
        authors: verified.package.authors.clone(),
        description: verified.package.description.clone(),
        license: verified.package.license.clone(),
        package_hash: package_hash.clone(),
        dir_name: verified.expected_dir_name(&package_hash),
        origin: load_origin_metadata(&final_dir),
    };
    let registry = ConfigRegistry::rebuild_from_disk(&paths.packages_dir, prev_active)?;
    registry.save(&paths.registry_path)?;

    Ok(InstallOutcome {
        file_count,
        record,
        install_dir: final_dir,
    })
}
