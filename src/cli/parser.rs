use crate::config::StartupMode;
use clap::{ArgAction, CommandFactory, FromArgMatches, Parser, ValueEnum, error::ErrorKind};
use std::ffi::OsString;
use std::io::IsTerminal;

const EXAMPLES_LONG_HELP: &str = "\
Examples:
  egotop                        Launch interactive dashboard (requires TTY)
  egotop -l                     List installed configurations
  egotop -i configs/sakura      Install configuration package from local path
  egotop -i https://github.com/user/repo
                                Install package(s) from GitHub or direct URL
  egotop -i https://github.com/user/repo@v1.2.0
                                Install pinned tag, branch, or commit
  egotop -u                     Update all installed remote/Git packages
  egotop -u sakura --rev main   Update 'sakura' to branch 'main'
  egotop -dc sakura             Diagnose installed configuration 'sakura'
  egotop -r old-config          Remove installed configuration

Target resolution (-c, -i):
  Remote URLs (http://, https://, ssh://, file://, git://, git+*, git@*,
  github.com/<owner>/<repo>) are fetched safely into an isolated workspace.
  Local targets containing '/' or ending in the type extension ('.lua' for -c,
  '.zip' for -i) are treated as filesystem paths; all other targets resolve
  as package names without inspecting the current working directory.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum CliColorWhen {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliOperation {
    Dashboard,
    Install,
    Update,
    Remove,
    List,
    Doctor,
    Publish,
    Activate,
    ListFonts,
    ListContexts,
    ShowConfig,
    ConfigPath,
    CheckConfig,
    PrintDefaultConfig,
}

#[derive(Debug, Parser)]
#[command(
    name = "egotop",
    version,
    about = "Interactive and declarative terminal dashboard.",
    disable_help_subcommand = true,
    disable_help_flag = true,
    disable_version_flag = true,
    after_long_help = EXAMPLES_LONG_HELP
)]
pub struct Cli {
    // --- Operations (mutually exclusive) ---
    /// Install package(s) from local path/ZIP, published name, Git/GitHub URL, or remote package URL
    #[arg(
        short = 'i',
        long = "install",
        group = "operation",
        help_heading = "Operations"
    )]
    pub install: bool,

    /// Update installed remote/Git configuration(s) (all when TARGET omitted)
    #[arg(
        short = 'u',
        long = "update",
        group = "operation",
        help_heading = "Operations"
    )]
    pub update: bool,

    /// Remove one or more installed configurations
    #[arg(
        short = 'r',
        long = "remove",
        group = "operation",
        help_heading = "Operations"
    )]
    pub remove: bool,

    /// List installed configurations
    #[arg(
        short = 'l',
        long = "list",
        group = "operation",
        help_heading = "Operations"
    )]
    pub list: bool,

    /// Diagnose Egotop and the active or -c configuration
    #[arg(
        short = 'd',
        long = "doctor",
        group = "operation",
        help_heading = "Operations"
    )]
    pub doctor: bool,

    /// Package and publish the active or -c configuration under NAME
    #[arg(long = "publish", group = "operation", help_heading = "Operations")]
    pub publish: bool,

    /// Persist activation of an installed configuration NAME (or 'original')
    #[arg(long = "activate", group = "operation", help_heading = "Operations")]
    pub activate: bool,

    /// List available Lua and built-in FIGlet fonts
    #[arg(long = "list-fonts", group = "operation", help_heading = "Operations")]
    pub list_fonts: bool,

    /// List declared runtime contexts
    #[arg(
        long = "list-contexts",
        group = "operation",
        help_heading = "Operations"
    )]
    pub list_contexts: bool,

    /// Print the resolved configuration serialized as Lua
    #[arg(long = "show-config", group = "operation", help_heading = "Operations")]
    pub show_config: bool,

    /// Print the resolved configuration file path
    #[arg(long = "config-path", group = "operation", help_heading = "Operations")]
    pub config_path: bool,

    /// Validate the resolved configuration file and exit
    #[arg(
        long = "check-config",
        group = "operation",
        help_heading = "Operations"
    )]
    pub check_config: bool,

    /// Print the embedded default Lua configuration and exit
    #[arg(
        long = "print-default-config",
        group = "operation",
        help_heading = "Operations"
    )]
    pub print_default_config: bool,

    // --- Modifiers ---
    /// Installed configuration name or path (containing '/' or ending in '.lua')
    #[arg(
        short = 'c',
        long = "config",
        value_name = "NAME|PATH",
        conflicts_with_all = [
            "install",
            "update",
            "remove",
            "list",
            "activate",
            "list_fonts",
            "list_contexts",
            "print_default_config",
        ],
        help_heading = "Modifiers"
    )]
    pub config: Option<String>,

    /// Initial dashboard page to display (1..=3)
    #[arg(
        short = 'p',
        long = "page",
        value_name = "1..=3",
        value_parser = clap::value_parser!(u8).range(1..=3),
        conflicts_with = "operation",
        help_heading = "Modifiers"
    )]
    pub page: Option<u8>,

    /// Startup presentation mode (overrides configured startup.mode)
    #[arg(
        long = "startup",
        value_enum,
        value_name = "MODE",
        conflicts_with = "operation",
        help_heading = "Modifiers"
    )]
    pub startup: Option<CliStartup>,

    /// Skip the configured startup intro for this session
    #[arg(
        long = "no-intro",
        conflicts_with = "operation",
        help_heading = "Modifiers"
    )]
    pub no_intro: bool,

    /// Overwrite an existing locally EDITED configuration when installing/updating
    #[arg(
        short = 'f',
        long = "force",
        requires = "operation",
        help_heading = "Modifiers"
    )]
    pub force: bool,

    /// Pin a specific Git branch, tag, or commit reference when installing or updating
    #[arg(
        long = "rev",
        value_name = "REF",
        requires = "operation",
        help_heading = "Modifiers"
    )]
    pub rev: Option<String>,

    /// Install package(s) without automatically activating them
    #[arg(long = "no-activate", requires = "install", help_heading = "Modifiers")]
    pub no_activate: bool,

    /// Fail instead of prompting interactively when input or conflict resolution is needed
    #[arg(
        long = "non-interactive",
        requires = "operation",
        help_heading = "Modifiers"
    )]
    pub non_interactive: bool,

    /// Reduce output: names only for -l; suppress progress for other operations
    #[arg(
        short = 'q',
        long = "quiet",
        requires = "operation",
        conflicts_with_all = [
            "show_config",
            "config_path",
            "print_default_config",
            "list_contexts",
        ],
        help_heading = "Modifiers"
    )]
    pub quiet: bool,

    /// Control colored output and Unicode status icons
    #[arg(
        long = "color",
        value_enum,
        value_name = "WHEN",
        default_value = "auto",
        help_heading = "Modifiers"
    )]
    pub color: CliColorWhen,

    // --- Information ---
    /// Print short summary help
    #[arg(
        short = 'h',
        action = ArgAction::HelpShort,
        help_heading = "Information"
    )]
    pub help_short: Option<bool>,

    /// Print full help with usage examples
    #[arg(
        long = "help",
        action = ArgAction::HelpLong,
        help_heading = "Information"
    )]
    pub help_long: Option<bool>,

    /// Print version information
    #[arg(
        short = 'V',
        long = "version",
        action = ArgAction::Version,
        help_heading = "Information"
    )]
    pub version: Option<bool>,

    // --- Positional targets ---
    /// Positional target(s) for --install, --remove, --publish, or --activate
    #[arg(value_name = "TARGET")]
    pub targets: Vec<String>,
}

impl Cli {
    pub fn operation(&self) -> CliOperation {
        if self.install {
            CliOperation::Install
        } else if self.update {
            CliOperation::Update
        } else if self.remove {
            CliOperation::Remove
        } else if self.list {
            CliOperation::List
        } else if self.doctor {
            CliOperation::Doctor
        } else if self.publish {
            CliOperation::Publish
        } else if self.activate {
            CliOperation::Activate
        } else if self.list_fonts {
            CliOperation::ListFonts
        } else if self.list_contexts {
            CliOperation::ListContexts
        } else if self.show_config {
            CliOperation::ShowConfig
        } else if self.config_path {
            CliOperation::ConfigPath
        } else if self.check_config {
            CliOperation::CheckConfig
        } else if self.print_default_config {
            CliOperation::PrintDefaultConfig
        } else {
            CliOperation::Dashboard
        }
    }
}

/// Resolves whether ANSI color should be used according to precedence:
/// `--color` > non-empty `NO_COLOR` (no-color.org) > `TERM=dumb` > TTY check.
pub fn resolve_color_enabled(
    when: CliColorWhen,
    no_color_env: Option<&std::ffi::OsStr>,
    term_env: Option<&str>,
    stdout_is_tty: bool,
) -> bool {
    match when {
        CliColorWhen::Always => true,
        CliColorWhen::Never => false,
        CliColorWhen::Auto => {
            if no_color_env.is_some_and(|v| !v.is_empty()) {
                return false;
            }
            if term_env.is_some_and(|t| t == "dumb") {
                return false;
            }
            stdout_is_tty
        }
    }
}

pub fn detect_color_enabled_from_env(when: CliColorWhen) -> bool {
    let no_color = std::env::var_os("NO_COLOR");
    let term = std::env::var("TERM").ok();
    resolve_color_enabled(
        when,
        no_color.as_deref(),
        term.as_deref(),
        std::io::stdout().is_terminal(),
    )
}

fn pre_detect_color_when<I, T>(args: I) -> CliColorWhen
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let mut detected = CliColorWhen::Auto;
    let mut iter = args.into_iter().map(Into::into);
    let _ = iter.next(); // binary name
    while let Some(arg) = iter.next() {
        let s = arg.to_string_lossy();
        if s == "--" {
            break;
        }
        if let Some(val) = s.strip_prefix("--color=") {
            match val {
                "always" => detected = CliColorWhen::Always,
                "never" => detected = CliColorWhen::Never,
                "auto" => detected = CliColorWhen::Auto,
                _ => {}
            }
        } else if s == "--color"
            && let Some(next) = iter.next()
        {
            match next.to_string_lossy().as_ref() {
                "always" => detected = CliColorWhen::Always,
                "never" => detected = CliColorWhen::Never,
                "auto" => detected = CliColorWhen::Auto,
                _ => {}
            }
        }
    }
    detected
}

pub fn clap_color_choice<I, T>(args: I) -> clap::ColorChoice
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let when = pre_detect_color_when(args);
    if detect_color_enabled_from_env(when) {
        clap::ColorChoice::Always
    } else {
        clap::ColorChoice::Never
    }
}

/// Parses CLI arguments using clap defaults (no long-option auto-abbreviation,
/// standard error formatting with exit code 2, grouped help) and enforces per-operation
/// target count constraints.
pub fn parse_from<I, T>(itr: I) -> std::result::Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let args: Vec<OsString> = itr.into_iter().map(Into::into).collect();
    let color_choice = clap_color_choice(args.iter().cloned());
    let mut cmd = Cli::command().color(color_choice);
    let matches = cmd.try_get_matches_from_mut(args)?;
    let cli = Cli::from_arg_matches(&matches)?;
    validate_modifiers(&cli, &mut cmd)?;
    validate_targets(&cli, &mut cmd)?;
    Ok(cli)
}

fn validate_modifiers(cli: &Cli, cmd: &mut clap::Command) -> std::result::Result<(), clap::Error> {
    let op = cli.operation();
    if cli.force && !matches!(op, CliOperation::Install | CliOperation::Update) {
        return Err(cmd.error(
            ErrorKind::MissingRequiredArgument,
            "the following required arguments were not provided:\n  --install | --update",
        ));
    }
    if cli.rev.is_some() && !matches!(op, CliOperation::Install | CliOperation::Update) {
        return Err(cmd.error(
            ErrorKind::MissingRequiredArgument,
            "the following required arguments were not provided:\n  --install | --update",
        ));
    }
    if cli.no_activate && op != CliOperation::Install {
        return Err(cmd.error(
            ErrorKind::MissingRequiredArgument,
            "the following required arguments were not provided:\n  --install",
        ));
    }
    if cli.non_interactive
        && !matches!(
            op,
            CliOperation::Publish | CliOperation::Install | CliOperation::Update
        )
    {
        return Err(cmd.error(
            ErrorKind::MissingRequiredArgument,
            "the following required arguments were not provided:\n  --publish | --install | --update",
        ));
    }
    if cli.quiet && op == CliOperation::Dashboard {
        return Err(cmd.error(
            ErrorKind::MissingRequiredArgument,
            "the following required arguments were not provided:\n  <operation>",
        ));
    }
    Ok(())
}

pub fn parse_env() -> Cli {
    match parse_from(std::env::args_os()) {
        Ok(cli) => cli,
        Err(err) => err.exit(),
    }
}

fn validate_targets(cli: &Cli, cmd: &mut clap::Command) -> std::result::Result<(), clap::Error> {
    let op = cli.operation();
    let count = cli.targets.len();
    match op {
        CliOperation::Install => {
            if count == 0 {
                return Err(cmd.error(
                    ErrorKind::MissingRequiredArgument,
                    "'--install' requires at least one TARGET",
                ));
            }
        }
        CliOperation::Update => {}
        CliOperation::Remove => {
            if count == 0 {
                return Err(cmd.error(
                    ErrorKind::MissingRequiredArgument,
                    "'--remove' requires at least one NAME",
                ));
            }
        }
        CliOperation::Publish => {
            if count == 0 {
                return Err(cmd.error(
                    ErrorKind::MissingRequiredArgument,
                    "'--publish' requires one NAME target",
                ));
            }
            if count > 1 {
                return Err(cmd.error(
                    ErrorKind::TooManyValues,
                    "'--publish' accepts at most one NAME target",
                ));
            }
        }
        CliOperation::Activate => {
            if count == 0 {
                return Err(cmd.error(
                    ErrorKind::MissingRequiredArgument,
                    "'--activate' requires one NAME target",
                ));
            }
            if count > 1 {
                return Err(cmd.error(
                    ErrorKind::TooManyValues,
                    "'--activate' accepts at most one NAME target",
                ));
            }
        }
        CliOperation::List
        | CliOperation::Doctor
        | CliOperation::ListFonts
        | CliOperation::ListContexts
        | CliOperation::ShowConfig
        | CliOperation::ConfigPath
        | CliOperation::CheckConfig
        | CliOperation::PrintDefaultConfig => {
            if let Some(extra) = cli.targets.first() {
                return Err(cmd.error(
                    ErrorKind::UnknownArgument,
                    format!(
                        "unexpected argument '{extra}': this operation does not accept positional targets"
                    ),
                ));
            }
        }
        CliOperation::Dashboard => {
            if let Some(extra) = cli.targets.first() {
                return Err(cmd.error(
                    ErrorKind::UnknownArgument,
                    format!(
                        "unexpected argument '{extra}': positional targets require an operation (see --help)"
                    ),
                ));
            }
        }
    }
    Ok(())
}
