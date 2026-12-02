pub mod config;
pub mod context;
pub mod doctor;
pub mod fonts;
pub mod install;
pub mod parser;
pub mod publish;
pub mod remove;
pub mod selector;
pub mod target;
pub mod ui;
pub mod update;

pub use parser::{Cli, CliColorWhen, CliOperation, CliStartup, parse_from};

use anyhow::Result;
use crossterm::terminal;
use egotop_app_launch::launch_tui;
use std::io::IsTerminal;

use crate::cli::target::resolve_config_source;
use crate::cli::ui::{CliLogger, write_stdout};
use crate::config::{load_or_create, paths};
use crate::lua::builtins::DEFAULT_EGOTOP_LUA;
use crate::packages::{ActiveProfileContext, PackagePaths};

/// Executes the CLI, returning an explicit process exit code cleanly.
pub fn run() -> Result<i32> {
    let cli = parser::parse_env();
    let mut ui = CliLogger::from_policy(cli.color, cli.quiet);

    match cli.operation() {
        CliOperation::Dashboard => launch_tui(cli),
        CliOperation::Install => install::install_command(
            &ui,
            &cli.targets,
            cli.rev.as_deref(),
            cli.force,
            cli.no_activate,
            cli.non_interactive,
        ),
        CliOperation::Update => update::update_command(
            &ui,
            &cli.targets,
            cli.rev.as_deref(),
            cli.force,
            cli.non_interactive,
        ),
        CliOperation::Remove => remove::remove_command(&ui, &cli.targets),
        CliOperation::List => config::list_command(&ui),
        CliOperation::Doctor => doctor::run_doctor(&ui, cli.config.as_deref()),
        CliOperation::Publish => publish::publish_command(
            &mut ui,
            cli.targets.first().map(String::as_str),
            cli.config.as_deref(),
            cli.non_interactive,
        ),
        CliOperation::Activate => config::activate_command(&ui, &cli.targets[0]),
        CliOperation::ListFonts => fonts::list_command(&ui),
        CliOperation::ListContexts => context::list_command(),
        CliOperation::ShowConfig => config::show_command(&ui, cli.config.as_deref()),
        CliOperation::ConfigPath => config::path_command(&ui, cli.config.as_deref()),
        CliOperation::CheckConfig => config::validate_command_with(&ui, cli.config.as_deref()),
        CliOperation::PrintDefaultConfig => {
            let _ = write_stdout(DEFAULT_EGOTOP_LUA)?;
            Ok(0)
        }
    }
}

mod egotop_app_launch {
    use super::*;

    pub fn launch_tui(cli: Cli) -> Result<i32> {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            return Err(anyhow::anyhow!(
                "interactive dashboard requires a TTY on stdin and stdout"
            ));
        }

        let pkg_paths = PackagePaths::default_paths();
        let active_profile =
            resolve_config_source(&pkg_paths, cli.config.as_deref()).map_err(anyhow::Error::msg)?;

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
            ActiveProfileContext::Original { config_path, .. } => {
                cli.config.as_ref().map(|_| config_path.as_path())
            }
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
