pub mod config;
pub mod context;
pub mod doctor;
pub mod fonts;
pub mod install;
pub mod parser;
pub mod publish;
pub mod remove;
pub mod target;
pub mod ui;

use anyhow::Result;
use clap::{Parser, Subcommand, ValueEnum};
use crossterm::terminal;
use egotop_app_launch::launch_tui;
use std::path::PathBuf;

use crate::config::{StartupMode, load_or_create, paths};
use crate::lua::builtins::DEFAULT_EGOTOP_LUA;
use crate::packages::{ActiveProfileContext, PackagePaths, resolve_active_profile};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum CliStartup {
    Normal,
    Cursor,
}

impl From<CliStartup> for StartupMode {
    fn from(value: CliStartup) -> Self {
        match value {
            CliStartup::Normal => Self::Normal,
            CliStartup::Cursor => Self::Cursor,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// List installed configurations, activate one, or run show/path/validate
    Config(config::ConfigArgs),
    /// Package and publish a configuration into ~/.config/egotop-publishes/
    Publish(publish::PublishArgs),
    /// Install a published configuration into ~/.config/egotop/configs/
    Install(install::InstallArgs),
    /// Safely remove an installed configuration
    Remove(remove::RemoveArgs),
    /// List available built-in and custom FIGlet fonts
    Fonts(fonts::FontsArgs),
    /// List declared runtime contexts
    Context(context::ContextArgs),
    /// Diagnose Egotop and the active or specified configuration
    Doctor(doctor::DoctorArgs),
}

#[derive(Debug, Parser)]
#[command(
    name = "egotop",
    version,
    about = "Interactive animated terminal welcome dashboard for Linux & Hyprland"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Commands>,

    /// Path to configuration file (defaults to active profile or ~/.config/egotop/egotop.lua)
    #[arg(short, long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Initial page to display (1..=3)
    #[arg(short, long, value_parser = clap::value_parser!(u8).range(1..=3))]
    pub page: Option<u8>,

    /// Startup presentation mode (overrides configuration [startup].mode)
    #[arg(long, value_enum)]
    pub startup: Option<CliStartup>,

    /// Skip the configured startup intro for this session
    #[arg(long)]
    pub no_intro: bool,

    /// Validate configuration file and exit
    #[arg(long)]
    pub check_config: bool,

    /// Print the default Lua configuration to stdout and exit
    #[arg(long)]
    pub print_default_config: bool,
}

/// Executes the CLI, returning an explicit process exit code cleanly.
pub fn run() -> Result<i32> {
    let cli = Cli::parse();

    if cli.print_default_config {
        print!("{DEFAULT_EGOTOP_LUA}");
        return Ok(0);
    }

    if let Some(cmd) = cli.command {
        return match cmd {
            Commands::Config(args) => config::handle(args, cli.config.as_deref()),
            Commands::Publish(args) => publish::handle(args, cli.config.as_deref()),
            Commands::Install(args) => install::handle(args),
            Commands::Remove(args) => remove::handle(args),
            Commands::Fonts(args) => fonts::handle(args),
            Commands::Context(args) => context::handle(args),
            Commands::Doctor(args) => doctor::handle(args, cli.config.as_deref()),
        };
    }

    if cli.check_config {
        let target = config::resolve_config_path(cli.config.as_deref());
        return config::validate_command(Some(&target));
    }

    launch_tui(cli)
}

mod egotop_app_launch {
    use super::*;

    pub fn launch_tui(cli: Cli) -> Result<i32> {
        let pkg_paths = PackagePaths::default_paths();
        let active_profile = if let Some(custom_cfg) = cli.config.clone() {
            let custom_str = custom_cfg.to_string_lossy();
            if !custom_cfg.is_file()
                && !custom_str.ends_with(".lua")
                && let Ok(crate::packages::ProfileResolution::Found(rec)) =
                    crate::packages::resolve_installed_config(&pkg_paths, &custom_str)
            {
                let pkg_dir = pkg_paths.configs_dir.join(&rec.dir_name);
                ActiveProfileContext::External {
                    config_path: pkg_dir.join("egotop.lua"),
                    package_dir: pkg_dir,
                    record: rec,
                }
            } else {
                let custom_root = custom_cfg
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(std::path::Path::to_path_buf)
                    .unwrap_or_else(paths::original_root_path);
                ActiveProfileContext::Original {
                    config_path: custom_cfg,
                    resource_root: custom_root,
                }
            }
        } else {
            resolve_active_profile(&pkg_paths)
        };

        // Activate isolated resource root when launching an external or --config directory profile.
        match &active_profile {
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

        let effective_path = match &active_profile {
            ActiveProfileContext::External { config_path, .. } => Some(config_path.as_path()),
            ActiveProfileContext::Original { .. } => cli.config.as_deref(),
        };

        let loaded = load_or_create(effective_path)?;
        let mut cfg = loaded.config;

        if let Some(p) = cli.page {
            cfg.general.default_page = p;
        }
        if let Some(st) = cli.startup {
            cfg.startup.mode = st.into();
        }
        if cli.no_intro {
            cfg.general.startup_animation = "none".into();
        }

        let toast = loaded
            .created_default
            .then(|| format!("Default configuration created at {}", loaded.path.display()));

        let (cols, rows) = terminal::size().unwrap_or((120, 36));
        let mut app = crate::app::App::new(cfg, loaded.path, toast, cols, rows);
        app.run()?;
        Ok(0)
    }
}
