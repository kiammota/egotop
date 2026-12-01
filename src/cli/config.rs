use crate::animation::AnimationCatalog;
use crate::cli::ui::CliLogger;
use crate::config::{Config, default_config_path, load_all_themes, load_from_path, paths};
use crate::packages::{
    PackagePaths, activate_configuration, deactivate_to_original, inspect_local_modifications,
    list_installed_configs, resolve_active_profile, short_identity,
};
use crate::runtime::pipeline::builtin_themes_lookup;
use crate::runtime::{
    Diagnostic, DiagnosticSeverity, ResourceKind, ResourceRegistry, ValidationContext,
    parse_resource, validate_schema, validate_semantics,
};
use anyhow::{Context, Result};
use clap::Args;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Args)]
pub struct ConfigArgs {
    /// Configuration name/identity to activate, or built-in action: show | path | validate | off
    pub target: Option<String>,
}

pub fn resolve_config_path(override_path: Option<&Path>) -> PathBuf {
    if let Some(p) = override_path {
        return p.to_path_buf();
    }
    let pkg_paths = PackagePaths::default_paths();
    let active = resolve_active_profile(&pkg_paths);
    let active_path = active.config_path().to_path_buf();
    if active_path.exists() {
        active_path
    } else {
        default_config_path()
    }
}

pub fn handle(args: ConfigArgs, config_override: Option<&Path>) -> Result<i32> {
    match args.target.as_deref() {
        None => list_command(),
        Some("show") => show_command(config_override),
        Some("path") => path_command(config_override),
        Some("validate") => validate_command(config_override),
        Some("off") | Some("original") => restore_original_command(),
        Some(target) => activate_command(target),
    }
}

fn list_command() -> Result<i32> {
    let ui = CliLogger::detect();
    let pkg_paths = PackagePaths::default_paths();
    let (records, active_identity) = match list_installed_configs(&pkg_paths) {
        Ok(res) => res,
        Err(err) => {
            ui.step_err(&err);
            return Ok(1);
        }
    };

    ui.header("EGOTOP CONFIGURATIONS");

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

    println!(
        "  {:<22} {:<12} {:<10} {:<14} {}",
        "NAME", "AUTHOR", "VERSION", "IDENTITY", "STATUS"
    );
    let orig_status = if active_identity.is_none() {
        "active"
    } else {
        "original"
    };
    println!(
        "  {:<22} {:<12} {:<10} {:<14} {}",
        "original",
        "-",
        env!("CARGO_PKG_VERSION"),
        "-",
        orig_status
    );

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
        println!(
            "  {:<22} {:<12} {:<10} {:<14} {}",
            display_name,
            rec.author,
            rec.version,
            short_identity(&rec.identity_hash),
            status
        );
    }

    println!("\n  Active: {active_label}");
    println!("  {} external configuration(s) installed.\n", records.len());
    Ok(0)
}

fn activate_command(target: &str) -> Result<i32> {
    let ui = CliLogger::detect();
    let pkg_paths = PackagePaths::default_paths();

    match activate_configuration(&pkg_paths, target) {
        Ok(ctx) => {
            ui.step_ok(&format!("Activated configuration: {}", ctx.display_label()));
            ui.note(&format!("Isolated root: {}", ctx.resource_root().display()));
            Ok(0)
        }
        Err(err) => {
            ui.step_err(&err);
            Ok(1)
        }
    }
}

fn restore_original_command() -> Result<i32> {
    let ui = CliLogger::detect();
    let pkg_paths = PackagePaths::default_paths();
    match deactivate_to_original(&pkg_paths) {
        Ok(ctx) => {
            ui.step_ok("Restored original user configuration.");
            ui.note(&format!("Active config: {}", ctx.config_path().display()));
            Ok(0)
        }
        Err(err) => {
            ui.step_err(&err);
            Ok(1)
        }
    }
}

fn show_command(config_override: Option<&Path>) -> Result<i32> {
    let path = resolve_config_path(config_override);
    let cfg = if path.exists() {
        load_from_path(&path)?
    } else {
        eprintln!(
            "Note: '{}' does not exist yet; showing built-in defaults.",
            path.display()
        );
        Config::default()
    };

    print!(
        "{}",
        crate::lua::serialize_config_to_lua(&cfg)
            .map_err(anyhow::Error::msg)
            .context("failed to serialize Lua configuration")?
    );
    Ok(0)
}

fn path_command(config_override: Option<&Path>) -> Result<i32> {
    let path = resolve_config_path(config_override);
    println!("{}", path.display());
    Ok(0)
}

pub fn validate_command(config_override: Option<&Path>) -> Result<i32> {
    let path = resolve_config_path(config_override);
    if !path.exists() {
        eprintln!(
            "Validation failed: configuration file '{}' does not exist.",
            path.display()
        );
        return Ok(1);
    }

    let diagnostics = validate_config_file(&path)?;
    let errors: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Error)
        .collect();
    let warnings: Vec<&Diagnostic> = diagnostics
        .iter()
        .filter(|d| d.severity == DiagnosticSeverity::Warning)
        .collect();

    if errors.is_empty() {
        println!(
            "Configuration OK: '{}' is valid ({} warning(s)).",
            path.display(),
            warnings.len()
        );
        for w in warnings {
            println!("  [WARN] {}: {}", w.code, w.message);
        }
        Ok(0)
    } else {
        eprintln!(
            "Validation failed for '{}' ({} error(s), {} warning(s)):",
            path.display(),
            errors.len(),
            warnings.len()
        );
        for d in diagnostics {
            eprintln!("  [{}] {}: {}", d.severity.label(), d.code, d.message);
            if let Some(s) = d.suggestion {
                eprintln!("         suggestion: {s}");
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
