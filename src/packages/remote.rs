use crate::packages::archive::next_temp_suffix;
use crate::packages::discovery::extract_candidate_resource_paths;
use crate::packages::identity::validate_package_rel_path;
use crate::packages::limits::{DEFAULT_SECURITY_LIMITS, HASH_FILE_NAME, security_reject};
use crate::packages::manifest::{
    CURRENT_EGOTOP_VERSION, OriginKind, PackageManifest, PackageOrigin, VersionPin,
    check_egotop_compatibility,
};
use crate::packages::security::audit_lua_bytes;
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

const CURL_CONNECT_TIMEOUT_SECS: &str = "15";
const CURL_MAX_TIME_SECS: &str = "60";

/// Discovered Egotop package inside a local or cloned repository directory.
/// Populated strictly from `manifest.toml` without executing any Lua code.
#[derive(Debug, Clone)]
pub struct DiscoveredPackage {
    /// Forward-slash relative path inside the repository (`"."` for repository root).
    pub rel_path: String,
    pub abs_dir: PathBuf,
    pub manifest: PackageManifest,
}

/// RAII staging workspace automatically removed on drop so failed or interrupted
/// remote operations leave zero orphaned clones or temporary archives.
#[derive(Debug)]
pub struct RemoteStagingDir {
    path: PathBuf,
}

impl RemoteStagingDir {
    pub fn create(prefix: &str) -> Result<Self, String> {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", next_temp_suffix()));
        fs::create_dir_all(&dir).map_err(|e| {
            format!(
                "Cannot create temporary remote staging directory '{}': {e}",
                dir.display()
            )
        })?;
        Ok(Self { path: dir })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RemoteStagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedRemoteSource {
    GitRepo {
        repo_url: String,
        display_source: String,
        requested_ref: Option<String>,
        tree_segments: Vec<String>,
        subpath: Option<String>,
    },
    GitHubRelease {
        repo_url: String,
        display_source: String,
        owner: String,
        repo: String,
        tag: Option<String>,
    },
    DirectZip {
        url: String,
        display_source: String,
    },
    DirectHttpOrGit {
        url: String,
        display_source: String,
        requested_ref: Option<String>,
    },
}

#[derive(Debug)]
pub enum FetchedPayload {
    Directory {
        root_dir: PathBuf,
        subpath: Option<String>,
        discovered: Vec<DiscoveredPackage>,
        require_hash_file: bool,
    },
    ZipArchive {
        zip_path: PathBuf,
    },
}

#[derive(Debug)]
pub struct FetchedRemoteSource {
    pub _staging: RemoteStagingDir,
    pub origin_template: PackageOrigin,
    pub payload: FetchedPayload,
}

/// Purely lexical check determining whether a CLI install target specifies a remote URL
/// or Git repository specifier rather than a local name or local filesystem path.
pub fn is_remote_target(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ssh://")
        || lower.starts_with("file://")
        || lower.starts_with("git://")
        || lower.starts_with("git+http://")
        || lower.starts_with("git+https://")
        || lower.starts_with("git+ssh://")
        || lower.starts_with("git@")
        || lower.starts_with("github.com/")
        || lower.starts_with("www.github.com/")
}

pub fn validate_remote_arg(val: &str, label: &str) -> Result<(), String> {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return Err(format!("Empty {label}"));
    }
    if trimmed.starts_with('-') {
        return Err(security_reject(format!(
            "Invalid {label} '{trimmed}': leading '-' is forbidden."
        )));
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(security_reject(format!(
            "Invalid {label} '{trimmed}': whitespace or control characters are forbidden."
        )));
    }
    Ok(())
}

/// Normalizes a repository URL into its canonical tracking key for origin comparison.
pub fn normalize_repo_url(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    trimmed.strip_suffix(".git").unwrap_or(trimmed).to_string()
}

fn split_at_ref_suffix(input: &str) -> (&str, Option<String>) {
    // Only treat `@ref` in the path portion after scheme/authority (and not `git@host:...` prefix).
    let search_start = if let Some(pos) = input.find("://") {
        let after_scheme = pos + 3;
        match input[after_scheme..].find('/') {
            Some(slash) => after_scheme + slash + 1,
            None => return (input, None),
        }
    } else if input.starts_with("git@") {
        match input.find(':') {
            Some(colon) => colon + 1,
            None => return (input, None),
        }
    } else {
        match input.find('/') {
            Some(slash) => slash + 1,
            None => return (input, None),
        }
    };

    if search_start >= input.len() {
        return (input, None);
    }
    let tail = &input[search_start..];
    if let Some(at_rel) = tail.rfind('@') {
        let ref_part = &tail[at_rel + 1..];
        if !ref_part.is_empty() && !ref_part.contains('/') && !ref_part.contains('?') {
            let base = &input[..search_start + at_rel];
            return (base, Some(ref_part.to_string()));
        }
    }
    (input, None)
}

fn strip_query_and_fragment(url: &str) -> &str {
    let q = url.find('?');
    let f = url.find('#');
    match (q, f) {
        (Some(a), Some(b)) => &url[..a.min(b)],
        (Some(a), None) | (None, Some(a)) => &url[..a],
        (None, None) => url,
    }
}

fn path_ends_with_zip(url: &str) -> bool {
    let clean = strip_query_and_fragment(url);
    clean.to_ascii_lowercase().ends_with(".zip")
}

/// Parses a remote package URL or GitHub/Git reference into a structured fetch plan.
pub fn parse_remote_source(
    raw: &str,
    rev_override: Option<&str>,
) -> Result<ParsedRemoteSource, String> {
    let display_source = raw.trim().to_string();
    validate_remote_arg(&display_source, "remote target")?;
    if let Some(rev) = rev_override {
        validate_remote_arg(rev, "--rev reference")?;
    }

    let (without_at, at_ref) = split_at_ref_suffix(&display_source);
    let normalized = if without_at.to_ascii_lowercase().starts_with("git+http://")
        || without_at.to_ascii_lowercase().starts_with("git+https://")
        || without_at.to_ascii_lowercase().starts_with("git+ssh://")
    {
        without_at[4..].to_string()
    } else if without_at.to_ascii_lowercase().starts_with("github.com/")
        || without_at
            .to_ascii_lowercase()
            .starts_with("www.github.com/")
    {
        format!(
            "https://{}",
            without_at.strip_prefix("www.").unwrap_or(without_at)
        )
    } else {
        without_at.to_string()
    };

    let explicit_git_scheme = display_source.to_ascii_lowercase().starts_with("git+")
        || normalized.to_ascii_lowercase().starts_with("git://")
        || normalized.to_ascii_lowercase().starts_with("ssh://")
        || normalized.to_ascii_lowercase().starts_with("file://")
        || normalized.to_ascii_lowercase().starts_with("git@");

    if let Some(gh_rest) = normalized
        .strip_prefix("https://github.com/")
        .or_else(|| normalized.strip_prefix("http://github.com/"))
        .or_else(|| normalized.strip_prefix("https://www.github.com/"))
        .or_else(|| normalized.strip_prefix("http://www.github.com/"))
    {
        if path_ends_with_zip(&normalized) {
            return Ok(ParsedRemoteSource::DirectZip {
                url: normalized,
                display_source,
            });
        }

        let clean = strip_query_and_fragment(gh_rest).trim_end_matches('/');
        let parts: Vec<&str> = clean.split('/').filter(|s| !s.is_empty()).collect();
        if parts.len() >= 2 {
            let owner = parts[0].to_string();
            let repo_raw = parts[1].strip_suffix(".git").unwrap_or(parts[1]);
            if repo_raw.is_empty() {
                return Err(format!("Invalid GitHub URL '{display_source}'"));
            }
            let repo_url = format!("https://github.com/{owner}/{repo_raw}");

            if parts.len() == 2 {
                return Ok(ParsedRemoteSource::GitRepo {
                    repo_url,
                    display_source,
                    requested_ref: rev_override.map(str::to_string).or(at_ref),
                    tree_segments: Vec::new(),
                    subpath: None,
                });
            }

            if parts[2] == "tree" && parts.len() >= 4 {
                let tree_segments = parts[3..].iter().map(|s| (*s).to_string()).collect();
                return Ok(ParsedRemoteSource::GitRepo {
                    repo_url,
                    display_source,
                    requested_ref: rev_override.map(str::to_string).or(at_ref),
                    tree_segments,
                    subpath: None,
                });
            }

            if parts[2] == "releases" {
                if parts.len() == 4 && parts[3] == "latest" && rev_override.is_none() {
                    return Ok(ParsedRemoteSource::GitHubRelease {
                        repo_url,
                        display_source,
                        owner,
                        repo: repo_raw.to_string(),
                        tag: None,
                    });
                }
                if parts.len() == 5 && parts[3] == "tag" {
                    let tag = rev_override
                        .map(str::to_string)
                        .unwrap_or_else(|| parts[4].to_string());
                    return Ok(ParsedRemoteSource::GitHubRelease {
                        repo_url,
                        display_source,
                        owner,
                        repo: repo_raw.to_string(),
                        tag: Some(tag),
                    });
                }
            }
        }
    }

    if path_ends_with_zip(&normalized) {
        if rev_override.is_some() || at_ref.is_some() {
            return Err("Cannot specify --rev or @ref on a direct .zip package URL".to_string());
        }
        return Ok(ParsedRemoteSource::DirectZip {
            url: normalized,
            display_source,
        });
    }

    if explicit_git_scheme
        || strip_query_and_fragment(&normalized)
            .trim_end_matches('/')
            .ends_with(".git")
    {
        return Ok(ParsedRemoteSource::GitRepo {
            repo_url: normalized,
            display_source,
            requested_ref: rev_override.map(str::to_string).or(at_ref),
            tree_segments: Vec::new(),
            subpath: None,
        });
    }

    Ok(ParsedRemoteSource::DirectHttpOrGit {
        url: normalized,
        display_source,
        requested_ref: rev_override.map(str::to_string).or(at_ref),
    })
}

pub(crate) fn run_git(cwd: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("LC_ALL", "C");
    cmd.args([
        "-c",
        "protocol.ext.allow=never",
        "-c",
        "core.symlinks=false",
        "-c",
        "submodule.recurse=false",
    ]);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let output = cmd.output().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "Required system dependency 'git' was not found in PATH.".to_string()
        } else {
            format!("Failed to execute git: {e}")
        }
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("git command failed with status {}", output.status)
        } else {
            format!("git error: {stderr}")
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[allow(dead_code)]
pub(crate) fn run_git_status_only(cwd: &Path, args: &[&str]) -> Result<bool, String> {
    let mut cmd = Command::new("git");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("LC_ALL", "C");
    cmd.args([
        "-c",
        "protocol.ext.allow=never",
        "-c",
        "core.symlinks=false",
        "-c",
        "submodule.recurse=false",
    ]);
    cmd.args(args);
    cmd.current_dir(cwd);
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::null());
    let status = cmd
        .status()
        .map_err(|e| format!("Failed executing git: {e}"))?;
    Ok(status.success())
}

fn curl_download_to_file(url: &str, out_path: &Path, max_bytes: u64) -> Result<String, String> {
    validate_remote_arg(url, "URL")?;
    let max_size_str = max_bytes.to_string();
    let user_agent = format!("egotop/{CURRENT_EGOTOP_VERSION}");
    let out_str = out_path.to_string_lossy().to_string();
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=http,https",
            "--proto-redir",
            "=http,https",
            "--max-redirs",
            "5",
            "--connect-timeout",
            CURL_CONNECT_TIMEOUT_SECS,
            "--max-time",
            CURL_MAX_TIME_SECS,
            "--max-filesize",
            &max_size_str,
            "-A",
            &user_agent,
            "-w",
            "%{url_effective}",
            "-o",
            &out_str,
            "--",
            url,
        ])
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "Required system dependency 'curl' was not found in PATH.".to_string()
            } else {
                format!("Failed to execute curl: {e}")
            }
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("HTTP request failed for '{url}'")
        } else {
            format!("HTTP request failed for '{url}': {stderr}")
        });
    }
    let meta = fs::metadata(out_path).map_err(|e| {
        format!(
            "Failed to inspect downloaded file '{}': {e}",
            out_path.display()
        )
    })?;
    if meta.len() > max_bytes {
        let _ = fs::remove_file(out_path);
        return Err(security_reject(format!(
            "Remote payload from '{url}' exceeds maximum allowed size ({max_bytes} bytes)."
        )));
    }
    let effective = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Ok(if effective.is_empty() {
        url.to_string()
    } else {
        effective
    })
}

fn curl_get_bytes(url: &str, max_bytes: u64) -> Result<(Vec<u8>, String), String> {
    let tmp = RemoteStagingDir::create("egotop-dl")?;
    let file_path = tmp.path().join("payload.bin");
    let effective = curl_download_to_file(url, &file_path, max_bytes)?;
    let bytes = fs::read(&file_path)
        .map_err(|e| format!("Failed reading downloaded bytes from '{url}': {e}"))?;
    Ok((bytes, effective))
}

#[derive(Debug, Default)]
struct RemoteRefIndex {
    branches: BTreeSet<String>,
    tags: BTreeSet<String>,
}

fn list_remote_refs(repo_url: &str) -> Result<RemoteRefIndex, String> {
    let out = run_git(None, &["ls-remote", "--heads", "--tags", "--", repo_url])?;
    let mut index = RemoteRefIndex::default();
    for line in out.lines() {
        let Some((_, ref_name)) = line.split_once('\t') else {
            continue;
        };
        let clean_name = ref_name.strip_suffix("^{}").unwrap_or(ref_name);
        if let Some(b) = clean_name.strip_prefix("refs/heads/") {
            index.branches.insert(b.to_string());
        } else if let Some(t) = clean_name.strip_prefix("refs/tags/") {
            index.tags.insert(t.to_string());
        }
    }
    Ok(index)
}

fn resolve_tag_variant(tags: &BTreeSet<String>, wanted: &str) -> Option<String> {
    if tags.contains(wanted) {
        return Some(wanted.to_string());
    }
    if let Some(stripped) = wanted.strip_prefix('v') {
        if tags.contains(stripped) {
            return Some(stripped.to_string());
        }
    } else {
        let with_v = format!("v{wanted}");
        if tags.contains(&with_v) {
            return Some(with_v);
        }
    }
    None
}

fn looks_like_commit_oid(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn resolve_tree_segments(
    repo_url: &str,
    segments: &[String],
) -> Result<(String, VersionPin, Option<String>), String> {
    let refs = list_remote_refs(repo_url)?;
    // Longest-prefix match cleanly resolves branches/tags that contain `/` (e.g. `feat/dark`).
    for split in (1..=segments.len()).rev() {
        let candidate = segments[..split].join("/");
        let rest = &segments[split..];
        let subpath = if rest.is_empty() {
            None
        } else {
            let rel = rest.join("/");
            validate_package_rel_path(&rel)?;
            Some(rel)
        };
        if refs.branches.contains(&candidate) {
            return Ok((candidate.clone(), VersionPin::Branch(candidate), subpath));
        }
        if let Some(tag) = resolve_tag_variant(&refs.tags, &candidate) {
            return Ok((tag.clone(), VersionPin::Tag(tag), subpath));
        }
    }

    if let Some(first) = segments.first()
        && looks_like_commit_oid(first)
    {
        let rest = &segments[1..];
        let subpath = if rest.is_empty() {
            None
        } else {
            let rel = rest.join("/");
            validate_package_rel_path(&rel)?;
            Some(rel)
        };
        return Ok((first.clone(), VersionPin::Commit(first.clone()), subpath));
    }

    Err(format!(
        "Reference '{}' was not found as a branch, tag, or commit in '{repo_url}'",
        segments.join("/")
    ))
}

/// Clones/fetches a repository at the requested ref (or HEAD) into `dest_dir`,
/// returning `(resolved_40hex_commit, version_pin)`.
pub(crate) fn checkout_git_ref(
    repo_url: &str,
    dest_dir: &Path,
    requested_ref: Option<&str>,
) -> Result<(String, VersionPin), String> {
    validate_remote_arg(repo_url, "repository URL")?;
    if let Some(r) = requested_ref {
        validate_remote_arg(r, "git reference")?;
    }

    fs::create_dir_all(dest_dir).map_err(|e| {
        format!(
            "Cannot create git checkout directory '{}': {e}",
            dest_dir.display()
        )
    })?;

    match requested_ref {
        None => {
            let dest_str = dest_dir.to_string_lossy().to_string();
            run_git(
                None,
                &[
                    "clone",
                    "--depth",
                    "1",
                    "--no-tags",
                    "--",
                    repo_url,
                    &dest_str,
                ],
            )?;
            let commit = run_git(Some(dest_dir), &["rev-parse", "HEAD"])?
                .trim()
                .to_string();
            Ok((commit, VersionPin::Latest))
        }
        Some(wanted) => {
            let refs = list_remote_refs(repo_url)?;
            let (pin, target_ref_spec) = if let Some(tag) = resolve_tag_variant(&refs.tags, wanted)
            {
                let spec = format!("refs/tags/{tag}");
                (VersionPin::Tag(tag), Some(spec))
            } else if refs.branches.contains(wanted) {
                let spec = format!("refs/heads/{wanted}");
                (VersionPin::Branch(wanted.to_string()), Some(spec))
            } else if looks_like_commit_oid(wanted) {
                (VersionPin::Commit(wanted.to_string()), None)
            } else {
                return Err(format!("Reference '{wanted}' not found in '{repo_url}'."));
            };

            run_git(Some(dest_dir), &["init", "--quiet"])?;
            run_git(Some(dest_dir), &["remote", "add", "origin", "--", repo_url])?;

            if let Some(ref_spec) = target_ref_spec {
                run_git(
                    Some(dest_dir),
                    &["fetch", "--depth", "1", "origin", &ref_spec],
                )?;
                run_git(Some(dest_dir), &["checkout", "--detach", "FETCH_HEAD"])?;
            } else {
                // First try fetching the exact commit shallowly; if the remote server
                // forbids unadvertised SHA-1 want, fetch full history cleanly.
                let shallow_ok =
                    run_git(Some(dest_dir), &["fetch", "--depth", "1", "origin", wanted]).is_ok();
                if !shallow_ok {
                    run_git(Some(dest_dir), &["fetch", "origin"])?;
                }
                run_git(Some(dest_dir), &["checkout", "--detach", wanted])?;
            }

            let resolved_commit = run_git(Some(dest_dir), &["rev-parse", "HEAD"])?
                .trim()
                .to_string();
            let final_pin = match pin {
                VersionPin::Commit(_) => VersionPin::Commit(resolved_commit.clone()),
                other => other,
            };
            Ok((resolved_commit, final_pin))
        }
    }
}

/// Scans `root_dir` (or `root_dir/subpath` if given) for Egotop packages by reading only
/// `manifest.toml` files without executing any Lua code.
pub fn discover_packages_in_dir(
    root_dir: &Path,
    subpath: Option<&str>,
) -> Result<Vec<DiscoveredPackage>, String> {
    if !root_dir.is_dir() {
        return Err(format!(
            "Source directory '{}' does not exist",
            root_dir.display()
        ));
    }

    let search_root = if let Some(sub) = subpath {
        validate_package_rel_path(sub)?;
        let candidate = root_dir.join(sub);
        if !candidate.is_dir() {
            return Err(format!(
                "Subpath '{sub}' does not exist in '{}'",
                root_dir.display()
            ));
        }
        candidate
    } else {
        root_dir.to_path_buf()
    };

    // If the target root itself is a package, treat it directly as a single package.
    let direct_manifest = search_root.join("manifest.toml");
    if direct_manifest.is_file() {
        let manifest = PackageManifest::load_from_path(&direct_manifest)?;
        let rel_path = subpath
            .map(|s| s.to_string())
            .unwrap_or_else(|| ".".to_string());
        return Ok(vec![DiscoveredPackage {
            rel_path,
            abs_dir: search_root,
            manifest,
        }]);
    }

    let mut found = Vec::new();
    let mut parse_errors = Vec::new();
    scan_packages_recursive(
        root_dir,
        &search_root,
        0,
        DEFAULT_SECURITY_LIMITS.max_dir_depth,
        &mut found,
        &mut parse_errors,
    )?;

    found.sort_by(|a, b| {
        a.manifest
            .package
            .name
            .to_ascii_lowercase()
            .cmp(&b.manifest.package.name.to_ascii_lowercase())
            .then_with(|| a.rel_path.cmp(&b.rel_path))
    });

    if found.is_empty() {
        if let Some(first_err) = parse_errors.first() {
            return Err(format!(
                "Found manifest.toml in '{}', but package metadata is invalid: {first_err}",
                search_root.display()
            ));
        }
        return Err(format!(
            "No Egotop packages found in '{}' (expected manifest.toml)",
            search_root.display()
        ));
    }

    Ok(found)
}

fn scan_packages_recursive(
    repo_root: &Path,
    current: &Path,
    depth: usize,
    max_depth: usize,
    out: &mut Vec<DiscoveredPackage>,
    errors: &mut Vec<String>,
) -> Result<(), String> {
    if depth > max_depth {
        return Ok(());
    }
    let manifest_path = current.join("manifest.toml");
    if manifest_path.is_file() {
        match PackageManifest::load_from_path(&manifest_path) {
            Ok(manifest) => {
                let rel = current
                    .strip_prefix(repo_root)
                    .unwrap_or(current)
                    .to_string_lossy()
                    .replace('\\', "/");
                let rel_path = if rel.is_empty() { ".".to_string() } else { rel };
                out.push(DiscoveredPackage {
                    rel_path,
                    abs_dir: current.to_path_buf(),
                    manifest,
                });
            }
            Err(err) => {
                errors.push(format!("{}: {err}", manifest_path.display()));
            }
        }
        return Ok(());
    }

    let mut entries: Vec<_> = fs::read_dir(current)
        .map_err(|e| format!("Cannot read '{}': {e}", current.display()))?
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        scan_packages_recursive(repo_root, &path, depth + 1, max_depth, out, errors)?;
    }
    Ok(())
}

fn extract_json_string_field(json: &str, key: &str) -> Vec<String> {
    let pattern = format!("\"{key}\"");
    let mut results = Vec::new();
    let mut rest = json;
    while let Some(pos) = rest.find(&pattern) {
        rest = &rest[pos + pattern.len()..];
        let after_colon = match rest.trim_start().strip_prefix(':') {
            Some(s) => s.trim_start(),
            None => continue,
        };
        if !after_colon.starts_with('"') {
            continue;
        }
        let mut val = String::new();
        let mut escaped = false;
        for ch in after_colon[1..].chars() {
            if escaped {
                val.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                results.push(val);
                break;
            } else {
                val.push(ch);
            }
        }
    }
    results
}

fn fetch_github_release(
    staging: &RemoteStagingDir,
    repo_url: &str,
    display_source: &str,
    owner: &str,
    repo: &str,
    tag: Option<&str>,
) -> Result<(PackageOrigin, FetchedPayload), String> {
    let api_url = match tag {
        Some(t) => format!("https://api.github.com/repos/{owner}/{repo}/releases/tags/{t}"),
        None => format!("https://api.github.com/repos/{owner}/{repo}/releases/latest"),
    };

    let mut resolved_tag = tag.map(str::to_string);
    if let Ok((json_bytes, _)) = curl_get_bytes(&api_url, 1024 * 1024)
        && let Ok(json_text) = String::from_utf8(json_bytes)
    {
        if resolved_tag.is_none() {
            resolved_tag = extract_json_string_field(&json_text, "tag_name")
                .into_iter()
                .next();
        }
        let zip_assets: Vec<String> = extract_json_string_field(&json_text, "browser_download_url")
            .into_iter()
            .filter(|u| path_ends_with_zip(u))
            .collect();
        if let Some(asset_url) = zip_assets.first() {
            let zip_path = staging.path().join("release-package.zip");
            let effective_url = curl_download_to_file(
                asset_url,
                &zip_path,
                DEFAULT_SECURITY_LIMITS.max_archive_bytes,
            )?;
            let pin = match resolved_tag {
                Some(t) => VersionPin::Tag(t),
                None => VersionPin::Latest,
            };
            return Ok((
                PackageOrigin {
                    kind: OriginKind::DirectZip,
                    source_url: effective_url,
                    display_source: Some(display_source.to_string()),
                    repository: Some(normalize_repo_url(repo_url)),
                    subpath: None,
                    version_pin: pin,
                    resolved_commit: None,
                    upstream_package_hash: None,
                    fork: None,
                },
                FetchedPayload::ZipArchive { zip_path },
            ));
        }
    }

    // Fallback when a release has no .zip asset: resolve tag via HTML redirect or git tag tree.
    let final_tag = match resolved_tag {
        Some(t) => t,
        None => {
            let latest_url = format!("{repo_url}/releases/latest");
            let (_, effective) = curl_get_bytes(&latest_url, 2 * 1024 * 1024)?;
            let clean = strip_query_and_fragment(&effective).trim_end_matches('/');
            clean
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty() && *s != "latest" && *s != "releases")
                .map(str::to_string)
                .ok_or_else(|| format!("Could not resolve latest release tag for '{repo_url}'"))?
        }
    };

    let clone_dir = staging.path().join("repo");
    let (resolved_commit, pin) = checkout_git_ref(repo_url, &clone_dir, Some(&final_tag))?;
    let discovered = discover_packages_in_dir(&clone_dir, None)?;
    Ok((
        PackageOrigin {
            kind: OriginKind::Git,
            source_url: normalize_repo_url(repo_url),
            display_source: Some(display_source.to_string()),
            repository: Some(normalize_repo_url(repo_url)),
            subpath: None,
            version_pin: pin,
            resolved_commit: Some(resolved_commit),
            upstream_package_hash: None,
            fork: None,
        },
        FetchedPayload::Directory {
            root_dir: clone_dir,
            subpath: None,
            discovered,
            require_hash_file: false,
        },
    ))
}

fn write_staged_rel_file(root: &Path, rel: &str, bytes: &[u8]) -> Result<(), String> {
    validate_package_rel_path(rel)?;
    let target = root.join(rel);
    for comp in Path::new(rel).components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(security_reject(format!(
                "Unsafe remote relative path '{rel}'"
            )));
        }
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create '{}': {e}", parent.display()))?;
    }
    fs::write(&target, bytes)
        .map_err(|e| format!("Cannot write staged file '{}': {e}", target.display()))
}

fn fetch_hosted_directory(
    staging: &RemoteStagingDir,
    base_url: &str,
    display_source: &str,
    manifest_bytes: Vec<u8>,
) -> Result<(PackageOrigin, FetchedPayload), String> {
    let manifest =
        PackageManifest::from_toml_bytes_with_limits(&manifest_bytes, &DEFAULT_SECURITY_LIMITS)?;
    check_egotop_compatibility(&manifest.egotop.min_version, CURRENT_EGOTOP_VERSION)?;

    let pkg_dir = staging.path().join("hosted");
    fs::create_dir_all(&pkg_dir).map_err(|e| {
        format!(
            "Cannot create hosted package staging directory '{}': {e}",
            pkg_dir.display()
        )
    })?;
    write_staged_rel_file(&pkg_dir, "manifest.toml", &manifest_bytes)?;

    let trimmed_base = strip_query_and_fragment(base_url).trim_end_matches('/');

    // Direct hosted packages MUST provide `hash.egotop`.
    let hash_url = format!("{trimmed_base}/{HASH_FILE_NAME}");
    let (hash_bytes, _) = curl_get_bytes(&hash_url, 1024).map_err(|e| {
        format!("Remote hosted package at '{trimmed_base}' must include {HASH_FILE_NAME}: {e}")
    })?;
    write_staged_rel_file(&pkg_dir, HASH_FILE_NAME, &hash_bytes)?;

    // Fetch entrypoint `egotop.lua` and inspect lexically (zero Lua executed).
    let lua_url = format!("{trimmed_base}/egotop.lua");
    let (lua_bytes, _) = curl_get_bytes(&lua_url, DEFAULT_SECURITY_LIMITS.max_file_bytes)?;
    let violations = audit_lua_bytes("egotop.lua", &lua_bytes);
    if !violations.is_empty() {
        crate::packages::SecurityAuditReport {
            violations,
            ..Default::default()
        }
        .into_result()?;
    }
    write_staged_rel_file(&pkg_dir, "egotop.lua", &lua_bytes)?;

    let lua_text = String::from_utf8(lua_bytes)
        .map_err(|_| security_reject("Remote egotop.lua is not valid UTF-8"))?;

    // Recursively mirror relative assets referenced lexically in `egotop.lua` and its modules.
    let mut visited = BTreeSet::new();
    visited.insert("manifest.toml".to_string());
    visited.insert(HASH_FILE_NAME.to_string());
    visited.insert("egotop.lua".to_string());

    let mut queue: VecDeque<String> = extract_candidate_resource_paths(&lua_text).into();
    let mut total_bytes = (manifest_bytes.len() + hash_bytes.len()) as u64;

    while let Some(rel) = queue.pop_front() {
        if !visited.insert(rel.clone()) {
            continue;
        }
        if visited.len() > DEFAULT_SECURITY_LIMITS.max_file_count {
            return Err(security_reject(format!(
                "Remote package exceeds maximum allowed file count ({})",
                DEFAULT_SECURITY_LIMITS.max_file_count
            )));
        }
        let asset_url = format!("{trimmed_base}/{rel}");
        if let Ok((bytes, _)) = curl_get_bytes(&asset_url, DEFAULT_SECURITY_LIMITS.max_file_bytes) {
            total_bytes = total_bytes.saturating_add(bytes.len() as u64);
            if total_bytes > DEFAULT_SECURITY_LIMITS.max_uncompressed_bytes {
                return Err(security_reject(format!(
                    "Remote package exceeds maximum allowed total size ({} bytes)",
                    DEFAULT_SECURITY_LIMITS.max_uncompressed_bytes
                )));
            }
            if rel.ends_with(".lua") {
                let v = audit_lua_bytes(&rel, &bytes);
                if !v.is_empty() {
                    crate::packages::SecurityAuditReport {
                        violations: v,
                        ..Default::default()
                    }
                    .into_result()?;
                }
                if let Ok(text) = std::str::from_utf8(&bytes) {
                    for next_rel in extract_candidate_resource_paths(text) {
                        if !visited.contains(&next_rel) {
                            queue.push_back(next_rel);
                        }
                    }
                }
            }
            write_staged_rel_file(&pkg_dir, &rel, &bytes)?;
        }
    }

    let discovered = discover_packages_in_dir(&pkg_dir, None)?;
    Ok((
        PackageOrigin {
            kind: OriginKind::DirectHosted,
            source_url: trimmed_base.to_string(),
            display_source: Some(display_source.to_string()),
            repository: None,
            subpath: None,
            version_pin: VersionPin::Latest,
            resolved_commit: None,
            upstream_package_hash: None,
            fork: None,
        },
        FetchedPayload::Directory {
            root_dir: pkg_dir,
            subpath: None,
            discovered,
            require_hash_file: true,
        },
    ))
}

/// Fetches a remote target (GitHub, generic Git, direct ZIP URL, or hosted directory URL)
/// into an isolated RAII workspace and discovers its packages without executing any Lua.
pub fn fetch_remote_source(
    raw: &str,
    rev_override: Option<&str>,
) -> Result<FetchedRemoteSource, String> {
    let parsed = parse_remote_source(raw, rev_override)?;
    let staging = RemoteStagingDir::create("egotop-remote")?;

    match parsed {
        ParsedRemoteSource::GitRepo {
            repo_url,
            display_source,
            requested_ref,
            tree_segments,
            subpath,
        } => {
            let (effective_ref, subpath_resolved) = if !tree_segments.is_empty() {
                let (tree_ref, _pin, tree_subpath) =
                    resolve_tree_segments(&repo_url, &tree_segments)?;
                (
                    Some(requested_ref.unwrap_or(tree_ref)),
                    subpath.or(tree_subpath),
                )
            } else {
                (requested_ref, subpath)
            };

            let clone_dir = staging.path().join("repo");
            let (resolved_commit, pin) =
                checkout_git_ref(&repo_url, &clone_dir, effective_ref.as_deref())?;
            let discovered = discover_packages_in_dir(&clone_dir, subpath_resolved.as_deref())?;
            let canon_repo = normalize_repo_url(&repo_url);

            Ok(FetchedRemoteSource {
                _staging: staging,
                origin_template: PackageOrigin {
                    kind: OriginKind::Git,
                    source_url: canon_repo.clone(),
                    display_source: Some(display_source),
                    repository: Some(canon_repo),
                    subpath: subpath_resolved.clone(),
                    version_pin: pin,
                    resolved_commit: Some(resolved_commit),
                    upstream_package_hash: None,
                    fork: None,
                },
                payload: FetchedPayload::Directory {
                    root_dir: clone_dir,
                    subpath: subpath_resolved,
                    discovered,
                    require_hash_file: false,
                },
            })
        }
        ParsedRemoteSource::GitHubRelease {
            repo_url,
            display_source,
            owner,
            repo,
            tag,
        } => {
            let (origin_template, payload) = fetch_github_release(
                &staging,
                &repo_url,
                &display_source,
                &owner,
                &repo,
                tag.as_deref(),
            )?;
            Ok(FetchedRemoteSource {
                _staging: staging,
                origin_template,
                payload,
            })
        }
        ParsedRemoteSource::DirectZip {
            url,
            display_source,
        } => {
            let zip_path = staging.path().join("package.zip");
            let effective_url =
                curl_download_to_file(&url, &zip_path, DEFAULT_SECURITY_LIMITS.max_archive_bytes)?;
            Ok(FetchedRemoteSource {
                _staging: staging,
                origin_template: PackageOrigin {
                    kind: OriginKind::DirectZip,
                    source_url: effective_url,
                    display_source: Some(display_source),
                    repository: None,
                    subpath: None,
                    version_pin: VersionPin::Latest,
                    resolved_commit: None,
                    upstream_package_hash: None,
                    fork: None,
                },
                payload: FetchedPayload::ZipArchive { zip_path },
            })
        }
        ParsedRemoteSource::DirectHttpOrGit {
            url,
            display_source,
            requested_ref,
        } => {
            if requested_ref.is_some() {
                let clone_dir = staging.path().join("repo");
                let (resolved_commit, pin) =
                    checkout_git_ref(&url, &clone_dir, requested_ref.as_deref())?;
                let discovered = discover_packages_in_dir(&clone_dir, None)?;
                let canon_repo = normalize_repo_url(&url);
                return Ok(FetchedRemoteSource {
                    _staging: staging,
                    origin_template: PackageOrigin {
                        kind: OriginKind::Git,
                        source_url: canon_repo.clone(),
                        display_source: Some(display_source),
                        repository: Some(canon_repo),
                        subpath: None,
                        version_pin: pin,
                        resolved_commit: Some(resolved_commit),
                        upstream_package_hash: None,
                        fork: None,
                    },
                    payload: FetchedPayload::Directory {
                        root_dir: clone_dir,
                        subpath: None,
                        discovered,
                        require_hash_file: false,
                    },
                });
            }

            // Probe 1: direct hosted package directory (`<url>/manifest.toml`).
            let trimmed_base = strip_query_and_fragment(&url).trim_end_matches('/');
            let manifest_probe_url = format!("{trimmed_base}/manifest.toml");
            if let Ok((bytes, _)) = curl_get_bytes(
                &manifest_probe_url,
                DEFAULT_SECURITY_LIMITS.max_manifest_bytes,
            ) && PackageManifest::from_toml_bytes_with_limits(&bytes, &DEFAULT_SECURITY_LIMITS)
                .is_ok()
            {
                let (origin_template, payload) =
                    fetch_hosted_directory(&staging, trimmed_base, &display_source, bytes)?;
                return Ok(FetchedRemoteSource {
                    _staging: staging,
                    origin_template,
                    payload,
                });
            }

            // Probe 2: direct URL returning a ZIP payload directly (e.g. redirect/endpoint without .zip suffix).
            let dl_path = staging.path().join("probe.bin");
            if let Ok(effective_url) =
                curl_download_to_file(&url, &dl_path, DEFAULT_SECURITY_LIMITS.max_archive_bytes)
                && let Ok(prefix) = fs::read(&dl_path)
                && prefix.starts_with(b"PK\x03\x04")
            {
                return Ok(FetchedRemoteSource {
                    _staging: staging,
                    origin_template: PackageOrigin {
                        kind: OriginKind::DirectZip,
                        source_url: effective_url,
                        display_source: Some(display_source),
                        repository: None,
                        subpath: None,
                        version_pin: VersionPin::Latest,
                        resolved_commit: None,
                        upstream_package_hash: None,
                        fork: None,
                    },
                    payload: FetchedPayload::ZipArchive { zip_path: dl_path },
                });
            }
            let _ = fs::remove_file(&dl_path);

            // Probe 3: generic smart-HTTP Git repository (e.g. GitLab / Codeberg / Gitea without `.git`).
            if run_git(None, &["ls-remote", "--exit-code", "--", &url, "HEAD"]).is_ok() {
                let clone_dir = staging.path().join("repo");
                let (resolved_commit, pin) = checkout_git_ref(&url, &clone_dir, None)?;
                let discovered = discover_packages_in_dir(&clone_dir, None)?;
                let canon_repo = normalize_repo_url(&url);
                return Ok(FetchedRemoteSource {
                    _staging: staging,
                    origin_template: PackageOrigin {
                        kind: OriginKind::Git,
                        source_url: canon_repo.clone(),
                        display_source: Some(display_source),
                        repository: Some(canon_repo),
                        subpath: None,
                        version_pin: pin,
                        resolved_commit: Some(resolved_commit),
                        upstream_package_hash: None,
                        fork: None,
                    },
                    payload: FetchedPayload::Directory {
                        root_dir: clone_dir,
                        subpath: None,
                        discovered,
                        require_hash_file: false,
                    },
                });
            }

            Err(format!(
                "Could not identify '{display_source}' as a valid Egotop package ZIP, hosted package directory (manifest.toml), or Git repository"
            ))
        }
    }
}
