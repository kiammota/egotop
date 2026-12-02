use crate::packages::limits::{HASH_FILE_NAME, security_reject};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufReader, Cursor, Read};
use std::path::Path;
use std::time::Instant;

pub const HASH_FILE_PREFIX: &str = "sha256:";
pub const HASH_FILE_MAX_BYTES: usize = 128;

pub fn hash_missing_error() -> String {
    "egotop: package has no hash.egotop".to_string()
}

pub fn hash_malformed_error() -> String {
    "egotop: hash.egotop is malformed".to_string()
}

pub fn hash_mismatch_error(expected: &str, computed: &str) -> String {
    format!(
        "egotop: package is corrupted or incomplete (hash mismatch)\nexpected sha256:{expected}\ncomputed sha256:{computed}"
    )
}

pub fn format_hash_file_contents(hash_hex: &str) -> String {
    format!("{HASH_FILE_PREFIX}{hash_hex}\n")
}

/// Strictly parses `hash.egotop` bytes:
/// Accepts only `sha256:` + 64 lowercase hex digits + optional single trailing `\n`.
/// Rejects uppercase, CRLF, spaces, multiple lines, trailing garbage, empty input, or >128 bytes.
pub fn parse_hash_file_bytes(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > HASH_FILE_MAX_BYTES || bytes.ends_with(b"\r\n") {
        return Err(hash_malformed_error());
    }
    let line = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let Some(hex_bytes) = line.strip_prefix(HASH_FILE_PREFIX.as_bytes()) else {
        return Err(hash_malformed_error());
    };
    if hex_bytes.len() != 64 || !hex_bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(hash_malformed_error());
    }
    Ok(String::from_utf8(hex_bytes.to_vec()).expect("verified ASCII hex"))
}

/// Reads and strictly validates `<dir>/hash.egotop`, rejecting symlinks, directories,
/// special files, or files larger than 128 bytes.
pub fn read_and_parse_hash_file(path: &Path) -> Result<String, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(hash_missing_error()),
        Err(_) => return Err(hash_malformed_error()),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(hash_malformed_error());
    }
    if meta.len() > HASH_FILE_MAX_BYTES as u64 {
        return Err(hash_malformed_error());
    }
    let file = File::open(path).map_err(|_| hash_malformed_error())?;
    let mut bytes = Vec::new();
    file.take((HASH_FILE_MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| hash_malformed_error())?;
    parse_hash_file_bytes(&bytes)
}

pub enum PackageHashSource<'a> {
    Directory(&'a Path),
    Memory(&'a BTreeMap<String, Vec<u8>>),
}

pub fn is_hidden_rel_path(rel: &str) -> bool {
    rel.split('/').any(|seg| seg.starts_with('.'))
}

pub fn is_managed_rel_path(rel: &str) -> bool {
    !is_hidden_rel_path(rel) && rel != HASH_FILE_NAME
}

/// Validates a normalized relative package path for hash calculation:
/// relative, `/` separator, no `./`, no trailing `/`, no `..`, printable ASCII (`0x20..=0x7E`) only.
pub fn validate_package_rel_path(rel: &str) -> Result<(), String> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.starts_with("./")
        || rel.ends_with('/')
        || rel.contains("//")
        || rel.contains('\\')
        || !rel.bytes().all(|b| (0x20..=0x7E).contains(&b))
    {
        return Err(security_reject(format!(
            "Unsafe or non-ASCII path '{rel}' in package."
        )));
    }
    if rel
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(security_reject(format!(
            "Path traversal attempt detected in package path '{rel}'."
        )));
    }
    Ok(())
}

fn check_deadline(deadline: Option<(Instant, u64)>) -> Result<(), String> {
    if let Some((started, max_ms)) = deadline
        && started.elapsed().as_millis() as u64 > max_ms
    {
        return Err(security_reject(format!(
            "Package validation exceeded maximum allowed time ({max_ms} ms)."
        )));
    }
    Ok(())
}

fn digest_to_hex(digest: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn sha256_reader<R: Read>(mut reader: R, deadline: Option<(Instant, u64)>) -> Result<String, String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        check_deadline(deadline)?;
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Failed reading bytes for package hashing: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(digest_to_hex(hasher.finalize().as_slice()))
}

fn collect_dir_entries(
    root: &Path,
    current: &Path,
    deadline: Option<(Instant, u64)>,
    seen_ci: &mut BTreeSet<String>,
    out: &mut Vec<(String, String)>,
) -> Result<(), String> {
    check_deadline(deadline)?;
    let entries =
        fs::read_dir(current).map_err(|e| format!("Cannot read '{}': {e}", current.display()))?;
    for entry in entries.flatten() {
        check_deadline(deadline)?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let meta = fs::symlink_metadata(&path)
            .map_err(|e| format!("Cannot stat '{}': {e}", path.display()))?;
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        if rel == HASH_FILE_NAME {
            continue;
        }
        if meta.file_type().is_symlink() {
            return Err(security_reject(format!(
                "Symbolic link forbidden inside package: '{rel}'."
            )));
        }
        if meta.is_dir() {
            collect_dir_entries(root, &path, deadline, seen_ci, out)?;
            continue;
        }
        if !meta.file_type().is_file() {
            return Err(security_reject(format!(
                "Special file type forbidden inside package: '{rel}'."
            )));
        }

        validate_package_rel_path(&rel)?;
        if rel.to_ascii_lowercase().ends_with(".egotop") {
            return Err(security_reject(format!(
                "Unexpected '.egotop' file '{rel}' inside package."
            )));
        }
        if !seen_ci.insert(rel.to_ascii_lowercase()) {
            return Err(security_reject(format!(
                "Case-insensitive filename collision detected in package: '{rel}'."
            )));
        }

        let file = File::open(&path)
            .map_err(|e| format!("Cannot read '{}' for hashing: {e}", path.display()))?;
        let digest = sha256_reader(BufReader::new(file), deadline)?;
        out.push((rel, digest));
    }
    Ok(())
}

/// Computes the deterministic SHA-256 package hash from either an extracted/installed directory
/// or in-memory package entries using one canonical specification:
/// - Covers managed regular files (including `manifest.toml`, excluding `hash.egotop` and dotfiles).
/// - Uses printable ASCII relative paths (`0x20..=0x7E`), `/` separator, bytewise sorted.
/// - Hashes raw bytes in chunks, formats `<hex>  <path>\n` per file, and hashes the full list.
pub fn compute_package_hash(
    source: PackageHashSource<'_>,
    deadline: Option<(Instant, u64)>,
) -> Result<String, String> {
    let mut seen_ci = BTreeSet::new();
    let mut entries: Vec<(String, String)> = Vec::new();

    match source {
        PackageHashSource::Directory(root) => {
            collect_dir_entries(root, root, deadline, &mut seen_ci, &mut entries)?;
        }
        PackageHashSource::Memory(map) => {
            for (rel, bytes) in map {
                check_deadline(deadline)?;
                if !is_managed_rel_path(rel) {
                    continue;
                }
                validate_package_rel_path(rel)?;
                if rel.to_ascii_lowercase().ends_with(".egotop") {
                    return Err(security_reject(format!(
                        "Unexpected '.egotop' file '{rel}' inside package."
                    )));
                }
                if !seen_ci.insert(rel.to_ascii_lowercase()) {
                    return Err(security_reject(format!(
                        "Case-insensitive filename collision detected in package: '{rel}'."
                    )));
                }
                let digest = sha256_reader(Cursor::new(bytes), deadline)?;
                entries.push((rel.clone(), digest));
            }
        }
    }

    entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

    let mut list_hasher = Sha256::new();
    for (rel, digest) in &entries {
        list_hasher.update(digest.as_bytes());
        list_hasher.update(b"  ");
        list_hasher.update(rel.as_bytes());
        list_hasher.update(b"\n");
    }
    Ok(digest_to_hex(list_hasher.finalize().as_slice()))
}

pub fn compute_package_hash_dir(root: &Path) -> Result<String, String> {
    compute_package_hash(PackageHashSource::Directory(root), None)
}

pub fn compute_package_hash_dir_with_deadline(
    root: &Path,
    started: Instant,
    max_ms: u64,
) -> Result<String, String> {
    compute_package_hash(PackageHashSource::Directory(root), Some((started, max_ms)))
}

pub fn compute_package_hash_memory(entries: &BTreeMap<String, Vec<u8>>) -> Result<String, String> {
    compute_package_hash(PackageHashSource::Memory(entries), None)
}

/// Computes the lowercase 64-character hexadecimal SHA-256 digest of raw bytes.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    digest_to_hex(hasher.finalize().as_slice())
}

/// Normalizes metadata fields (trimming, collapsing internal whitespace, lowercasing).
pub fn normalize_metadata(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

pub fn sanitize_package_slug(package_name: &str) -> String {
    package_name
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
        .collect()
}

pub fn extract_hash_from_dir_name(dir_name: &str, package_name: &str) -> Option<String> {
    let prefix = format!("{}-", sanitize_package_slug(package_name));
    let suffix = dir_name.strip_prefix(&prefix)?;
    if suffix.len() == 64 && suffix.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Some(suffix.to_string())
    } else {
        None
    }
}

/// Normalizes Lua source content line endings (`\r\n` and `\r` -> `\n`).
pub fn normalize_lua_content(raw: &str) -> String {
    raw.replace("\r\n", "\n").replace('\r', "\n")
}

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
/// `<config-name>-<package-hash>`.
pub fn config_dir_name(package_name: &str, package_hash: &str) -> String {
    format!("{}-{package_hash}", sanitize_package_slug(package_name))
}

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

pub fn compute_package_integrity_hash(file_hashes: &BTreeMap<String, String>) -> String {
    let mut canonical = String::from("egotop-integrity-v1\n");
    for (rel_path, digest) in file_hashes {
        canonical.push_str(&format!("{}:{rel_path}:{digest}\n", rel_path.len()));
    }
    sha256_bytes(canonical.as_bytes())
}
