use crate::config::{Align, BorderStyle, GraphStyle, MatrixCharset};
use crate::ui::canvas::Canvas;
use serde::{Deserialize, Deserializer, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum BackgroundFill {
    #[default]
    Inherit,
    Transparent,
    Solid(String),
}

impl Serialize for BackgroundFill {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Inherit => serializer.serialize_str("inherit"),
            Self::Transparent => serializer.serialize_str("transparent"),
            Self::Solid(c) => serializer.serialize_str(c),
        }
    }
}

impl<'de> Deserialize<'de> for BackgroundFill {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        let low = s.trim().to_ascii_lowercase();
        match low.as_str() {
            "" | "inherit" => Ok(Self::Inherit),
            "transparent" | "reset" => Ok(Self::Transparent),
            _ => Ok(Self::Solid(s.trim().to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum GradientDirection {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContainerGradient {
    pub direction: GradientDirection,
    pub colors: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum EffectPolicy {
    #[default]
    Exclude,
    Allow,
    Isolated,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ContainerBackdrop {
    pub dim: f32,
    pub blur: u8,
    pub tint: Option<String>,
}

impl Default for ContainerBackdrop {
    fn default() -> Self {
        Self {
            dim: 0.0,
            blur: 0,
            tint: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct ContainerStyle {
    pub background: BackgroundFill,
    pub foreground: Option<String>,
    pub border_color: Option<String>,
    pub border_style: Option<BorderStyle>,
    pub gradient: Option<ContainerGradient>,
    pub opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<ContainerBackdrop>,
    pub effects: EffectPolicy,
    pub animation: Option<String>,
}

/// Interface region in which a container is placed by the automatic layout engine.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum LayoutRegion {
    Top,
    Left,
    #[default]
    #[serde(alias = "center", alias = "flow")]
    Main,
    Right,
    Bottom,
}

impl LayoutRegion {
    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Left => "left",
            Self::Main => "main",
            Self::Right => "right",
            Self::Bottom => "bottom",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "top" | "header" => Some(Self::Top),
            "left" => Some(Self::Left),
            "main" | "center" | "flow" | "body" => Some(Self::Main),
            "right" => Some(Self::Right),
            "bottom" | "footer" => Some(Self::Bottom),
            _ => None,
        }
    }
}

/// Logical binary tile tree. The tree stores only IDs and split policy; terminal rectangles are
/// always calculated by the Rust layout engine at render time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum MosaicNode {
    Leaf {
        id: String,
    },
    Split {
        direction: MosaicDirection,
        ratio: f32,
        first: Box<MosaicNode>,
        second: Box<MosaicNode>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MosaicDirection {
    #[default]
    Auto,
    Horizontal,
    Vertical,
}

impl MosaicNode {
    pub fn collect_ids(&self, ids: &mut Vec<String>) {
        match self {
            Self::Leaf { id } => ids.push(id.clone()),
            Self::Split { first, second, .. } => {
                first.collect_ids(ids);
                second.collect_ids(ids);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContainerSize {
    #[default]
    Auto,
    Fixed(u16),
    Percent(u16),
    Fill(u16),
}

impl Serialize for ContainerSize {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => serializer.serialize_str("auto"),
            Self::Fixed(n) => serializer.serialize_u16(*n),
            Self::Percent(p) => serializer.serialize_str(&format!("{p}%")),
            Self::Fill(1) => serializer.serialize_str("fill"),
            Self::Fill(w) => serializer.serialize_str(&format!("fill({w})")),
        }
    }
}

impl<'de> Deserialize<'de> for ContainerSize {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Num(u16),
            Text(String),
        }

        match Raw::deserialize(deserializer)? {
            Raw::Num(n) => Ok(Self::Fixed(n)),
            Raw::Text(s) => {
                let t = s.trim().to_ascii_lowercase();
                if t.is_empty() || t == "auto" {
                    return Ok(Self::Auto);
                }
                if t == "fill" {
                    return Ok(Self::Fill(1));
                }
                if let Some(inner) = t.strip_prefix("fill(").and_then(|v| v.strip_suffix(')')) {
                    let weight: u16 = inner
                        .trim()
                        .parse()
                        .map_err(|_| serde::de::Error::custom("invalid fill weight"))?;
                    return Ok(Self::Fill(weight.max(1)));
                }
                if let Some(pct) = t.strip_suffix('%') {
                    let val: u16 = pct
                        .trim()
                        .parse()
                        .map_err(|_| serde::de::Error::custom("invalid percentage size"))?;
                    return Ok(Self::Percent(val.min(100)));
                }
                let val: u16 = t
                    .parse()
                    .map_err(|_| serde::de::Error::custom("invalid size specification"))?;
                Ok(Self::Fixed(val))
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ContainerBorderConfig {
    pub enabled: bool,
    pub style: Option<BorderStyle>,
    pub color: Option<String>,
    pub title: Option<String>,
}

impl ContainerBorderConfig {
    pub fn titled(title: impl Into<String>) -> Self {
        Self {
            enabled: true,
            style: None,
            color: None,
            title: Some(title.into()),
        }
    }

    pub fn is_default(&self) -> bool {
        !self.enabled && self.style.is_none() && self.color.is_none() && self.title.is_none()
    }
}

/// Resolves the effective border for one container. A local table replaces the global table;
/// container-style border fields are applied last. A missing style remains unset so the renderer
/// can use the active theme's customized glyph set; the theme preset still controls visibility.
pub fn resolve_container_border(
    global: &ContainerBorderConfig,
    local: Option<&ContainerBorderConfig>,
    style_override: Option<&ContainerStyle>,
    theme_style: BorderStyle,
) -> ContainerBorderConfig {
    let mut resolved = local.cloned().unwrap_or_else(|| global.clone());

    if let Some(color) = style_override.and_then(|style| style.border_color.as_ref()) {
        resolved.color = Some(color.clone());
    }
    if let Some(style) = style_override.and_then(|style| style.border_style) {
        resolved.style = Some(style);
        resolved.enabled = style != BorderStyle::None;
    }

    if resolved.style == Some(BorderStyle::None)
        || (resolved.style.is_none() && theme_style == BorderStyle::None)
    {
        resolved.enabled = false;
    }

    resolved
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ComponentCategory {
    #[default]
    Static,
    Dynamic,
    Animated,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ComponentKind {
    // Static
    #[default]
    Text,
    AsciiLogo,
    Separator,
    Greeting,
    // Dynamic
    Cpu,
    Memory,
    Temperature,
    Processes,
    Network,
    Uptime,
    Graph,
    System,
    Hardware,
    Environment,
    Terminal,
    Storage,
    Activity,
    Session,
    Header,
    Telemetry,
    // Animated / Procedural / Lua Canvas
    Spinner,
    Typewriter,
    Matrix,
    Particles,
    Frames,
    AsciiObject,
    Canvas,
}

impl ComponentKind {
    pub fn expected_category(self) -> ComponentCategory {
        match self {
            Self::Text | Self::AsciiLogo | Self::Separator | Self::Greeting => {
                ComponentCategory::Static
            }
            Self::Cpu
            | Self::Memory
            | Self::Temperature
            | Self::Processes
            | Self::Network
            | Self::Uptime
            | Self::Graph
            | Self::System
            | Self::Hardware
            | Self::Environment
            | Self::Terminal
            | Self::Storage
            | Self::Activity
            | Self::Session
            | Self::Header => ComponentCategory::Dynamic,
            Self::Telemetry => ComponentCategory::Dynamic,
            Self::Spinner
            | Self::Typewriter
            | Self::Matrix
            | Self::Particles
            | Self::Frames
            | Self::AsciiObject
            | Self::Canvas => ComponentCategory::Animated,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Header => "header",
            Self::Telemetry => "telemetry",
            Self::Greeting => "greeting",
            Self::System => "system",
            Self::Hardware => "hardware",
            Self::Environment => "environment",
            Self::Terminal => "terminal",
            Self::Storage => "storage",
            Self::Activity => "activity",
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Temperature => "temperature",
            Self::Processes => "processes",
            Self::Network => "network",
            Self::Uptime => "uptime",
            Self::Session => "session",
            Self::Graph => "graph",
            Self::AsciiLogo => "ascii_logo",
            Self::Separator => "separator",
            Self::Text => "text",
            Self::Spinner => "spinner",
            Self::Typewriter => "typewriter",
            Self::Matrix => "matrix",
            Self::Particles => "particles",
            Self::Frames => "frames",
            Self::AsciiObject => "ascii_object",
            Self::Canvas => "canvas",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct ComponentContent {
    pub text: Option<String>,
    pub title: Option<String>,
    pub preset: Option<String>,
    pub script: Option<String>,
    pub frames: Vec<String>,
    pub fields: Option<Vec<String>>,
    pub metric: Option<String>,
    pub separator_char: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ComponentAnimationConfig {
    pub fps: Option<u32>,
    pub speed: f32,
    pub loop_anim: bool,
    pub style: Option<String>,
    pub charset: Option<MatrixCharset>,
    pub density: Option<f32>,
}

impl Default for ComponentAnimationConfig {
    fn default() -> Self {
        Self {
            fps: None,
            speed: 1.0,
            loop_anim: true,
            style: None,
            charset: None,
            density: None,
        }
    }
}

/// Dumped Lua bytecode callbacks for inline container `init` / `update` / `render` / `resize` functions.
/// Loaded into an isolated per-container Lua VM so scripts can never access other containers' canvases.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct InlineLuaScript {
    pub init_chunk: Option<Vec<u8>>,
    pub update_chunk: Option<Vec<u8>>,
    pub render_chunk: Option<Vec<u8>>,
    pub resize_chunk: Option<Vec<u8>>,
    pub on_event_chunk: Option<Vec<u8>>,
    /// JSON-compatible configuration copied into `ctx.state` for isolated callbacks.
    /// Callback bytecode is loaded in a fresh VM, so Lua closure upvalues are not retained.
    pub fields: Option<Vec<String>>,
}

/// Independent, non-nestable UI container.
/// Each container owns an isolated rendering canvas and cannot contain child containers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ContainerConfig {
    #[serde(alias = "id")]
    pub name: String,
    pub description: String,
    pub visible: bool,
    pub region: LayoutRegion,
    pub order: i32,
    pub row: Option<u16>,
    pub width: ContainerSize,
    pub height: ContainerSize,
    pub min_width: Option<u16>,
    pub max_width: Option<u16>,
    pub min_height: Option<u16>,
    pub max_height: Option<u16>,
    pub padding: u16,
    pub transparent: bool,
    pub align: Align,
    /// Optional complete override; `None` inherits `Config::border`.
    pub border: Option<ContainerBorderConfig>,
    pub color: Option<String>,
    pub background: Option<String>,
    pub gradient: Option<ContainerGradient>,
    pub opacity: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<ContainerBackdrop>,
    pub font: Option<String>,
    pub graph_style: Option<GraphStyle>,
    pub effects: EffectPolicy,
    pub category: ComponentCategory,
    #[serde(rename = "type", alias = "kind")]
    pub kind: ComponentKind,
    pub content: ComponentContent,
    pub animation: Option<ComponentAnimationConfig>,
    pub refresh_ms: Option<u64>,
    pub inline_lua: Option<InlineLuaScript>,
    pub focusable: Option<bool>,
    pub focus_order: Option<i32>,
    /// The single native Canvas owned exclusively by this Container.
    pub canvas: Canvas,
}

impl Default for ContainerConfig {
    fn default() -> Self {
        Self {
            name: "container".to_string(),
            description: String::new(),
            visible: true,
            region: LayoutRegion::Main,
            order: 0,
            row: None,
            width: ContainerSize::Auto,
            height: ContainerSize::Auto,
            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            padding: 0,
            transparent: false,
            align: Align::Left,
            border: None,
            color: None,
            background: None,
            gradient: None,
            opacity: None,
            backdrop: None,
            font: None,
            graph_style: None,
            effects: EffectPolicy::Exclude,
            category: ComponentCategory::Static,
            kind: ComponentKind::Text,
            content: ComponentContent::default(),
            animation: None,
            refresh_ms: None,
            inline_lua: None,
            focusable: None,
            focus_order: None,
            canvas: Canvas::new_for_container("container"),
        }
    }
}

impl ContainerConfig {
    /// Ensures the Container's owned Canvas records this Container as its authoritative owner.
    pub fn sync_canvas_owner(&mut self) {
        self.canvas.set_owner(&self.name);
    }

    /// Returns an immutable reference to this Container's owned Canvas.
    pub fn canvas(&self) -> &Canvas {
        &self.canvas
    }

    /// Returns a mutable reference to this Container's owned Canvas, keeping ownership synced.
    pub fn canvas_mut(&mut self) -> &mut Canvas {
        self.canvas.set_owner(&self.name);
        &mut self.canvas
    }
}

pub fn collect_container_names(containers: &[ContainerConfig], out: &mut Vec<String>) {
    for c in containers {
        out.push(c.name.clone());
    }
}

pub fn has_container(containers: &[ContainerConfig], name: &str) -> bool {
    containers.iter().any(|c| c.name == name)
}

pub fn find_container<'a>(
    containers: &'a [ContainerConfig],
    name: &str,
) -> Option<&'a ContainerConfig> {
    containers.iter().find(|c| c.name == name)
}

pub fn remove_container(containers: &mut Vec<ContainerConfig>, name: &str) -> bool {
    let before = containers.len();
    containers.retain(|c| c.name != name);
    containers.len() != before
}

pub fn toggle_container_visible(containers: &mut [ContainerConfig], name: &str) -> Option<bool> {
    if let Some(c) = containers.iter_mut().find(|c| c.name == name) {
        c.visible = !c.visible;
        Some(c.visible)
    } else {
        None
    }
}
