use crate::lua::builtins::find_builtin_source;
use crate::lua::load_lua_config_str;
use crate::packages::discovery::discover_configuration_resources;
use crate::packages::identity::{
    compute_file_hashes, compute_identity_hash, compute_package_integrity_hash, config_dir_name,
    normalize_metadata, sha256_bytes,
};
use crate::packages::limits::{
    ALLOWED_PACKAGE_EXTENSIONS, DEFAULT_SECURITY_LIMITS, FORBIDDEN_EXECUTABLE_EXTENSIONS,
    NESTED_ARCHIVE_EXTENSIONS, PackageSecurityLimits, security_integrity_reject, security_reject,
};
use crate::packages::manager::{PackagePaths, inspect_local_modifications};
use crate::packages::manifest::{
    CURRENT_EGOTOP_VERSION, ConfigRegistry, DependenciesSection, IdentitySection,
    InstalledConfigRecord, IntegritySection, PackageManifest, UserPublisherManifest,
    check_egotop_compatibility,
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

fn next_temp_suffix() -> String {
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
    pub archive_path: PathBuf,
    pub file_count: usize,
    pub archive_size_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct PublishedPackageSummary {
    pub archive_path: PathBuf,
    pub manifest: PackageManifest,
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
        if let Ok(manifest) = inspect_zip_manifest(&path) {
            results.push(PublishedPackageSummary {
                archive_path: path,
                manifest,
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
            return PackageManifest::from_toml_bytes_with_limits(&bytes, limits);
        }
    }

    Err(security_reject(format!(
        "Invalid manifest.toml: archive '{}' does not contain manifest.toml.",
        zip_path.display()
    )))
}

/// Full 11-step publish workflow:
/// 1. Discover dependencies & local files.
/// 2. Collect required files.
/// 3. Validate metadata & manifest.
/// 4. Compute deterministic SHA-256 identity hash.
/// 5. Compute per-file SHA-256 checksums + package integrity hash.
/// 6. Generate final `manifest.toml` and verify no duplicate identity/content/version conflicts.
/// 7. Create temporary ZIP archive.
/// 8. Extract ZIP into a temporary verification directory.
/// 9. Re-verify every extracted file's SHA-256 hash.
/// 10. Re-validate identity hash and manifest from extracted files.
/// 11. Atomically publish `<name>-<version>.zip` into `publishes_dir`.
pub fn publish_configuration(
    paths: &PackagePaths,
    source_root: &Path,
    egotop_lua_path: &Path,
    publisher_meta: &UserPublisherManifest,
    progress: &mut dyn PublishProgress,
) -> Result<PublishOutcome, String> {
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
    // Ensure egotop.lua is valid before publishing.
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

    progress.on_step("Calculating identity hash");
    let identity_hash = compute_identity_hash(
        &pkg_section.name,
        &pkg_section.version,
        &pkg_section.author,
        &lua_raw,
    );

    progress.on_step("Generating SHA-256 checksums");
    let mut file_hashes = BTreeMap::new();
    for (rel, bytes) in &file_contents {
        file_hashes.insert(rel.clone(), sha256_bytes(bytes));
    }
    let integrity_hash = compute_package_integrity_hash(&file_hashes);

    let manifest = PackageManifest {
        package: pkg_section.clone(),
        egotop: egotop_section,
        identity: IdentitySection {
            algorithm: "sha256".to_string(),
            hash: identity_hash.clone(),
        },
        integrity: IntegritySection {
            algorithm: "sha256".to_string(),
            hash: integrity_hash.clone(),
            files: file_hashes,
        },
        dependencies: DependenciesSection {
            official: discovered.official_dependencies,
        },
    };
    let manifest_toml = manifest.to_toml_string()?;

    fs::create_dir_all(&paths.publishes_dir).map_err(|e| {
        format!(
            "Cannot create publishes directory '{}': {e}",
            paths.publishes_dir.display()
        )
    })?;

    // Check publication rules against all existing published archives.
    let existing = list_published_archives(&paths.publishes_dir)?;
    let norm_name = normalize_metadata(&manifest.package.name);
    let norm_author = normalize_metadata(&manifest.package.author);
    let norm_ver = normalize_metadata(&manifest.package.version);

    for prev in &existing {
        if prev.manifest.identity.hash == manifest.identity.hash {
            return Err(format!(
                "Duplicate package identity: '{}' ({}) is already published at '{}'",
                manifest.package.name,
                manifest.identity.hash,
                prev.archive_path.display()
            ));
        }
        if prev.manifest.integrity.hash == manifest.integrity.hash
            && normalize_metadata(&prev.manifest.package.name) == norm_name
            && normalize_metadata(&prev.manifest.package.author) == norm_author
        {
            return Err(format!(
                "Identical package content is already published as {}@{} ('{}')",
                prev.manifest.package.name,
                prev.manifest.package.version,
                prev.archive_path.display()
            ));
        }
        if normalize_metadata(&prev.manifest.package.name) == norm_name
            && normalize_metadata(&prev.manifest.package.author) == norm_author
            && normalize_metadata(&prev.manifest.package.version) == norm_ver
        {
            return Err(format!(
                "Version {} for '{}' by '{}' is already published; bump the version before publishing",
                manifest.package.version, manifest.package.name, manifest.package.author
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
        let extracted_manifest = extract_and_verify_zip(&tmp_zip_path, &verify_dir)?;
        if extracted_manifest.identity.hash != manifest.identity.hash
            || extracted_manifest.integrity.hash != manifest.integrity.hash
        {
            return Err("Post-packaging integrity verification failed: hash mismatch".into());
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
        file_count: file_contents.len() + 1, // + manifest.toml
        manifest,
        archive_path: final_archive_path,
        archive_size_bytes,
    })
}

/// Full 11-step atomic install workflow from local publishes directory (`~/.config/egotop-publishes/`).
/// Accepts:
/// - Package name (`matrix`)
/// - Name and version (`matrix@1.0.0` or `matrix-1.0.0`)
/// - Full or prefix SHA-256 identity hash
/// - Direct path to a `.zip` file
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

pub fn install_from_zip_path(
    paths: &PackagePaths,
    zip_path: &Path,
) -> Result<InstallResolution, String> {
    // Steps 2 & 3: Validate ZIP & inspect manifest before extracting.
    let pre_manifest = inspect_zip_manifest(zip_path)?;
    check_egotop_compatibility(&pre_manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;

    fs::create_dir_all(&paths.configs_dir).map_err(|e| {
        format!(
            "Cannot create configs directory '{}': {e}",
            paths.configs_dir.display()
        )
    })?;

    let dir_name = config_dir_name(&pre_manifest.package.name, &pre_manifest.identity.hash);
    let final_dir = paths.configs_dir.join(&dir_name);

    // If identical identity is already installed, inform cleanly without overwriting.
    if final_dir.is_dir() {
        let existing_manifest = PackageManifest::load_from_path(&final_dir.join("manifest.toml"))
            .unwrap_or_else(|_| pre_manifest.clone());
        return Ok(InstallResolution::AlreadyInstalled(InstalledConfigRecord {
            name: existing_manifest.package.name,
            version: existing_manifest.package.version,
            author: existing_manifest.package.author,
            description: existing_manifest.package.description,
            license: existing_manifest.package.license,
            identity_hash: existing_manifest.identity.hash,
            integrity_hash: existing_manifest.integrity.hash,
            dir_name,
            installed_files: existing_manifest.integrity.files,
        }));
    }

    // Steps 5..10: Extract into temporary staging directory inside configs_dir (same filesystem
    // for atomic rename), verify all hashes, reject unexpected files, validate dependencies & Lua.
    let suffix = next_temp_suffix();
    let staging_dir = paths.configs_dir.join(format!(".install-tmp-{suffix}"));

    let install_result = (|| -> Result<InstallOutcome, String> {
        let verified_manifest = extract_and_verify_zip(zip_path, &staging_dir)?;
        check_egotop_compatibility(
            &verified_manifest.egotop.min_version,
            CURRENT_EGOTOP_VERSION,
        )?;

        // Validate declared official dependencies exist in this Egotop build.
        for dep in &verified_manifest.dependencies.official {
            if !is_official_dependency_available(dep) {
                return Err(format!(
                    "Missing official Egotop dependency '{dep}' required by {}@{}",
                    verified_manifest.package.name, verified_manifest.package.version
                ));
            }
        }

        // Security audit: block shell execution, network/SSH, credentials, sandbox escapes, and binaries.
        audit_package_directory_with_limits(&staging_dir, &DEFAULT_SECURITY_LIMITS)?
            .into_result()?;

        // Validate Lua configuration loads cleanly within the isolated staging directory.
        let lua_path = staging_dir.join("egotop.lua");
        let lua_src = fs::read_to_string(&lua_path)
            .map_err(|e| format!("Extracted package missing egotop.lua: {e}"))?;
        verified_manifest.verify_identity_against_lua(&lua_src)?;
        load_lua_config_str(&lua_src, "egotop.lua", Some(&staging_dir))
            .map_err(|e| format!("Package Lua validation failed: {e}"))?;

        let expected_dir = verified_manifest.expected_dir_name();
        if expected_dir != dir_name {
            return Err(format!(
                "Directory identity mismatch: expected '{expected_dir}', got '{dir_name}'"
            ));
        }

        // Step 11: Atomic move into final destination.
        fs::rename(&staging_dir, &final_dir).map_err(|e| {
            format!(
                "Failed to move staged configuration into '{}': {e}",
                final_dir.display()
            )
        })?;

        let record = InstalledConfigRecord {
            name: verified_manifest.package.name.clone(),
            version: verified_manifest.package.version.clone(),
            author: verified_manifest.package.author.clone(),
            description: verified_manifest.package.description.clone(),
            license: verified_manifest.package.license.clone(),
            identity_hash: verified_manifest.identity.hash.clone(),
            integrity_hash: verified_manifest.integrity.hash.clone(),
            dir_name: expected_dir,
            installed_files: verified_manifest.integrity.files.clone(),
        };

        // Rebuild & persist authoritative registry.toml.
        let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
            .ok()
            .and_then(|r| r.active_identity);
        let registry = ConfigRegistry::rebuild_from_disk(&paths.configs_dir, prev_active)?;
        registry.save(&paths.registry_path)?;

        Ok(InstallOutcome {
            file_count: verified_manifest.integrity.files.len() + 1,
            record,
            install_dir: final_dir.clone(),
        })
    })();

    if install_result.is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
    }

    Ok(InstallResolution::Installed(install_result?))
}

/// Extracts a ZIP archive into `dest_dir` with full ZIP Slip protection, then verifies:
/// - `manifest.toml` is present and valid.
/// - Every file listed in `[integrity.files]` is present and matches its SHA-256 digest.
/// - No unexpected files exist outside `[integrity.files]` + `manifest.toml`.
/// - Aggregate `[integrity].hash` matches `compute_package_integrity_hash`.
/// - `[identity].hash` matches canonical SHA-256 of `(name, version, author, egotop.lua)`.
pub fn extract_and_verify_zip(zip_path: &Path, dest_dir: &Path) -> Result<PackageManifest, String> {
    extract_and_verify_zip_with_limits(zip_path, dest_dir, &DEFAULT_SECURITY_LIMITS)
}

/// Extracts a ZIP archive into a quarantine/staging `dest_dir` under strict streaming limits:
/// - Rejects oversized archives, ZIP bombs (compression ratio & streaming uncompressed cap),
///   excessive file counts, directory depth, path length, and validation timeouts.
/// - Rejects ZIP Slip / path traversal, absolute paths, symlinks, special files, duplicate paths,
///   case-insensitive OS collisions, nested archives, and forbidden executable extensions.
/// - Verifies `manifest.toml`, file completeness, absence of unexpected files, per-file SHA-256,
///   aggregate package integrity hash, and deterministic identity hash WITHOUT executing Lua.
pub fn extract_and_verify_zip_with_limits(
    zip_path: &Path,
    dest_dir: &Path,
    limits: &PackageSecurityLimits,
) -> Result<PackageManifest, String> {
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

        // Reject Unix symlinks (S_IFLNK = 0o120000) and special files (FIFO/char/block/socket)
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

        // Reject ZIP Slip / traversal using both our validator and zip's enclosed_name().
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

        // Reject exact duplicates and case-insensitive cross-OS collisions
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

        // Validate extension BEFORE extracting any bytes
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
        if !ALLOWED_PACKAGE_EXTENSIONS.contains(&ext.as_str()) {
            return Err(security_reject(format!(
                "Unsupported file format '{rel}' (only .lua, .toml, .flf, and .txt are allowed)."
            )));
        }

        // ZIP bomb pre-check on declared header metadata (compression ratio & per-file cap)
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

        // Controlled streaming decompression: never read an unbounded entry into memory.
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

    // Check for unexpected files (every extracted file besides manifest.toml must be in integrity.files).
    for rel in &extracted_files {
        if rel == "manifest.toml" {
            continue;
        }
        if !manifest.integrity.files.contains_key(rel) {
            return Err(security_reject(format!(
                "Unexpected unlisted file '{rel}' found in package archive."
            )));
        }
    }

    // Check every expected file is present and matches its SHA-256 hash.
    let expected_paths: Vec<String> = manifest.integrity.files.keys().cloned().collect();
    for rel in &expected_paths {
        if !extracted_files.contains(rel) {
            return Err(security_reject(format!(
                "Invalid manifest.toml: declared file '{rel}' is missing from archive."
            )));
        }
    }
    let actual_hashes = compute_file_hashes(&canonical_dest, &expected_paths)?;
    for (rel, expected_hash) in &manifest.integrity.files {
        let actual = actual_hashes
            .get(rel)
            .ok_or_else(|| security_reject(format!("Missing expected package file '{rel}'.")))?;
        if actual != expected_hash {
            return Err(security_integrity_reject(format!(
                "The downloaded package does not match its published SHA-256 for '{rel}' (expected {expected_hash}, got {actual})."
            )));
        }
    }

    let computed_integrity = compute_package_integrity_hash(&actual_hashes);
    if !manifest.integrity.hash.is_empty() && computed_integrity != manifest.integrity.hash {
        return Err(security_integrity_reject(format!(
            "The downloaded package does not match its published SHA-256 (expected {}, got {computed_integrity}).",
            manifest.integrity.hash
        )));
    }

    // Verify deterministic identity hash against extracted egotop.lua.
    let lua_src = fs::read_to_string(canonical_dest.join("egotop.lua"))
        .map_err(|e| format!("Cannot read extracted egotop.lua: {e}"))?;
    manifest
        .verify_identity_against_lua(&lua_src)
        .map_err(security_integrity_reject)?;

    Ok(manifest)
}

/// Strips an optional top-level `<package-name>/` directory prefix from a ZIP entry path.
fn strip_package_root_prefix(path: &str) -> String {
    if path == "manifest.toml" || path == "egotop.lua" {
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

    // 1. Exact or prefix match on identity hash.
    let hash_matches: Vec<_> = candidates
        .iter()
        .filter(|c| c.manifest.identity.hash.starts_with(&q) && q.len() >= 6)
        .cloned()
        .collect();
    if !hash_matches.is_empty() {
        return hash_matches;
    }

    // 2. Match `name@version`.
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

    // 3. Exact match on package name or `<name>-<version>`.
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

/// Installs a configuration directly from a local package directory containing `manifest.toml`,
/// running the same SHA-256 identity, integrity, security audit, and atomic installation pipeline.
pub fn install_from_directory(
    paths: &PackagePaths,
    source_dir: &Path,
) -> Result<InstallResolution, String> {
    let manifest = PackageManifest::load_from_path(&source_dir.join("manifest.toml"))?;
    check_egotop_compatibility(&manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;
    audit_package_directory_with_limits(source_dir, &DEFAULT_SECURITY_LIMITS)?.into_result()?;

    fs::create_dir_all(&paths.configs_dir).map_err(|e| {
        format!(
            "Cannot create configs directory '{}': {e}",
            paths.configs_dir.display()
        )
    })?;

    let dir_name = config_dir_name(&manifest.package.name, &manifest.identity.hash);
    let final_dir = paths.configs_dir.join(&dir_name);
    if final_dir.is_dir() {
        return Ok(InstallResolution::AlreadyInstalled(InstalledConfigRecord {
            name: manifest.package.name,
            version: manifest.package.version,
            author: manifest.package.author,
            description: manifest.package.description,
            license: manifest.package.license,
            identity_hash: manifest.identity.hash,
            integrity_hash: manifest.integrity.hash,
            dir_name,
            installed_files: manifest.integrity.files,
        }));
    }

    let suffix = next_temp_suffix();
    let staging_dir = paths.configs_dir.join(format!(".install-dir-tmp-{suffix}"));

    let result = (|| -> Result<InstallOutcome, String> {
        fs::create_dir_all(&staging_dir)
            .map_err(|e| format!("Cannot create staging dir '{}': {e}", staging_dir.display()))?;

        // Copy manifest.toml + every integrity-listed file preserving hierarchy
        fs::copy(
            source_dir.join("manifest.toml"),
            staging_dir.join("manifest.toml"),
        )
        .map_err(|e| format!("Failed copying manifest.toml: {e}"))?;

        let expected_paths: Vec<String> = manifest.integrity.files.keys().cloned().collect();
        for rel in &expected_paths {
            let clean = validate_archive_rel_path(rel)?;
            let src = source_dir.join(&clean);
            let dst = staging_dir.join(&clean);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Cannot create parent for '{clean}': {e}"))?;
            }
            fs::copy(&src, &dst)
                .map_err(|e| format!("Missing or unreadable file '{clean}': {e}"))?;
        }

        // Verify hashes, identity, security audit, dependencies, and Lua loading in staging
        let actual_hashes = compute_file_hashes(&staging_dir, &expected_paths)?;
        for (rel, expected_hash) in &manifest.integrity.files {
            if actual_hashes.get(rel) != Some(expected_hash) {
                return Err(format!("SHA-256 integrity mismatch for '{rel}'"));
            }
        }
        let agg = compute_package_integrity_hash(&actual_hashes);
        if !manifest.integrity.hash.is_empty() && agg != manifest.integrity.hash {
            return Err("Package integrity hash mismatch".into());
        }
        let lua_src = fs::read_to_string(staging_dir.join("egotop.lua"))
            .map_err(|e| format!("Missing egotop.lua: {e}"))?;
        manifest.verify_identity_against_lua(&lua_src)?;
        audit_package_directory_with_limits(&staging_dir, &DEFAULT_SECURITY_LIMITS)?
            .into_result()?;
        for dep in &manifest.dependencies.official {
            if !is_official_dependency_available(dep) {
                return Err(format!("Missing official dependency '{dep}'"));
            }
        }
        load_lua_config_str(&lua_src, "egotop.lua", Some(&staging_dir))
            .map_err(|e| format!("Package Lua validation failed: {e}"))?;

        fs::rename(&staging_dir, &final_dir).map_err(|e| {
            format!(
                "Failed moving staged package to '{}': {e}",
                final_dir.display()
            )
        })?;

        let record = InstalledConfigRecord {
            name: manifest.package.name.clone(),
            version: manifest.package.version.clone(),
            author: manifest.package.author.clone(),
            description: manifest.package.description.clone(),
            license: manifest.package.license.clone(),
            identity_hash: manifest.identity.hash.clone(),
            integrity_hash: manifest.integrity.hash.clone(),
            dir_name,
            installed_files: manifest.integrity.files.clone(),
        };
        let prev_active = ConfigRegistry::load_or_default(&paths.registry_path)
            .ok()
            .and_then(|r| r.active_identity);
        let registry = ConfigRegistry::rebuild_from_disk(&paths.configs_dir, prev_active)?;
        registry.save(&paths.registry_path)?;

        Ok(InstallOutcome {
            file_count: manifest.integrity.files.len() + 1,
            record,
            install_dir: final_dir.clone(),
        })
    })();

    if result.is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    Ok(InstallResolution::Installed(result?))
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
        r.identity_hash == incoming_manifest.identity.hash
            || normalize_metadata(&r.name) == normalize_metadata(&incoming_manifest.package.name)
    });

    if let Some(rec) = existing_same {
        let existing_dir = paths.configs_dir.join(&rec.dir_name);
        if existing_dir.is_dir() {
            let edit_status = inspect_local_modifications(&existing_dir, Some(rec))?;
            if edit_status.is_edited && !force {
                return Err(format!(
                    "Refusing to overwrite locally modified configuration '{}' [EDITED] ({} modified, {} added, {} removed). Pass --force to overwrite local edits.",
                    rec.name,
                    edit_status.modified_files.len(),
                    edit_status.added_files.len(),
                    edit_status.removed_files.len()
                ));
            }
        }
    }

    // Stage and validate the incoming package completely in quarantine first.
    fs::create_dir_all(&paths.configs_dir)
        .map_err(|e| format!("Cannot create configs directory: {e}"))?;
    let suffix = next_temp_suffix();
    let staging_dir = paths.configs_dir.join(format!(".update-tmp-{suffix}"));

    let staged = (|| -> Result<(PackageManifest, PathBuf), String> {
        let verified = if source.is_dir() {
            fs::create_dir_all(&staging_dir)
                .map_err(|e| format!("Cannot create staging dir: {e}"))?;
            let m = PackageManifest::load_from_path(&source.join("manifest.toml"))?;
            fs::copy(
                source.join("manifest.toml"),
                staging_dir.join("manifest.toml"),
            )
            .map_err(|e| format!("Failed copying manifest.toml: {e}"))?;
            for rel in m.integrity.files.keys() {
                let clean = validate_archive_rel_path(rel)?;
                let dst = staging_dir.join(&clean);
                if let Some(parent) = dst.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|e| format!("Cannot create parent dir: {e}"))?;
                }
                fs::copy(source.join(&clean), &dst)
                    .map_err(|e| format!("Failed copying '{clean}': {e}"))?;
            }
            let expected: Vec<String> = m.integrity.files.keys().cloned().collect();
            let actual = compute_file_hashes(&staging_dir, &expected)?;
            for (rel, exp) in &m.integrity.files {
                if actual.get(rel) != Some(exp) {
                    return Err(security_integrity_reject(format!(
                        "The package does not match its published SHA-256 for '{rel}'."
                    )));
                }
            }
            let lua_src = fs::read_to_string(staging_dir.join("egotop.lua"))
                .map_err(|e| format!("Missing egotop.lua: {e}"))?;
            m.verify_identity_against_lua(&lua_src)
                .map_err(security_integrity_reject)?;
            m
        } else {
            extract_and_verify_zip_with_limits(source, &staging_dir, &DEFAULT_SECURITY_LIMITS)?
        };

        audit_package_directory_with_limits(&staging_dir, &DEFAULT_SECURITY_LIMITS)?
            .into_result()?;
        let lua_src = fs::read_to_string(staging_dir.join("egotop.lua"))
            .map_err(|e| format!("Missing egotop.lua: {e}"))?;
        load_lua_config_str(&lua_src, "egotop.lua", Some(&staging_dir))
            .map_err(|e| format!("Package Lua validation failed: {e}"))?;

        let final_dir = paths.configs_dir.join(verified.expected_dir_name());
        Ok((verified, final_dir))
    })();

    let (verified, final_dir) = match staged {
        Ok(ok) => ok,
        Err(err) => {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err);
        }
    };

    // Atomic swap with backup rollback if final directory already exists.
    let backup_dir = paths.configs_dir.join(format!(".update-bak-{suffix}"));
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
        author: verified.package.author.clone(),
        description: verified.package.description.clone(),
        license: verified.package.license.clone(),
        identity_hash: verified.identity.hash.clone(),
        integrity_hash: verified.integrity.hash.clone(),
        dir_name: verified.expected_dir_name(),
        installed_files: verified.integrity.files.clone(),
    };
    let registry = ConfigRegistry::rebuild_from_disk(&paths.configs_dir, prev_active)?;
    registry.save(&paths.registry_path)?;

    Ok(InstallOutcome {
        file_count: verified.integrity.files.len() + 1,
        record,
        install_dir: final_dir,
    })
}
