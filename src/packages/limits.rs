//! Centralized security limits, allowlists, and standardized rejection messages
//! for Egotop shareable configuration packages.

/// Resource and structural bounds enforced during archive inspection, extraction,
/// manifest validation, static auditing, and sandboxed Lua execution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackageSecurityLimits {
    /// Maximum compressed archive size on disk (default: 10 MiB).
    pub max_archive_bytes: u64,
    /// Maximum total uncompressed size across all extracted files (default: 25 MiB).
    pub max_uncompressed_bytes: u64,
    /// Maximum size of any single extracted or audited file (default: 2 MiB).
    pub max_file_bytes: u64,
    /// Maximum size of `manifest.toml` in bytes (default: 64 KiB).
    pub max_manifest_bytes: u64,
    /// Maximum number of files permitted inside a single package (default: 200).
    pub max_file_count: usize,
    /// Maximum directory nesting depth relative to package root (default: 8).
    pub max_dir_depth: usize,
    /// Maximum uncompressed-to-compressed ratio allowed for files > 64 KiB (default: 100.0).
    pub max_compression_ratio: f64,
    /// Minimum uncompressed size before compression-ratio checks trigger (default: 64 KiB).
    pub compression_ratio_min_bytes: u64,
    /// Maximum relative path length in bytes (default: 240).
    pub max_path_len: usize,
    /// Maximum wall-clock time allowed for package validation in milliseconds (default: 5000 ms).
    pub max_validation_ms: u64,
    /// Hard Lua 5.4 VM memory limit in bytes (default: 32 MiB).
    pub lua_memory_limit_bytes: usize,
    /// Hard Lua VM instruction budget per configuration evaluation (default: 2,000,000).
    pub lua_instruction_limit: u64,
    /// Hard wall-clock deadline per configuration evaluation in milliseconds (default: 1500 ms).
    pub lua_execution_timeout_ms: u64,
}

pub const DEFAULT_SECURITY_LIMITS: PackageSecurityLimits = PackageSecurityLimits {
    max_archive_bytes: 10 * 1024 * 1024,
    max_uncompressed_bytes: 25 * 1024 * 1024,
    max_file_bytes: 2 * 1024 * 1024,
    max_manifest_bytes: 64 * 1024,
    max_file_count: 200,
    max_dir_depth: 8,
    max_compression_ratio: 100.0,
    compression_ratio_min_bytes: 64 * 1024,
    max_path_len: 240,
    max_validation_ms: 5_000,
    lua_memory_limit_bytes: 32 * 1024 * 1024,
    lua_instruction_limit: 2_000_000,
    lua_execution_timeout_ms: 1_500,
};

impl Default for PackageSecurityLimits {
    fn default() -> Self {
        DEFAULT_SECURITY_LIMITS
    }
}

/// File extensions explicitly permitted inside shareable Egotop configuration packages
/// (in addition to `hash.egotop` strictly at the package root).
pub const ALLOWED_PACKAGE_EXTENSIONS: &[&str] = &["lua", "toml", "flf", "txt"];

/// Exact root filename for the single package integrity hash file.
pub const HASH_FILE_NAME: &str = "hash.egotop";

/// Returns true if a normalized package-relative path is permitted by the extension allowlist.
/// Permits `.lua`, `.toml`, `.flf`, `.txt`, and **exclusively** `hash.egotop` at the package root.
/// Any other `.egotop` file or `hash.egotop` inside a subdirectory is rejected.
pub fn is_allowed_package_rel_path(rel: &str) -> bool {
    let norm = rel.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();
    if lower == HASH_FILE_NAME || lower.ends_with(".egotop") {
        return norm == HASH_FILE_NAME;
    }
    let ext = std::path::Path::new(&norm)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    ALLOWED_PACKAGE_EXTENSIONS.contains(&ext.as_str())
}

/// Nested archive extensions rejected to prevent recursive archive/ZIP bombs.
pub const NESTED_ARCHIVE_EXTENSIONS: &[&str] = &[
    "zip", "tar", "gz", "tgz", "bz2", "xz", "7z", "rar", "zst", "lz4", "cab", "iso",
];

/// Executable, native library, and scripting extensions explicitly forbidden.
pub const FORBIDDEN_EXECUTABLE_EXTENSIONS: &[&str] = &[
    "sh", "bash", "zsh", "fish", "ksh", "csh", "py", "pl", "rb", "js", "mjs", "cjs", "ts", "so",
    "dll", "dylib", "exe", "bat", "cmd", "ps1", "vbs", "bin", "elf", "jar", "class", "wasm", "com",
    "msi", "appimage", "deb", "rpm",
];

/// Formats a standardized hard security rejection message.
pub fn security_reject(reason: impl AsRef<str>) -> String {
    format!("[SECURITY] Package rejected.\nReason: {}", reason.as_ref())
}

/// Formats a standardized remote/archive integrity verification failure.
pub fn security_integrity_reject(detail: impl AsRef<str>) -> String {
    format!(
        "[SECURITY] Integrity verification failed.\n{}",
        detail.as_ref()
    )
}
