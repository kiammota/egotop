use crate::packages::identity::{
    config_dir_name, extract_hash_from_dir_name, extract_hash_from_fork_dir_name,
    normalize_metadata,
};
use crate::packages::limits::{DEFAULT_SECURITY_LIMITS, PackageSecurityLimits, security_reject};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, Write};
use std::path::Path;

pub const CURRENT_EGOTOP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const ORIGIN_FILE_NAME: &str = ".egotop-origin.toml";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageSection {
    pub name: String,
    pub version: String,
    pub authors: Vec<String>,
    pub description: String,
    pub license: String,
}

impl PackageSection {
    pub fn authors_display(&self) -> String {
        format_authors(&self.authors)
    }
}

pub fn format_authors(authors: &[String]) -> String {
    authors.join(", ")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EgotopSection {
    pub min_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<u32>,
}

impl Default for EgotopSection {
    fn default() -> Self {
        Self {
            min_version: CURRENT_EGOTOP_VERSION.to_string(),
            api: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct DependenciesSection {
    #[serde(default)]
    pub official: Vec<String>,
}

/// Individual package `manifest.toml` stored inside every published and installed configuration.
///
/// Strictly metadata-only: runtime configuration remains 100% Lua (`egotop.lua`), and package
/// corruption/edit verification is tracked separately via `hash.egotop`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageManifest {
    pub package: PackageSection,
    pub egotop: EgotopSection,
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

    pub fn validate_with_limits(&self, _limits: &PackageSecurityLimits) -> Result<(), String> {
        validate_package_name(&self.package.name)
            .map_err(|e| security_reject(format!("Invalid manifest.toml: {e}")))?;
        validate_semver(&self.package.version)
            .map_err(|e| security_reject(format!("Invalid manifest.toml: {e}")))?;
        if self.package.authors.is_empty()
            || self.package.authors.len() > 16
            || self
                .package
                .authors
                .iter()
                .any(|a| a.trim().is_empty() || a.len() > 128)
        {
            return Err(security_reject(
                "Invalid manifest.toml: [package].authors must contain 1..=16 non-empty entries (each 1..=128 chars).",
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
        if let Some(api) = self.egotop.api
            && (api == 0 || api > crate::render::RENDER_API_VERSION)
        {
            return Err(security_reject(format!(
                "Invalid manifest.toml: [egotop].api = {api} is incompatible with Egotop render API {} (supported: 1..={}).",
                crate::render::RENDER_API_VERSION,
                crate::render::RENDER_API_VERSION
            )));
        }
        Ok(())
    }

    pub fn expected_dir_name(&self, package_hash: &str) -> String {
        config_dir_name(&self.package.name, package_hash)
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
    pub authors: Vec<String>,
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
        if self.package.authors.iter().all(|a| a.trim().is_empty()) {
            missing.push("authors");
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
                "authors" => ("  Authors (comma-separated)", None),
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
                "authors" => {
                    let parsed: Vec<String> = final_val
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if parsed.is_empty() {
                        return Err(
                            "Field 'authors' is required to publish a configuration".to_string()
                        );
                    }
                    self.package.authors = parsed;
                }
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
        let authors: Vec<String> = self
            .package
            .authors
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if authors.is_empty() {
            return Err("Missing [package].authors in manifest.toml".to_string());
        }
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
                authors,
                description,
                license,
            },
            EgotopSection {
                min_version,
                api: None,
            },
        ))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    LocalDir,
    LocalZip,
    PublishedArchive,
    Git,
    DirectZip,
    DirectHosted,
    LocalFork,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ForkMetadata {
    pub fork_id: String,
    pub parent_name: String,
    pub parent_version: String,
    pub parent_package_hash: String,
    pub parent_dir_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_origin_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_version_pin: Option<VersionPin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_commit: Option<String>,
    pub created_at_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum VersionPin {
    Latest,
    Branch(String),
    Tag(String),
    Commit(String),
}

impl VersionPin {
    pub fn label(&self) -> String {
        match self {
            Self::Latest => "latest".to_string(),
            Self::Branch(b) => format!("branch:{b}"),
            Self::Tag(t) => format!("tag:{t}"),
            Self::Commit(c) => format!("commit:{}", &c[..c.len().min(12)]),
        }
    }
}

/// Persistent installation origin metadata saved inside `<packages_dir>/<dir>/.egotop-origin.toml`
/// and mirrored in `registry.toml`. Because `.egotop-origin.toml` starts with a dot, package hash
/// computation and local modification inspection treat it as hidden metadata.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PackageOrigin {
    pub kind: OriginKind,
    pub source_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subpath: Option<String>,
    pub version_pin: VersionPin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_package_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork: Option<ForkMetadata>,
}

impl PackageOrigin {
    pub fn short_origin(&self) -> &str {
        if let Some(fork) = &self.fork {
            return &fork.fork_id;
        }
        self.repository.as_deref().unwrap_or(&self.source_url)
    }

    pub fn is_fork(&self) -> bool {
        self.kind == OriginKind::LocalFork || self.fork.is_some()
    }

    pub fn is_remote_updatable(&self) -> bool {
        !self.is_fork()
            && matches!(
                self.kind,
                OriginKind::Git | OriginKind::DirectZip | OriginKind::DirectHosted
            )
    }
}

pub fn save_origin_metadata(package_dir: &Path, origin: &PackageOrigin) -> Result<(), String> {
    let serialized = toml::to_string_pretty(origin)
        .map_err(|e| format!("Failed to serialize origin metadata: {e}"))?;
    let final_path = package_dir.join(ORIGIN_FILE_NAME);
    let tmp_path = package_dir.join(format!("{ORIGIN_FILE_NAME}.tmp"));
    fs::write(&tmp_path, serialized)
        .map_err(|e| format!("Failed to write '{}': {e}", tmp_path.display()))?;
    fs::rename(&tmp_path, &final_path)
        .map_err(|e| format!("Failed to commit '{}': {e}", final_path.display()))?;
    Ok(())
}

pub fn load_origin_metadata(package_dir: &Path) -> Option<PackageOrigin> {
    let path = package_dir.join(ORIGIN_FILE_NAME);
    let raw = fs::read_to_string(&path).ok()?;
    toml::from_str(&raw).ok()
}

/// Record for a single installed configuration stored in `registry.toml`.
///
/// Stores only the baseline `package_hash` captured at install time so local edits
/// are detected via `hash.egotop` / live package hash comparison without mutating it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InstalledConfigRecord {
    pub name: String,
    pub version: String,
    pub authors: Vec<String>,
    pub description: String,
    pub license: String,
    pub package_hash: String,
    pub dir_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<PackageOrigin>,
}

impl InstalledConfigRecord {
    pub fn authors_display(&self) -> String {
        format_authors(&self.authors)
    }

    pub fn is_fork(&self) -> bool {
        self.origin.as_ref().is_some_and(PackageOrigin::is_fork)
    }

    pub fn fork_id(&self) -> Option<&str> {
        self.origin
            .as_ref()
            .and_then(|o| o.fork.as_ref())
            .map(|f| f.fork_id.as_str())
    }
}

/// Authoritative TOML registry of installed configurations (`~/.config/egotop/registry.toml`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ConfigRegistry {
    /// Package hash of the active external configuration, or `None` when the original config is active.
    pub active_package: Option<String>,
    #[serde(default)]
    pub configs: Vec<InstalledConfigRecord>,
}

impl ConfigRegistry {
    /// Strictly loads `registry.toml`, returning an error on legacy or unknown fields.
    pub fn load_strict(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read registry '{}': {e}", path.display()))?;
        toml::from_str(&raw).map_err(|e| format!("Invalid registry TOML '{}': {e}", path.display()))
    }

    /// Loads `registry.toml`. If the file uses an older/incompatible schema, warns on `stderr`
    /// and ignores it conservatively without deleting or modifying the file on disk.
    pub fn load_or_default(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("Failed to read registry '{}': {e}", path.display()))?;
        match toml::from_str(&raw) {
            Ok(reg) => Ok(reg),
            Err(err) => {
                eprintln!(
                    "egotop: warning: ignoring legacy or unrecognized registry '{}' ({err}); file left untouched",
                    path.display()
                );
                Ok(Self::default())
            }
        }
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
    /// on disk inside `packages_dir`, validating each directory name matches `<name>-<64-hex>`.
    pub fn rebuild_from_disk(
        packages_dir: &Path,
        preserve_active: Option<String>,
    ) -> Result<Self, String> {
        let mut records = Vec::new();
        if packages_dir.is_dir() {
            let mut dir_entries: Vec<_> = fs::read_dir(packages_dir)
                .map_err(|e| format!("Cannot read '{}': {e}", packages_dir.display()))?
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
                let origin = load_origin_metadata(&path);
                let is_fork = origin.as_ref().is_some_and(PackageOrigin::is_fork);
                let Some(package_hash) = (if is_fork {
                    extract_hash_from_fork_dir_name(&dir_name)
                } else {
                    extract_hash_from_dir_name(&dir_name, &manifest.package.name)
                }) else {
                    continue;
                };
                records.push(InstalledConfigRecord {
                    name: manifest.package.name,
                    version: manifest.package.version,
                    authors: manifest.package.authors,
                    description: manifest.package.description,
                    license: manifest.package.license,
                    package_hash,
                    dir_name,
                    origin,
                });
            }
        }

        records.sort_by(|a, b| {
            normalize_metadata(&a.name)
                .cmp(&normalize_metadata(&b.name))
                .then_with(|| a.version.cmp(&b.version))
                .then_with(|| a.package_hash.cmp(&b.package_hash))
        });

        let active_package =
            preserve_active.filter(|active| records.iter().any(|r| r.package_hash == *active));

        Ok(Self {
            active_package,
            configs: records,
        })
    }

    /// Detects any inconsistencies between this registry and the real directories on disk.
    pub fn verify_consistency(&self, packages_dir: &Path) -> Vec<String> {
        let mut issues = Vec::new();
        let rebuilt = match Self::rebuild_from_disk(packages_dir, self.active_package.clone()) {
            Ok(r) => r,
            Err(err) => {
                issues.push(err);
                return issues;
            }
        };

        for rec in &self.configs {
            let dir = packages_dir.join(&rec.dir_name);
            if !dir.is_dir() {
                issues.push(format!(
                    "Registry references missing directory '{}'",
                    rec.dir_name
                ));
            } else if !rebuilt
                .configs
                .iter()
                .any(|r| r.package_hash == rec.package_hash && r.dir_name == rec.dir_name)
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
                .any(|r| r.package_hash == disk_rec.package_hash)
            {
                issues.push(format!(
                    "Installed directory '{}' is missing from registry.toml",
                    disk_rec.dir_name
                ));
            }
        }

        if let Some(active) = &self.active_package
            && !rebuilt.configs.iter().any(|r| r.package_hash == *active)
        {
            issues.push(format!(
                "Active package hash '{}' is not installed on disk",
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
