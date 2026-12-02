use crate::lua::builtins::find_builtin_source;
use crate::ui::fonts::available_fonts;
use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::Path;

/// Result of analyzing an `egotop.lua` configuration for its real dependencies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveredResources {
    /// Relative paths (forward-slash normalized) of local files to include in the ZIP package.
    /// Always includes `"egotop.lua"` and any referenced local themes, animations, effects,
    /// fonts, or panels, while excluding caches, logs, temporary files, and unused resources.
    pub local_files: Vec<String>,
    /// Official built-in Egotop resources referenced by the configuration (declared in
    /// `[dependencies].official` instead of duplicating official assets into the ZIP).
    pub official_dependencies: Vec<String>,
}

/// Discovers only the resources actually referenced by `egotop.lua` (and transitively by
/// referenced local Lua modules), preserving relative directory hierarchy.
pub fn discover_configuration_resources(
    source_root: &Path,
    egotop_lua_path: &Path,
) -> Result<DiscoveredResources, String> {
    let main_lua = fs::read_to_string(egotop_lua_path).map_err(|e| {
        format!(
            "Cannot read main Lua configuration '{}': {e}",
            egotop_lua_path.display()
        )
    })?;

    let mut local_files = BTreeSet::new();
    let mut official_deps = BTreeSet::new();
    let mut queue = VecDeque::new();
    let mut visited_lua = BTreeSet::new();

    local_files.insert("egotop.lua".to_string());
    queue.push_back(("egotop.lua".to_string(), main_lua));

    while let Some((current_rel, source)) = queue.pop_front() {
        if !visited_lua.insert(current_rel) {
            continue;
        }

        // 1. Discover `require("...")` module references.
        for mod_name in extract_lua_string_calls(&source, "require") {
            resolve_lua_module(
                source_root,
                &mod_name,
                &mut local_files,
                &mut official_deps,
                &mut queue,
            );
        }

        // 2. Discover `egotop.canvas("...")` script references.
        for script_name in extract_lua_string_calls(&source, "egotop.canvas") {
            resolve_named_script(
                source_root,
                &script_name,
                &mut local_files,
                &mut official_deps,
                &mut queue,
            );
        }

        // 3. Discover key = "value" assignments for themes, scripts, startup_animation, fonts.
        for val in extract_lua_key_strings(&source, "script") {
            resolve_named_script(
                source_root,
                &val,
                &mut local_files,
                &mut official_deps,
                &mut queue,
            );
        }
        for val in extract_lua_key_strings(&source, "theme") {
            resolve_prefixed_module(
                source_root,
                "themes",
                &val,
                &mut local_files,
                &mut official_deps,
                &mut queue,
            );
        }
        for val in extract_lua_key_strings(&source, "startup_animation") {
            if !val.eq_ignore_ascii_case("none") {
                resolve_prefixed_module(
                    source_root,
                    "animations",
                    &val,
                    &mut local_files,
                    &mut official_deps,
                    &mut queue,
                );
            }
        }
        for key in ["font", "logo_font"] {
            for font_name in extract_lua_key_strings(&source, key) {
                resolve_font_resource(
                    source_root,
                    &font_name,
                    &mut local_files,
                    &mut official_deps,
                );
            }
        }
    }

    Ok(DiscoveredResources {
        local_files: local_files.into_iter().collect(),
        official_dependencies: official_deps.into_iter().collect(),
    })
}

/// Lexically extracts candidate relative asset/module paths referenced in a Lua file
/// without touching the filesystem or executing Lua. Used when mirroring remote hosted directories.
pub fn extract_candidate_resource_paths(source: &str) -> Vec<String> {
    let mut candidates = BTreeSet::new();

    for mod_name in extract_lua_string_calls(source, "require") {
        let trimmed = mod_name.trim();
        if !trimmed.is_empty() && !trimmed.contains("..") {
            let rel = format!("{}.lua", trimmed.replace('.', "/"));
            if !is_excluded_rel_path(&rel) {
                candidates.insert(rel);
            }
        }
    }

    for script_name in extract_lua_string_calls(source, "egotop.canvas")
        .into_iter()
        .chain(extract_lua_key_strings(source, "script"))
    {
        let trimmed = script_name.trim();
        if trimmed.is_empty() || trimmed.contains("..") {
            continue;
        }
        if trimmed.contains('.') {
            let rel = format!("{}.lua", trimmed.replace('.', "/"));
            if !is_excluded_rel_path(&rel) {
                candidates.insert(rel);
            }
        } else {
            for prefix in ["effects", "animations"] {
                let rel = format!("{prefix}/{trimmed}.lua");
                if !is_excluded_rel_path(&rel) {
                    candidates.insert(rel);
                }
            }
        }
    }

    for (key, prefix) in [("theme", "themes"), ("startup_animation", "animations")] {
        for val in extract_lua_key_strings(source, key) {
            let trimmed = val.trim();
            if trimmed.is_empty()
                || (key == "startup_animation" && trimmed.eq_ignore_ascii_case("none"))
                || trimmed.contains("..")
            {
                continue;
            }
            let slug = trimmed.to_ascii_lowercase().replace('-', "_");
            let mod_name = if slug.starts_with(&format!("{prefix}.")) {
                slug
            } else {
                format!("{prefix}.{slug}")
            };
            let rel = format!("{}.lua", mod_name.replace('.', "/"));
            if !is_excluded_rel_path(&rel) {
                candidates.insert(rel);
            }
        }
    }

    for key in ["font", "logo_font"] {
        for font_name in extract_lua_key_strings(source, key) {
            let trimmed = font_name.trim();
            if trimmed.is_empty() || trimmed.contains("..") {
                continue;
            }
            let slug = trimmed.to_ascii_lowercase().replace([' ', '-'], "_");
            for ext in ["flf", "lua"] {
                let rel = format!("fonts/{slug}.{ext}");
                if !is_excluded_rel_path(&rel) {
                    candidates.insert(rel);
                }
            }
        }
    }

    candidates.into_iter().collect()
}

fn resolve_lua_module(
    source_root: &Path,
    mod_name: &str,
    local_files: &mut BTreeSet<String>,
    official_deps: &mut BTreeSet<String>,
    queue: &mut VecDeque<(String, String)>,
) {
    let trimmed = mod_name.trim();
    if trimmed.is_empty() || trimmed.contains("..") {
        return;
    }
    let rel_path = format!("{}.lua", trimmed.replace('.', "/"));
    if is_excluded_rel_path(&rel_path) {
        return;
    }

    let candidate = source_root.join(&rel_path);
    if candidate.is_file() {
        if let Ok(content) = fs::read_to_string(&candidate) {
            // Avoid duplicating an official built-in resource if the local file is byte-identical
            // to the embedded official module; declare it as an official dependency instead.
            if let Some(builtin_src) = find_builtin_source(trimmed)
                && normalize_newlines(&content) == normalize_newlines(builtin_src)
            {
                official_deps.insert(trimmed.to_string());
                return;
            }
            local_files.insert(rel_path.clone());
            queue.push_back((rel_path, content));
        }
    } else if find_builtin_source(trimmed).is_some() {
        official_deps.insert(trimmed.to_string());
    }
}

fn resolve_named_script(
    source_root: &Path,
    script_name: &str,
    local_files: &mut BTreeSet<String>,
    official_deps: &mut BTreeSet<String>,
    queue: &mut VecDeque<(String, String)>,
) {
    let trimmed = script_name.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed.contains('.') {
        resolve_lua_module(source_root, trimmed, local_files, official_deps, queue);
        return;
    }
    for prefix in ["effects", "animations"] {
        let mod_name = format!("{prefix}.{trimmed}");
        let rel = format!("{prefix}/{trimmed}.lua");
        if source_root.join(&rel).is_file() || find_builtin_source(&mod_name).is_some() {
            resolve_lua_module(source_root, &mod_name, local_files, official_deps, queue);
            return;
        }
    }
}

fn resolve_prefixed_module(
    source_root: &Path,
    prefix: &str,
    name: &str,
    local_files: &mut BTreeSet<String>,
    official_deps: &mut BTreeSet<String>,
    queue: &mut VecDeque<(String, String)>,
) {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return;
    }
    let slug = trimmed.to_ascii_lowercase().replace('-', "_");
    let mod_name = if slug.starts_with(&format!("{prefix}.")) {
        slug
    } else {
        format!("{prefix}.{slug}")
    };
    resolve_lua_module(source_root, &mod_name, local_files, official_deps, queue);
}

fn resolve_font_resource(
    source_root: &Path,
    font_name: &str,
    local_files: &mut BTreeSet<String>,
    official_deps: &mut BTreeSet<String>,
) {
    let trimmed = font_name.trim();
    if trimmed.is_empty() {
        return;
    }
    let slug = trimmed.to_ascii_lowercase().replace([' ', '-'], "_");
    let flf_rel = format!("fonts/{slug}.flf");
    if !is_excluded_rel_path(&flf_rel) && source_root.join(&flf_rel).is_file() {
        local_files.insert(flf_rel);
        return;
    }
    let lua_rel = format!("fonts/{slug}.lua");
    if !is_excluded_rel_path(&lua_rel)
        && source_root.join(&lua_rel).is_file()
        && let Ok(content) = fs::read_to_string(source_root.join(&lua_rel))
    {
        let mod_name = format!("fonts.{slug}");
        if let Some(builtin_src) = find_builtin_source(&mod_name)
            && normalize_newlines(&content) == normalize_newlines(builtin_src)
        {
            official_deps.insert(mod_name);
            return;
        }
        local_files.insert(lua_rel);
        return;
    }
    if available_fonts()
        .iter()
        .any(|f| f.eq_ignore_ascii_case(trimmed))
    {
        official_deps.insert(format!("fonts.{slug}"));
    }
}

/// Returns true for paths that must never be packaged (caches, logs, temp files, VCS, etc.).
pub fn is_excluded_rel_path(rel: &str) -> bool {
    let low = rel.replace('\\', "/").to_ascii_lowercase();
    let excluded_prefixes = [
        ".git/",
        "target/",
        "cache/",
        "logs/",
        "configs/",
        "packages/",
        "tmp/",
        ".cache/",
    ];
    if excluded_prefixes.iter().any(|p| low.starts_with(p)) {
        return true;
    }
    let excluded_suffixes = [".tmp", ".log", ".bak", ".swp", ".orig", ".rej", ".ds_store"];
    if excluded_suffixes.iter().any(|s| low.ends_with(s)) {
        return true;
    }
    low == "registry.toml" || low == "manifest.toml"
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// Extracts string literal arguments from simple Lua calls like `require("themes.matrix")`.
fn extract_lua_string_calls(source: &str, fn_name: &str) -> Vec<String> {
    let mut results = Vec::new();
    for line in source.lines() {
        let code = strip_lua_line_comment(line);
        let mut rest = code;
        while let Some(idx) = rest.find(fn_name) {
            let after = &rest[idx + fn_name.len()..];
            let trimmed = after.trim_start();
            let candidate = trimmed
                .strip_prefix('(')
                .map(str::trim_start)
                .unwrap_or(trimmed);
            if let Some((lit, tail)) = parse_lua_quoted_string(candidate) {
                results.push(lit);
                rest = tail;
            } else {
                rest = after;
            }
        }
    }
    results
}

/// Extracts string literals assigned to a Lua table key like `script = "delorean"`.
fn extract_lua_key_strings(source: &str, key: &str) -> Vec<String> {
    let mut results = Vec::new();
    for line in source.lines() {
        let code = strip_lua_line_comment(line);
        let mut rest = code;
        while let Some(idx) = rest.find(key) {
            let before_ok = idx == 0
                || !rest[..idx]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            let after = &rest[idx + key.len()..];
            if before_ok
                && let Some(after_eq) = after.trim_start().strip_prefix('=')
                && !after_eq.starts_with('=')
                && let Some((lit, tail)) = parse_lua_quoted_string(after_eq.trim_start())
            {
                results.push(lit);
                rest = tail;
                continue;
            }
            rest = after;
        }
    }
    results
}

fn strip_lua_line_comment(line: &str) -> &str {
    // Respect quotes so "--" inside a string literal is not treated as a comment.
    let bytes = line.as_bytes();
    let mut in_quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            in_quote = Some(b);
        } else if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn parse_lua_quoted_string(input: &str) -> Option<(String, &str)> {
    let quote = input.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut out = String::new();
    let chars = input[1..].char_indices();
    let mut escaped = false;
    for (idx, ch) in chars {
        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            return Some((out, &input[1 + idx + 1..]));
        }
        out.push(ch);
    }
    None
}
