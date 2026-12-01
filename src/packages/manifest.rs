use crate::packages::identity::{compute_identity_hash, config_dir_name, normalize_metadata};
use crate::packages::limits::{DEFAULT_SECURITY_LIMITS, PackageSecurityLimits, security_reject};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, Write};
use std::path::Path;

pub const CURRENT_EGOTOP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageSection {
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub license: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EgotopSection {
    pub min_version: String,
}

impl Default for EgotopSection {
    fn default() -> Self {
        Self {
            min_version: CURRENT_EGOTOP_VERSION.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IdentitySection {
    pub algorithm: String,
    pub hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct IntegritySection {
    pub algorithm: String,
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct DependenciesSection {
    #[serde(default)]
    pub official: Vec<String>,
}

/// Individual package `manifest.toml` stored inside every published and installed configuration.
///
/// Strictly metadata-only: runtime configuration remains 100% Lua (`egotop.lua`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageManifest {
    pub package: PackageSection,
    pub egotop: EgotopSection,
    pub identity: IdentitySection,
    pub integrity: IntegritySection,
    #[serde(default)]
    pub dependencies: DependenciesSection,
}

impl PackageManifest {
    pub fn from_toml_bytes(bytes: &[u8]) -> Result<Self, String> {
        Self::from_toml_bytes_with_limits(bytes, &DEFAULT_SECURITY_LIMITS)
    }

    pub fn from_toml_bytes_with_limits(
        bytes: &[u8],
        limits: &PackageSecurityLimits,
    ) -> Result<Self, String> {
        if bytes.len() as u64 > limits.max_manifest_bytes {
            return Err(security_reject(format!(
                "Invalid manifest.toml: size {} bytes exceeds maximum allowed {} bytes.",
                bytes.len(),
                limits.max_manifest_bytes
            )));
        }
        if bytes.contains(&0) {
            return Err(security_reject(
                "Invalid manifest.toml: contains NUL bytes or binary data.",
            ));
        }
        let raw = std::str::from_utf8(bytes).map_err(|_| {
            security_reject("Invalid manifest.toml: file must be valid UTF-8 text.")
        })?;
        Self::from_toml_str_with_limits(raw, limits)
    }

    pub fn from_toml_str(raw: &str) -> Result<Self, String> {
        Self::from_toml_str_with_limits(raw, &DEFAULT_SECURITY_LIMITS)
    }

    pub fn from_toml_str_with_limits(
        raw: &str,
        limits: &PackageSecurityLimits,
    ) -> Result<Self, String> {
        if raw.len() as u64 > limits.max_manifest_bytes {
            return Err(security_reject(format!(
                "Invalid manifest.toml: size {} bytes exceeds maximum allowed {} bytes.",
                raw.len(),
                limits.max_manifest_bytes
            )));
        }
        let parsed: Self = toml::from_str(raw)
            .map_err(|e| security_reject(format!("Invalid manifest.toml: {e}")))?;
        parsed.validate_with_limits(limits)?;
        Ok(parsed)
    }

    pub fn to_toml_string(&self) -> Result<String, String> {
        self.validate()?;
        toml::to_string_pretty(self).map_err(|e| format!("Failed to serialize manifest.toml: {e}"))
    }

    pub fn load_from_path(path: &Path) -> Result<Self, String> {
        Self::load_from_path_with_limits(path, &DEFAULT_SECURITY_LIMITS)
    }

    pub fn load_from_path_with_limits(
        path: &Path,
        limits: &PackageSecurityLimits,
    ) -> Result<Self, String> {
        let meta = fs::symlink_metadata(path).map_err(|e| {
            security_reject(format!(
                "Invalid manifest.toml: cannot read '{}': {e}",
                path.display()
            ))
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(security_reject(
                "Invalid manifest.toml: manifest must be a regular file, not a symlink or special file.",
            ));
        }
        if meta.len() > limits.max_manifest_bytes {
            return Err(security_reject(format!(
                "Invalid manifest.toml: size {} bytes exceeds maximum allowed {} bytes.",
                meta.len(),
                limits.max_manifest_bytes
            )));
        }
        let bytes = fs::read(path).map_err(|e| {
            security_reject(format!(
                "Invalid manifest.toml: cannot read '{}': {e}",
                path.display()
            ))
        })?;
        Self::from_toml_bytes_with_limits(&bytes, limits)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_with_limits(&DEFAULT_SECURITY_LIMITS)
    }

    pub fn validate_with_limits(&self, limits: &PackageSecurityLimits) -> Result<(), String> {
        validate_package_name(&self.package.name)
            .map_err(|e| security_reject(format!("Invalid manifest.toml: {e}")))?;
        validate_semver(&self.package.version)
            .map_err(|e| security_reject(format!("Invalid manifest.toml: {e}")))?;
        if self.package.author.trim().is_empty() || self.package.author.len() > 128 {
            return Err(security_reject(
                "Invalid manifest.toml: [package].author must be 1..=128 non-empty characters.",
            ));
        }
        if self.package.description.trim().is_empty() || self.package.description.len() > 512 {
            return Err(security_reject(
                "Invalid manifest.toml: [package].description must be 1..=512 non-empty characters.",
            ));
        }
        if self.package.license.trim().is_empty() || self.package.license.len() > 64 {
            return Err(security_reject(
                "Invalid manifest.toml: [package].license must be 1..=64 non-empty characters.",
            ));
        }
        validate_semver(&self.egotop.min_version)
            .map_err(|e| security_reject(format!("Invalid manifest.toml: {e}")))?;
        if !self.identity.algorithm.eq_ignore_ascii_case("sha256") {
            return Err(security_reject(format!(
                "Invalid manifest.toml: unsupported [identity].algorithm '{}' (expected 'sha256').",
                self.identity.algorithm
            )));
        }
        if !is_valid_sha256_hex(&self.identity.hash) {
            return Err(security_reject(format!(
                "Invalid manifest.toml: invalid [identity].hash '{}' (expected 64 lowercase hex characters).",
                self.identity.hash
            )));
        }
        if !self.integrity.algorithm.eq_ignore_ascii_case("sha256") {
            return Err(security_reject(format!(
                "Invalid manifest.toml: unsupported [integrity].algorithm '{}' (expected 'sha256').",
                self.integrity.algorithm
            )));
        }
        if !self.integrity.hash.is_empty() && !is_valid_sha256_hex(&self.integrity.hash) {
            return Err(security_reject(format!(
                "Invalid manifest.toml: invalid [integrity].hash '{}' (expected 64 lowercase hex characters).",
                self.integrity.hash
            )));
        }
        if self.integrity.files.len() > limits.max_file_count {
            return Err(security_reject(format!(
                "Invalid manifest.toml: declares {} files, exceeding limit of {}.",
                self.integrity.files.len(),
                limits.max_file_count
            )));
        }

        let mut seen_ci = BTreeSet::new();
        for (rel, digest) in &self.integrity.files {
            if rel.trim().is_empty()
                || rel.len() > limits.max_path_len
                || rel.contains("..")
                || rel.starts_with('/')
                || rel.contains('\\')
                || rel.chars().any(|c| c.is_control())
            {
                return Err(security_reject(format!(
                    "Invalid manifest.toml: unsafe file path '{rel}' in [integrity.files]."
                )));
            }
            let depth = rel.split('/').count();
            if depth > limits.max_dir_depth {
                return Err(security_reject(format!(
                    "Invalid manifest.toml: path '{rel}' exceeds maximum directory depth {}.",
                    limits.max_dir_depth
                )));
            }
            let lower = rel.to_ascii_lowercase();
            if !seen_ci.insert(lower) {
                return Err(security_reject(format!(
                    "Invalid manifest.toml: case-insensitive duplicate file entry '{rel}'."
                )));
            }
            if !is_valid_sha256_hex(digest) {
                return Err(security_reject(format!(
                    "Invalid manifest.toml: invalid SHA-256 digest for '{rel}' in [integrity.files]."
                )));
            }
        }
        Ok(())
    }

    pub fn expected_dir_name(&self) -> String {
        config_dir_name(&self.package.name, &self.identity.hash)
    }

    pub fn verify_identity_against_lua(&self, egotop_lua_content: &str) -> Result<(), String> {
        let computed = compute_identity_hash(
            &self.package.name,
            &self.package.version,
            &self.package.author,
            egotop_lua_content,
        );
        if computed != self.identity.hash {
            return Err(format!(
                "Identity hash mismatch: manifest declares '{}' but computed '{}'",
                self.identity.hash, computed
            ));
        }
        Ok(())
    }
}

/// Global user publisher metadata stored at `~/.config/egotop/manifest.toml`.
/// Stores reusable publishing defaults without overriding per-package manifests.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct UserPublisherManifest {
    pub package: UserPublisherPackage,
    pub egotop: UserPublisherEgotop,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct UserPublisherPackage {
    pub name: Option<String>,
    pub version: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub license: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct UserPublisherEgotop {
    pub min_version: Option<String>,
}

impl UserPublisherManifest {
    pub fn load_or_default(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read user manifest '{}': {e}", path.display()))?;
        toml::from_str(&raw).map_err(|e| format!("Invalid user manifest '{}': {e}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create '{}': {e}", parent.display()))?;
        }
        let serialized = toml::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize user manifest: {e}"))?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, serialized)
            .map_err(|e| format!("Failed to write '{}': {e}", tmp.display()))?;
        fs::rename(&tmp, path)
            .map_err(|e| format!("Failed to commit '{}': {e}", path.display()))?;
        Ok(())
    }

    pub fn missing_fields(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if self
            .package
            .name
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            missing.push("name");
        }
        if self
            .package
            .author
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            missing.push("author");
        }
        if self
            .package
            .version
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            missing.push("version");
        }
        if self
            .package
            .description
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            missing.push("description");
        }
        if self
            .package
            .license
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            missing.push("license");
        }
        missing
    }

    /// Prompts ONLY for missing metadata fields using the provided reader/writer,
    /// preserving any already-populated fields.
    pub fn complete_missing_interactively<R: BufRead, W: Write>(
        &mut self,
        reader: &mut R,
        writer: &mut W,
    ) -> Result<bool, String> {
        let missing = self.missing_fields();
        if missing.is_empty() {
            return Ok(false);
        }

        let _ = writeln!(writer, "\n  Missing publishing metadata in manifest.toml:");
        for field in missing {
            let (prompt, default_val) = match field {
                "name" => ("  Package name", None),
                "author" => ("  Author", None),
                "version" => ("  Version [1.0.0]", Some("1.0.0")),
                "description" => ("  Description", None),
                "license" => ("  License [MIT]", Some("MIT")),
                _ => continue,
            };
            let _ = write!(writer, "{prompt}: ");
            let _ = writer.flush();
            let mut line = String::new();
            reader
                .read_line(&mut line)
                .map_err(|e| format!("Failed reading interactive input for '{field}': {e}"))?;
            let val = line.trim();
            let final_val = if val.is_empty() {
                default_val.unwrap_or("").to_string()
            } else {
                val.to_string()
            };
            if final_val.is_empty() {
                return Err(format!(
                    "Field '{field}' is required to publish a configuration"
                ));
            }
            match field {
                "name" => {
                    validate_package_name(&final_val)?;
                    self.package.name = Some(final_val);
                }
                "author" => self.package.author = Some(final_val),
                "version" => {
                    validate_semver(&final_val)?;
                    self.package.version = Some(final_val);
                }
                "description" => self.package.description = Some(final_val),
                "license" => self.package.license = Some(final_val),
                _ => {}
            }
        }
        if self
            .egotop
            .min_version
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
        {
            self.egotop.min_version = Some(CURRENT_EGOTOP_VERSION.to_string());
        }
        Ok(true)
    }

    pub fn into_package_sections(&self) -> Result<(PackageSection, EgotopSection), String> {
        let name = self
            .package
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Missing [package].name in manifest.toml".to_string())?
            .to_string();
        let version = self
            .package
            .version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Missing [package].version in manifest.toml".to_string())?
            .to_string();
        let author = self
            .package
            .author
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Missing [package].author in manifest.toml".to_string())?
            .to_string();
        let description = self
            .package
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Missing [package].description in manifest.toml".to_string())?
            .to_string();
        let license = self
            .package
            .license
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Missing [package].license in manifest.toml".to_string())?
            .to_string();
        let min_version = self
            .egotop
            .min_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(CURRENT_EGOTOP_VERSION)
            .to_string();

        validate_package_name(&name)?;
        validate_semver(&version)?;
        validate_semver(&min_version)?;

        Ok((
            PackageSection {
                name,
                version,
                author,
                description,
                license,
            },
            EgotopSection { min_version },
        ))
    }
}

/// Record for a single installed configuration stored in `registry.toml`.
///
/// Clearly separates:
/// - `identity_hash`: deterministic published identity hash (never mutated by local edits).
/// - `integrity_hash`: original published / installed aggregate integrity hash.
/// - `installed_files`: original baseline per-file SHA-256 map captured at install time
///   so local edits are reliably detected as `EDITED` without mutating the baseline.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstalledConfigRecord {
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub license: String,
    pub identity_hash: String,
    pub integrity_hash: String,
    pub dir_name: String,
    #[serde(default)]
    pub installed_files: BTreeMap<String, String>,
}

/// Authoritative TOML registry of installed configurations (`~/.config/egotop/registry.toml`).
/// Can always be reconstructed from the individual `manifest.toml` files under `configs/`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ConfigRegistry {
    /// Identity hash of the active external configuration, or `None` when the original config is active.
    pub active_identity: Option<String>,
    #[serde(default)]
    pub configs: Vec<InstalledConfigRecord>,
}

impl ConfigRegistry {
    pub fn load_or_default(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read registry '{}': {e}", path.display()))?;
        toml::from_str(&raw).map_err(|e| format!("Invalid registry TOML '{}': {e}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create '{}': {e}", parent.display()))?;
        }
        let serialized = toml::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize registry.toml: {e}"))?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, serialized)
            .map_err(|e| format!("Failed to write '{}': {e}", tmp.display()))?;
        fs::rename(&tmp, path)
            .map_err(|e| format!("Failed to commit '{}': {e}", path.display()))?;
        Ok(())
    }

    /// Reconstructs the registry authoritatively from individual `manifest.toml` files
    /// on disk inside `configs_dir`, validating each directory name against its computed identity.
    pub fn rebuild_from_disk(
        configs_dir: &Path,
        preserve_active: Option<String>,
    ) -> Result<Self, String> {
        let mut records = Vec::new();
        if configs_dir.is_dir() {
            let mut dir_entries: Vec<_> = fs::read_dir(configs_dir)
                .map_err(|e| format!("Cannot read '{}': {e}", configs_dir.display()))?
                .flatten()
                .collect();
            dir_entries.sort_by_key(|e| e.file_name());

            for entry in dir_entries {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let dir_name = entry.file_name().to_string_lossy().to_string();
                if dir_name.starts_with('.') {
                    continue;
                }
                let manifest_path = path.join("manifest.toml");
                if !manifest_path.is_file() {
                    continue;
                }
                let Ok(manifest) = PackageManifest::load_from_path(&manifest_path) else {
                    continue;
                };
                if manifest.expected_dir_name() != dir_name {
                    continue;
                }
                records.push(InstalledConfigRecord {
                    name: manifest.package.name,
                    version: manifest.package.version,
                    author: manifest.package.author,
                    description: manifest.package.description,
                    license: manifest.package.license,
                    identity_hash: manifest.identity.hash,
                    integrity_hash: manifest.integrity.hash,
                    dir_name,
                    installed_files: manifest.integrity.files,
                });
            }
        }

        records.sort_by(|a, b| {
            normalize_metadata(&a.name)
                .cmp(&normalize_metadata(&b.name))
                .then_with(|| a.version.cmp(&b.version))
                .then_with(|| a.identity_hash.cmp(&b.identity_hash))
        });

        let active_identity =
            preserve_active.filter(|active| records.iter().any(|r| r.identity_hash == *active));

        Ok(Self {
            active_identity,
            configs: records,
        })
    }

    /// Detects any inconsistencies between this registry and the real directories on disk.
    pub fn verify_consistency(&self, configs_dir: &Path) -> Vec<String> {
        let mut issues = Vec::new();
        let rebuilt = match Self::rebuild_from_disk(configs_dir, self.active_identity.clone()) {
            Ok(r) => r,
            Err(err) => {
                issues.push(err);
                return issues;
            }
        };

        for rec in &self.configs {
            let dir = configs_dir.join(&rec.dir_name);
            if !dir.is_dir() {
                issues.push(format!(
                    "Registry references missing directory '{}'",
                    rec.dir_name
                ));
            } else if !rebuilt
                .configs
                .iter()
                .any(|r| r.identity_hash == rec.identity_hash && r.dir_name == rec.dir_name)
            {
                issues.push(format!(
                    "Registry entry '{}' does not match manifest on disk",
                    rec.dir_name
                ));
            }
        }

        for disk_rec in &rebuilt.configs {
            if !self
                .configs
                .iter()
                .any(|r| r.identity_hash == disk_rec.identity_hash)
            {
                issues.push(format!(
                    "Installed directory '{}' is missing from registry.toml",
                    disk_rec.dir_name
                ));
            }
        }

        if let Some(active) = &self.active_identity
            && !rebuilt.configs.iter().any(|r| r.identity_hash == *active)
        {
            issues.push(format!(
                "Active identity '{}' is not installed on disk",
                active
            ));
        }

        issues
    }
}

pub fn validate_package_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Package name cannot be empty".into());
    }
    if trimmed.len() > 64 {
        return Err("Package name cannot exceed 64 characters".into());
    }
    if trimmed.contains("..") || trimmed.starts_with('.') || trimmed.starts_with('-') {
        return Err(format!("Invalid package name '{name}'"));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
    {
        return Err(format!(
            "Package name '{name}' may only contain ASCII letters, digits, '-', '_', or '.'"
        ));
    }
    Ok(())
}

pub fn validate_semver(version: &str) -> Result<(u64, u64, u64), String> {
    let core = version.trim().split('-').next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    if parts.len() != 3 {
        return Err(format!(
            "Invalid version '{version}' (expected semantic version MAJOR.MINOR.PATCH)"
        ));
    }
    let major = parts[0]
        .parse::<u64>()
        .map_err(|_| format!("Invalid major version in '{version}'"))?;
    let minor = parts[1]
        .parse::<u64>()
        .map_err(|_| format!("Invalid minor version in '{version}'"))?;
    let patch = parts[2]
        .parse::<u64>()
        .map_err(|_| format!("Invalid patch version in '{version}'"))?;
    Ok((major, minor, patch))
}

pub fn check_egotop_compatibility(min_version: &str, current_version: &str) -> Result<(), String> {
    let req = validate_semver(min_version)?;
    let cur = validate_semver(current_version)?;
    if cur < req {
        return Err(security_reject(format!(
            "Configuration requires Egotop >= {min_version}, but current version is {current_version}."
        )));
    }
    Ok(())
}

pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
