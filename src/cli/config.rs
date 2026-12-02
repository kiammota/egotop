use crate::animation::AnimationCatalog;
use crate::cli::target::{config_not_found_message, resolve_config_source};
use crate::cli::ui::{CliLogger, writeln_stderr, writeln_stdout, write_stdout};
use crate::config::{Config, load_all_themes, load_from_path, paths};
use crate::packages::{
    ActiveProfileContext, PackagePaths, ProfileResolution, activate_configuration,
    deactivate_to_original, inspect_local_modifications, list_installed_configs,
    resolve_installed_config, short_identity,
};
use crate::runtime::pipeline::builtin_themes_lookup;
use crate::runtime::{
    Diagnostic, DiagnosticSeverity, ResourceKind, ResourceRegistry, ValidationContext,
    parse_resource, validate_schema, validate_semantics,
};
use anyhow::{Context, Result};
use clap::Args;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

#[derive(Debug, Args)]
pub struct ConfigArgs {
    /// Configuration name/identity to activate, or built-in action: show | path | validate | off
    pub target: Option<String>,
}

pub fn resolve_config_path(override_path: Option<&Path>) -> PathBuf {
    let pkg_paths = PackagePaths::default_paths();
    let active = resolve_config_source(
        &pkg_paths,
        override_path.map(|p| p.to_string_lossy().into_owned()).as_deref(),
    );
    match active {
        Ok(ctx) => ctx.config_path().to_path_buf(),
        Err(_) => override_path.map(Path::to_path_buf).unwrap_or_else(paths::main_lua_path),
    }
}

pub fn handle(args: ConfigArgs, config_override: Option<&Path>) -> Result<i32> {
    let ui = CliLogger::detect();
    let cfg_str = config_override.map(|p| p.to_string_lossy().into_owned());
    match args.target.as_deref() {
        None => list_command(&ui),
        Some("show") => show_command(&ui, cfg_str.as_deref()),
        Some("path") => path_command(&ui, cfg_str.as_deref()),
        Some("validate") => validate_command_with(&ui, cfg_str.as_deref()),
        Some("off") | Some("original") => activate_command(&ui, "original"),
        Some(target) => activate_command(&ui, target),
    }
}

/// Lists installed configurations:
/// - With `-q`: one configuration name per line (both TTY and non-TTY).
/// - Outside TTY: `NAME VERSION` separated by a space, without markers (pacman -Q style).
/// - Inside TTY: readable table with `original`, active indicator, and `[EDITED]` badges.
pub fn list_command(ui: &CliLogger) -> Result<i32> {
    let pkg_paths = PackagePaths::default_paths();
    let (records, active_identity) = match list_installed_configs(&pkg_paths) {
        Ok(res) => res,
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
    };

    let is_tty = std::io::stdout().is_terminal();

    if ui.is_quiet() {
        for rec in &records {
            if !writeln_stdout(&rec.name)? {
                return Ok(0);
            }
        }
        return Ok(0);
    }

    if !is_tty {
        for rec in &records {
            if !writeln_stdout(&format!("{} {}", rec.name, rec.version))? {
                return Ok(0);
            }
        }
        return Ok(0);
    }

    if ui.color_enabled() {
        if !writeln_stdout("\n  \x1b[1;36mEGOTOP CONFIGURATIONS\x1b[0m\n")? {
            return Ok(0);
        }
    } else if !writeln_stdout("\n  EGOTOP CONFIGURATIONS\n")? {
        return Ok(0);
    }

    let active_label = match &active_identity {
        Some(hash) => records
            .iter()
            .find(|r| r.identity_hash == *hash)
            .map(|r| {
                let pkg_dir = pkg_paths.configs_dir.join(&r.dir_name);
                let edited = inspect_local_modifications(&pkg_dir, Some(r))
                    .map(|s| s.is_edited)
                    .unwrap_or(false);
                if edited {
                    format!(
                        "{}@{} [EDITED] ({})",
                        r.name,
                        r.version,
                        short_identity(hash)
                    )
                } else {
                    format!("{}@{} ({})", r.name, r.version, short_identity(hash))
                }
            })
            .unwrap_or_else(|| "original".to_string()),
        None => "original".to_string(),
    };

    if !writeln_stdout(&format!(
        "  {:<22} {:<12} {:<10} {:<14} STATUS",
        "NAME", "AUTHOR", "VERSION", "IDENTITY"
    ))? {
        return Ok(0);
    }
    let orig_status = if active_identity.is_none() {
        "active"
    } else {
        "original"
    };
    if !writeln_stdout(&format!(
        "  {:<22} {:<12} {:<10} {:<14} {}",
        "original",
        "-",
        env!("CARGO_PKG_VERSION"),
        "-",
        orig_status
    ))? {
        return Ok(0);
    }

    for rec in &records {
        let pkg_dir = pkg_paths.configs_dir.join(&rec.dir_name);
        let edited = inspect_local_modifications(&pkg_dir, Some(rec))
            .map(|s| s.is_edited)
            .unwrap_or(false);
        let display_name = if edited {
            format!("{} [EDITED]", rec.name)
        } else {
            rec.name.clone()
        };
        let is_active = active_identity.as_deref() == Some(rec.identity_hash.as_str());
        let status = match (is_active, edited) {
            (true, true) => "active (EDITED)",
            (true, false) => "active",
            (false, true) => "installed (EDITED)",
            (false, false) => "installed",
        };
        if !writeln_stdout(&format!(
            "  {:<22} {:<12} {:<10} {:<14} {}",
            display_name,
            rec.author,
            rec.version,
            short_identity(&rec.identity_hash),
            status
        ))? {
            return Ok(0);
        }
    }

    if !writeln_stdout(&format!("\n  Active: {active_label}"))? {
        return Ok(0);
    }
    let _ = writeln_stdout(&format!(
        "  {} external configuration(s) installed.\n",
        records.len()
    ))?;
    Ok(0)
}

pub fn activate_command(ui: &CliLogger, target: &str) -> Result<i32> {
    let pkg_paths = PackagePaths::default_paths();

    if target.eq_ignore_ascii_case("original") {
        return match deactivate_to_original(&pkg_paths) {
            Ok(ctx) => {
                ui.step_ok("Restored original user configuration.");
                ui.note(&format!("Active config: {}", ctx.config_path().display()));
                let _ = writeln_stdout("original")?;
                Ok(0)
            }
            Err(err) => {
                ui.error(&err);
                Ok(1)
            }
        };
    }

    match resolve_installed_config(&pkg_paths, target) {
        Ok(ProfileResolution::NotFound(_)) => {
            ui.error(&config_not_found_message(target));
            return Ok(1);
        }
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
        Ok(_) => {}
    }

    match activate_configuration(&pkg_paths, target) {
        Ok(ctx) => {
            ui.step_ok(&format!("Activated configuration: {}", ctx.display_label()));
            ui.note(&format!("Isolated root: {}", ctx.resource_root().display()));
            let _ = writeln_stdout(&ctx.display_label())?;
            Ok(0)
        }
        Err(err) => {
            ui.error(&err);
            Ok(1)
        }
    }
}

struct ResourceRootGuard {
    previous: Option<PathBuf>,
}

impl ResourceRootGuard {
    fn enter(profile: &ActiveProfileContext) -> Self {
        let previous = paths::active_resource_root_override();
        match profile {
            ActiveProfileContext::External { package_dir, .. } => {
                paths::set_active_resource_root(Some(package_dir.clone()));
            }
            ActiveProfileContext::Original { resource_root, .. } => {
                if *resource_root != paths::original_root_path() {
                    paths::set_active_resource_root(Some(resource_root.clone()));
                } else {
                    paths::set_active_resource_root(None);
                }
            }
        }
        Self { previous }
    }
}

impl Drop for ResourceRootGuard {
    fn drop(&mut self) {
        paths::set_active_resource_root(self.previous.take());
    }
}

pub fn show_command(ui: &CliLogger, config_arg: Option<&str>) -> Result<i32> {
    let pkg_paths = PackagePaths::default_paths();
    let profile = match resolve_config_source(&pkg_paths, config_arg) {
        Ok(p) => p,
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
    };
    let _guard = ResourceRootGuard::enter(&profile);
    let path = profile.config_path();
    let cfg = if path.exists() {
        load_from_path(path)?
    } else {
        ui.step_warn(&format!(
            "'{}' does not exist yet; showing built-in defaults.",
            path.display()
        ));
        Config::default()
    };

    let serialized = crate::lua::serialize_config_to_lua(&cfg)
        .map_err(anyhow::Error::msg)
        .context("failed to serialize Lua configuration")?;
    let _ = write_stdout(&serialized)?;
    Ok(0)
}

pub fn path_command(ui: &CliLogger, config_arg: Option<&str>) -> Result<i32> {
    let pkg_paths = PackagePaths::default_paths();
    let profile = match resolve_config_source(&pkg_paths, config_arg) {
        Ok(p) => p,
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
    };
    let _ = writeln_stdout(&profile.config_path().display().to_string())?;
    Ok(0)
}

pub fn validate_command(config_override: Option<&Path>) -> Result<i32> {
    let ui = CliLogger::detect();
    let cfg_str = config_override.map(|p| p.to_string_lossy().into_owned());
    validate_command_with(&ui, cfg_str.as_deref())
}

pub fn validate_command_with(ui: &CliLogger, config_arg: Option<&str>) -> Result<i32> {
    let pkg_paths = PackagePaths::default_paths();
    let profile = match resolve_config_source(&pkg_paths, config_arg) {
        Ok(p) => p,
        Err(err) => {
            ui.error(&err);
            return Ok(1);
        }
    };
    let _guard = ResourceRootGuard::enter(&profile);
    let path = profile.config_path();

    if !path.exists() {
        ui.error(&format!(
            "validation failed: configuration file '{}' does not exist.",
            path.display()
        ));
        return Ok(1);
    }

    let diagnostics = validate_config_file(path)?;
    let errors: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .collect();
    let warnings: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .collect();

    if errors.is_empty() {
        if !ui.is_quiet() {
            for w in &warnings {
                writeln_stderr(&format!("  [WARN] {}: {}", w.code, w.message));
            }
            let _ = writeln_stdout(&format!(
                "Configuration OK: '{}' is valid ({} warning(s)).",
                path.display(),
                warnings.len()
            ))?;
        }
        Ok(0)
    } else {
        ui.error(&format!(
            "validation failed for '{}' ({} error(s), {} warning(s)):",
            path.display(),
            errors.len(),
            warnings.len()
        ));
        for d in diagnostics {
            writeln_stderr(&format!(
                "  [{}] {}: {}",
                d.severity.label(),
                d.code,
                d.message
            ));
            if let Some(s) = d.suggestion {
                writeln_stderr(&format!("         suggestion: {s}"));
            }
        }
        Ok(1)
    }
}

pub fn validate_config_file(path: &Path) -> Result<Vec<Diagnostic>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read configuration '{}'", path.display()))?;

    let mut themes = builtin_themes_lookup();
    for (k, v) in load_all_themes() {
        themes.insert(k, v);
    }
    let animations = AnimationCatalog::load();
    let mut custom_fonts = std::collections::BTreeSet::new();
    if let Ok(entries) = fs::read_dir(paths::fonts_path()) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("flf")
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            {
                custom_fonts.insert(stem.to_ascii_lowercase());
            }
        }
    }
    let registry = ResourceRegistry::new();
    let vctx = ValidationContext {
        themes: &themes,
        animations: &animations,
        fonts: &custom_fonts,
        registry: &registry,
    };

    match parse_resource(ResourceKind::ApplicationConfig, "egotop", path, raw) {
        Ok(parsed) => {
            let mut diags = validate_schema(&parsed);
            diags.extend(validate_semantics(&parsed, &vctx));
            Ok(diags)
        }
        Err(diags) => Ok(diags),
    }
}
