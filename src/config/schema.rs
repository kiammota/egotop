use crate::animation::BackgroundLayerSpec;
use crate::ui::borders::BorderCharsConfig;
use crate::ui::container::{
    BackgroundFill, ContainerBorderConfig, ContainerConfig, ContainerGradient, ContainerStyle,
    MosaicNode,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("Failed to read config file '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("Invalid configuration syntax in '{path}': {message}")]
    Parse { path: PathBuf, message: String },
    #[error("Configuration validation error in '{field}': {message}")]
    Validation { field: String, message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UiConfig {
    pub padding: u16,
    pub gap: u16,
    pub min_container_width: u16,
    pub containers: Vec<ContainerConfig>,
    /// None means all entries use the legacy layout behavior. Registry-based Lua configs set an
    /// explicit active list; registration itself never activates a container.
    pub active_containers: Option<Vec<String>>,
    pub mosaic: Option<MosaicNode>,
    pub cell_aspect: f32,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            padding: 0,
            gap: 1,
            min_container_width: 22,
            containers: Vec::new(),
            active_containers: None,
            mosaic: None,
            cell_aspect: 0.5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct IntroConfig {
    pub enabled: bool,
    pub script: Option<String>,
    pub duration_ms: u64,
    pub skippable: bool,
}

impl Default for IntroConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            script: None,
            duration_ms: 2400,
            skippable: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct InitConfig {
    pub wait_for_input: bool,
    pub cursor: bool,
    pub message: String,
}

impl Default for InitConfig {
    fn default() -> Self {
        Self {
            wait_for_input: false,
            cursor: true,
            message: "Press any key to start".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FooterConfig {
    pub enabled: bool,
    pub text: String,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub align: Align,
    pub animation: Option<String>,
    pub fps: u32,
}

impl Default for FooterConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            text: "Monitoring system telemetry".to_string(),
            icon: Some("spinner".to_string()),
            color: None,
            align: Align::Left,
            animation: Some("spinner".to_string()),
            fps: 12,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum InputCursorStyle {
    #[default]
    Block,
    Line,
    Underline,
}

impl InputCursorStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Line => "line",
            Self::Underline => "underline",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "block" => Ok(Self::Block),
            "line" | "bar" | "beam" => Ok(Self::Line),
            "underline" | "under" => Ok(Self::Underline),
            other => Err(format!(
                "Invalid input cursor style '{other}'; expected 'block', 'line', or 'underline'"
            )),
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Block => "█",
            Self::Line => "▏",
            Self::Underline => "▁",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct InputCursorConfig {
    pub style: InputCursorStyle,
    pub blink: bool,
    pub blink_interval_ms: u64,
}

impl Default for InputCursorConfig {
    fn default() -> Self {
        Self {
            style: InputCursorStyle::Block,
            blink: true,
            blink_interval_ms: 530,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub init: InitConfig,
    pub intro: IntroConfig,
    pub startup: StartupConfig,
    #[serde(default)]
    pub input_cursor: InputCursorConfig,
    pub theme: ThemeConfig,
    /// Default border configuration inherited by containers without a local override.
    pub border: ContainerBorderConfig,
    pub typography: TypographyConfig,
    pub header: HeaderConfig,
    pub footer: FooterConfig,
    pub background: BackgroundConfig,
    pub ui: UiConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub container_styles: BTreeMap<String, ContainerStyle>,
}

impl Default for Config {
    fn default() -> Self {
        crate::lua::load_lua_config_str(
            crate::lua::builtins::DEFAULT_EGOTOP_LUA,
            "embedded egotop.lua",
            None,
        )
        .map(|bundle| bundle.config)
        .unwrap_or_else(|_| Self::base_default())
    }
}

impl Config {
    /// Non-recursive defaults used while evaluating the declarative embedded Lua config.
    pub(crate) fn base_default() -> Self {
        Self {
            general: GeneralConfig::default(),
            init: InitConfig::default(),
            intro: IntroConfig::default(),
            startup: StartupConfig::default(),
            input_cursor: InputCursorConfig::default(),
            theme: ThemeConfig::default(),
            border: ContainerBorderConfig::default(),
            typography: TypographyConfig::default(),
            header: HeaderConfig::default(),
            footer: FooterConfig::default(),
            background: BackgroundConfig::default(),
            ui: UiConfig::default(),
            container_styles: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum StartupMode {
    #[default]
    Normal,
    Cursor,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum StartupTrigger {
    #[default]
    Mouse,
    Key,
    Any,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StartupCursorConfig {
    pub character: String,
    pub blink: bool,
    pub blink_interval: u64,
    pub color: String,
}

impl Default for StartupCursorConfig {
    fn default() -> Self {
        Self {
            character: "▌".to_string(),
            blink: true,
            blink_interval: 500,
            color: "#39FF88".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StartupConfig {
    pub mode: StartupMode,
    pub animation: String,
    pub trigger: StartupTrigger,
    pub cursor: StartupCursorConfig,
}

impl Default for StartupConfig {
    fn default() -> Self {
        Self {
            mode: StartupMode::Normal,
            animation: "cursor-expand".to_string(),
            trigger: StartupTrigger::Mouse,
            cursor: StartupCursorConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GeneralConfig {
    pub name: String,
    pub greeting: String,
    pub user_override: Option<String>,
    pub message: String,
    #[serde(alias = "refresh_rate")]
    pub refresh_rate_ms: u64,
    pub animation_fps: u32,
    pub time_format: String,
    pub date_format: String,
    pub hide_unavailable: bool,
    pub view_mode: ViewMode,
    pub default_page: u8,
    /// Startup transition animation name: "crt_power_on", "curtains", "fade",
    /// "slide", "matrix_boot", "none", or a community animation name.
    pub startup_animation: String,
    pub startup_duration_ms: u64,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            name: "egotop".to_string(),
            greeting: "HELLO, {user}!".to_string(),
            user_override: None,
            message: "Welcome back to your Linux environment.".to_string(),
            refresh_rate_ms: 1000,
            animation_fps: 30,
            time_format: "%H:%M:%S".to_string(),
            date_format: "%m/%d/%Y".to_string(),
            hide_unavailable: false,
            view_mode: ViewMode::Dashboard,
            default_page: 1,
            startup_animation: "none".to_string(),
            startup_duration_ms: 1100,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    #[default]
    Dashboard,
    Compact,
    Minimal,
}

impl ViewMode {
    pub fn next(self) -> Self {
        match self {
            Self::Dashboard => Self::Compact,
            Self::Compact => Self::Minimal,
            Self::Minimal => Self::Dashboard,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dashboard => "Dashboard",
            Self::Compact => "Compact",
            Self::Minimal => "Minimal",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ThemeConfig {
    pub name: String,
    pub background_transparent: bool,
    pub background: String,
    pub panel_background: String,
    pub primary: String,
    pub secondary: String,
    pub accent: String,
    pub text: String,
    pub muted: String,
    pub border: String,
    pub danger: String,
    #[serde(default)]
    pub focus_border: Option<String>,
    pub border_type: BorderStyle,
    pub borders: BorderCharsConfig,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            name: "matrix".to_string(),
            background_transparent: false,
            background: "#050A07".to_string(),
            panel_background: "#08110C".to_string(),
            primary: "#39FF88".to_string(),
            secondary: "#00D9FF".to_string(),
            accent: "#FFC857".to_string(),
            text: "#E5E5E5".to_string(),
            muted: "#5F7D6B".to_string(),
            border: "#1F7A4C".to_string(),
            danger: "#FF5555".to_string(),
            focus_border: None,
            border_type: BorderStyle::Rounded,
            borders: BorderCharsConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BorderStyle {
    #[default]
    Rounded,
    #[serde(alias = "solid")]
    Plain,
    Double,
    Thick,
    Ascii,
    #[serde(alias = "off")]
    None,
}

impl BorderStyle {
    pub fn next(self) -> Self {
        match self {
            Self::Rounded => Self::Plain,
            Self::Plain => Self::Double,
            Self::Double => Self::Thick,
            Self::Thick => Self::Ascii,
            Self::Ascii => Self::None,
            Self::None => Self::Rounded,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rounded => "rounded",
            Self::Plain => "plain",
            Self::Double => "double",
            Self::Thick => "thick",
            Self::Ascii => "ascii",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TypographyConfig {
    pub font: String,
    pub logo_font: String,
    pub use_nerd_fonts: bool,
    pub ascii_fallback: bool,
    pub logo_preset: String,
    pub custom_logo: Option<String>,
    pub custom_logo_file: Option<String>,
    pub marquee_speed: f32,
}

impl Default for TypographyConfig {
    fn default() -> Self {
        Self {
            font: "ANSI Shadow".to_string(),
            logo_font: "Standard".to_string(),
            use_nerd_fonts: true,
            ascii_fallback: false,
            logo_preset: "auto".to_string(),
            custom_logo: None,
            custom_logo_file: None,
            marquee_speed: 12.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct HeaderConfig {
    pub enabled: bool,
    pub show_clock: bool,
    pub show_date: bool,
    pub show_indicators: bool,
    pub show_fps: bool,
    /// Optional Lua-style format string, e.g. "{name} | {time} | CPU {cpu}%".
    pub format: Option<String>,
    /// Optional foreground color. When absent, the active theme's primary color is used.
    pub color: Option<String>,
    /// Horizontal alignment within the header's one-line region.
    pub align: Align,
}

impl Default for HeaderConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            show_clock: true,
            show_date: true,
            show_indicators: true,
            show_fps: false,
            format: None,
            color: None,
            align: Align::Left,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundBaseType {
    #[default]
    Theme,
    Transparent,
    Solid,
    Gradient,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BackgroundBaseConfig {
    #[serde(rename = "type")]
    pub kind: BackgroundBaseType,
    pub color: Option<String>,
    pub opacity: f32,
    pub gradient: Option<ContainerGradient>,
}

impl Default for BackgroundBaseConfig {
    fn default() -> Self {
        Self {
            kind: BackgroundBaseType::Theme,
            color: None,
            opacity: 1.0,
            gradient: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BackgroundConfig {
    #[serde(default)]
    pub transparent: bool,
    #[serde(default)]
    pub base: BackgroundBaseConfig,
    pub effect: EffectKind,
    pub enabled: bool,
    pub speed: f32,
    pub density: f32,
    pub opacity: f32,
    pub region: Option<RegionConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<BackgroundLayerSpec>,
    /// Lua-defined effect options retained by :write and restored when loading a Lua entrypoint.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lua_effects: Vec<crate::lua::LuaEffectSpec>,
    #[serde(
        default,
        skip_serializing_if = "crate::ui::container::ContainerBorderConfig::is_default"
    )]
    pub border: crate::ui::container::ContainerBorderConfig,
    pub matrix: MatrixConfig,
    pub water: WaterConfig,
    pub particles: ParticlesConfig,
    pub scanlines: ScanlinesConfig,
}

impl Default for BackgroundConfig {
    fn default() -> Self {
        Self {
            transparent: false,
            base: BackgroundBaseConfig::default(),
            effect: EffectKind::None,
            enabled: true,
            speed: 1.0,
            density: 0.60,
            opacity: 0.38,
            region: None,
            preset: None,
            layers: Vec::new(),
            lua_effects: Vec::new(),
            border: crate::ui::container::ContainerBorderConfig::default(),
            matrix: MatrixConfig::default(),
            water: WaterConfig::default(),
            particles: ParticlesConfig::default(),
            scanlines: ScanlinesConfig::default(),
        }
    }
}

impl BackgroundConfig {
    /// Returns the human-readable name of the active background animation/effect layer.
    pub fn active_effect_label(&self) -> String {
        if !self.enabled {
            return "none".to_string();
        }
        if let Some(p) = self
            .preset
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return p.to_ascii_lowercase();
        }
        if let Some(first) = self
            .layers
            .iter()
            .find(|l| l.visible && l.effect != crate::animation::BackgroundLayerKind::None)
        {
            if let Some(asset) = first.asset.as_deref().filter(|s| !s.is_empty()) {
                return asset.to_ascii_lowercase();
            }
            return first.effect.label().to_ascii_lowercase();
        }
        self.effect.label().to_ascii_lowercase()
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum EffectKind {
    #[default]
    Matrix,
    Water,
    Particles,
    Scanlines,
    None,
}

impl EffectKind {
    pub fn next(self) -> Self {
        match self {
            Self::Matrix => Self::Water,
            Self::Water => Self::Particles,
            Self::Particles => Self::Scanlines,
            Self::Scanlines => Self::None,
            Self::None => Self::Matrix,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Matrix => "Matrix",
            Self::Water => "Water",
            Self::Particles => "Particles",
            Self::Scanlines => "Scanlines",
            Self::None => "None",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RegionUnit {
    #[default]
    Percent,
    Cells,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RegionConfig {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub unit: RegionUnit,
}

impl Default for RegionConfig {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            unit: RegionUnit::Percent,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MatrixCharset {
    #[default]
    Katakana,
    Hex,
    Ascii,
    Binary,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MatrixConfig {
    pub enabled: bool,
    pub speed: f32,
    pub density: f32,
    pub min_length: usize,
    pub max_length: usize,
    pub color: String,
    pub head_color: String,
    pub charset: MatrixCharset,
    pub region: Option<RegionConfig>,
}

impl Default for MatrixConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            speed: 1.0,
            density: 0.60,
            min_length: 5,
            max_length: 18,
            color: "#1F7A4C".to_string(),
            head_color: "#39FF88".to_string(),
            charset: MatrixCharset::Katakana,
            region: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WaterConfig {
    pub enabled: bool,
    pub speed: f32,
    pub amplitude: f32,
    pub density: f32,
    pub color: String,
    pub crest_color: String,
    pub region: Option<RegionConfig>,
}

impl Default for WaterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            speed: 1.0,
            amplitude: 0.6,
            density: 0.7,
            color: "#0088AA".to_string(),
            crest_color: "#00D9FF".to_string(),
            region: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ParticlesConfig {
    pub enabled: bool,
    pub speed: f32,
    pub density: f32,
    pub count: usize,
    pub color: String,
    pub chars: String,
    pub region: Option<RegionConfig>,
}

impl Default for ParticlesConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            speed: 0.9,
            density: 0.5,
            count: 45,
            color: "#39FF88".to_string(),
            chars: "·•✦∘*+".to_string(),
            region: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScanlinesConfig {
    pub enabled: bool,
    pub speed: f32,
    pub spacing: u16,
    pub intensity: f32,
    pub color: String,
    pub region: Option<RegionConfig>,
}

impl Default for ScanlinesConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            speed: 1.0,
            spacing: 2,
            intensity: 0.35,
            color: "#164A2E".to_string(),
            region: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum GraphStyle {
    #[default]
    Sparkline,
    Bar,
}

impl Config {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.general.animation_fps == 0 || self.general.animation_fps > 120 {
            return Err(ConfigError::Validation {
                field: "general.animation_fps".to_string(),
                message: "must be between 1 and 120".to_string(),
            });
        }
        if self.general.refresh_rate_ms < 100 {
            return Err(ConfigError::Validation {
                field: "general.refresh_rate_ms".to_string(),
                message: "must be at least 100 ms".to_string(),
            });
        }
        if !(0.0..=1.0).contains(&self.background.opacity) {
            return Err(ConfigError::Validation {
                field: "background.opacity".to_string(),
                message: "must be between 0.0 and 1.0".to_string(),
            });
        }
        for (field, color) in [
            ("theme.background", &self.theme.background),
            ("theme.panel_background", &self.theme.panel_background),
            ("theme.primary", &self.theme.primary),
            ("theme.secondary", &self.theme.secondary),
            ("theme.accent", &self.theme.accent),
            ("theme.text", &self.theme.text),
            ("theme.muted", &self.theme.muted),
            ("theme.border", &self.theme.border),
            ("theme.danger", &self.theme.danger),
            ("startup.cursor.color", &self.startup.cursor.color),
        ] {
            if !is_valid_color_spec(color) {
                return Err(ConfigError::Validation {
                    field: field.to_string(),
                    message: format!(
                        "invalid color '{color}' (use #RRGGBB, named color, or 'reset')"
                    ),
                });
            }
        }
        if let Some(color) = &self.border.color
            && !is_valid_color_spec(color)
        {
            return Err(ConfigError::Validation {
                field: "border.color".to_string(),
                message: format!("invalid color '{color}' (use #RRGGBB, named color, or 'reset')"),
            });
        }
        for container in &self.ui.containers {
            if let Some(color) = container
                .border
                .as_ref()
                .and_then(|border| border.color.as_ref())
                && !is_valid_color_spec(color)
            {
                return Err(ConfigError::Validation {
                    field: format!("ui.containers.{}.border.color", container.name),
                    message: format!(
                        "invalid color '{color}' (use #RRGGBB, named color, or 'reset')"
                    ),
                });
            }
        }
        if let Err((field, message)) = self.theme.borders.validate() {
            return Err(ConfigError::Validation { field, message });
        }
        if self.startup.cursor.blink_interval < 50 {
            return Err(ConfigError::Validation {
                field: "startup.cursor.blink_interval".to_string(),
                message: "must be at least 50 ms".to_string(),
            });
        }
        for (id, style) in &self.container_styles {
            if let BackgroundFill::Solid(c) = &style.background
                && !is_valid_color_spec(c)
            {
                return Err(ConfigError::Validation {
                    field: format!("container_styles.{id}.background"),
                    message: format!("invalid color '{c}'"),
                });
            }
            if let Some(c) = &style.foreground
                && !is_valid_color_spec(c)
            {
                return Err(ConfigError::Validation {
                    field: format!("container_styles.{id}.foreground"),
                    message: format!("invalid color '{c}'"),
                });
            }
            if let Some(c) = &style.border_color
                && !is_valid_color_spec(c)
            {
                return Err(ConfigError::Validation {
                    field: format!("container_styles.{id}.border_color"),
                    message: format!("invalid color '{c}'"),
                });
            }
            if let Some(bd) = &style.backdrop {
                if let Some(tint) = &bd.tint
                    && !is_valid_color_spec(tint)
                {
                    return Err(ConfigError::Validation {
                        field: format!("container_styles.{id}.backdrop.tint"),
                        message: format!("invalid color '{tint}'"),
                    });
                }
                if !(0.0..=1.0).contains(&bd.dim) || !bd.dim.is_finite() {
                    return Err(ConfigError::Validation {
                        field: format!("container_styles.{id}.backdrop.dim"),
                        message: "dim must be between 0.0 and 1.0".to_string(),
                    });
                }
            }
            if let Some(grad) = &style.gradient {
                if grad.colors.len() < 2 {
                    return Err(ConfigError::Validation {
                        field: format!("container_styles.{id}.gradient.colors"),
                        message: "gradient requires at least 2 colors".to_string(),
                    });
                }
                for c in &grad.colors {
                    if !is_valid_color_spec(c) {
                        return Err(ConfigError::Validation {
                            field: format!("container_styles.{id}.gradient.colors"),
                            message: format!("invalid color '{c}'"),
                        });
                    }
                }
            }
        }
        Ok(())
    }
}

pub fn is_valid_color_spec(spec: &str) -> bool {
    let s = spec.trim().to_ascii_lowercase();
    if s.is_empty() {
        return true;
    }
    if matches!(
        s.as_str(),
        "reset"
            | "default"
            | "transparent"
            | "black"
            | "red"
            | "green"
            | "yellow"
            | "blue"
            | "magenta"
            | "cyan"
            | "gray"
            | "grey"
            | "darkgray"
            | "darkgrey"
            | "lightred"
            | "lightgreen"
            | "lightyellow"
            | "lightblue"
            | "lightmagenta"
            | "lightcyan"
            | "white"
    ) {
        return true;
    }
    if let Some(hex) = s.strip_prefix('#') {
        return hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    false
}
