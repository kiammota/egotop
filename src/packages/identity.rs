use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// Computes the lowercase 64-character hexadecimal SHA-256 digest of raw bytes.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Normalizes metadata fields (trimming, collapsing internal whitespace, lowercasing)
/// so identity hashes remain canonical and reproducible across platforms.
pub fn normalize_metadata(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Normalizes Lua source content line endings (`\r\n` and `\r` -> `\n`) so Windows and
/// Linux produce identical SHA-256 identity hashes for the same logical script.
pub fn normalize_lua_content(raw: &str) -> String {
    raw.replace("\r\n", "\n").replace('\r', "\n")
}

/// Computes the deterministic SHA-256 **Identity Hash** for an Egotop configuration.
///
/// Uses length-prefixed canonical UTF-8 framing over normalized `(name, version, author, egotop.lua)`
/// with zero timestamps, random salts, or machine-local paths.
pub fn compute_identity_hash(
    package_name: &str,
    package_version: &str,
    package_author: &str,
    egotop_lua_content: &str,
) -> String {
    let norm_name = normalize_metadata(package_name);
    let norm_version = normalize_metadata(package_version);
    let norm_author = normalize_metadata(package_author);
    let norm_lua = normalize_lua_content(egotop_lua_content);

    let mut canonical = String::with_capacity(
        64 + norm_name.len() + norm_version.len() + norm_author.len() + norm_lua.len(),
    );
    canonical.push_str("egotop-identity-v1\n");
    canonical.push_str(&format!("name:{}:{norm_name}\n", norm_name.len()));
    canonical.push_str(&format!("version:{}:{norm_version}\n", norm_version.len()));
    canonical.push_str(&format!("author:{}:{norm_author}\n", norm_author.len()));
    canonical.push_str(&format!("egotop.lua:{}:{norm_lua}\n", norm_lua.len()));

    sha256_bytes(canonical.as_bytes())
}

/// Returns a short 12-character prefix of a SHA-256 hash for concise display.
pub fn short_identity(hash: &str) -> &str {
    let end = hash.len().min(12);
    &hash[..end]
}

/// Sanitizes a package name and builds its deterministic installation directory name:
/// `<config-name>-<identity-hash>`.
pub fn config_dir_name(package_name: &str, identity_hash: &str) -> String {
    let sanitized: String = package_name
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!("{sanitized}-{identity_hash}")
}

/// Computes individual SHA-256 digests for every relative file path under `root_dir`,
/// stored in a deterministically sorted `BTreeMap<rel_path, sha256_hex>`.
pub fn compute_file_hashes(
    root_dir: &Path,
    rel_paths: &[String],
) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for rel in rel_paths {
        let normalized = rel.replace('\\', "/");
        let full = root_dir.join(&normalized);
        let bytes = fs::read(&full).map_err(|e| {
            format!(
                "Failed to read '{}' for integrity hashing: {e}",
                full.display()
            )
        })?;
        map.insert(normalized, sha256_bytes(&bytes));
    }
    Ok(map)
}

/// Computes the aggregate **Package Integrity Hash** across all packaged files (sorted
/// canonically by relative path). Any change to `egotop.lua`, themes, animations, fonts,
/// or other packaged resources produces a different integrity hash.
pub fn compute_package_integrity_hash(file_hashes: &BTreeMap<String, String>) -> String {
    let mut canonical = String::from("egotop-integrity-v1\n");
    for (rel_path, digest) in file_hashes {
        canonical.push_str(&format!("{}:{rel_path}:{digest}\n", rel_path.len()));
    }
    sha256_bytes(canonical.as_bytes())
}
