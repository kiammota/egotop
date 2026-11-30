use crate::animation::backgrounds::BackgroundLayerSpec;
use crate::animation::easing::EasingCurve;
use crate::animation::geometry::{GeometryRenderer, ShapePrimitive};
use crate::animation::scene::{CoordValue, LayerSpec};
use crate::animation::text_fx::{TextDirection, TextEffectKind};
use crate::animation::timeline::{LoopConfig, LoopMode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub const CURRENT_ANIMATION_SCHEMA_VERSION: u32 = 2;
pub const MAX_LAYERS: usize = 16;
pub const MAX_TRACKS: usize = 32;
pub const MAX_BACKGROUNDS: usize = 8;
pub const MAX_KEYFRAMES_PER_TRACK: usize = 64;
pub const MAX_PARTICLES_PER_TRACK: usize = 500;
pub const MAX_PATH_POINTS: usize = 128;
pub const MAX_ANIMATION_DURATION_MS: u64 = 300_000;
pub const MAX_ASSET_BYTES: u64 = 65_536;


#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum DeclarativeStepEffect {
    CrtLine,
    Curtains,
    #[default]
    Fade,
    Slide,
    MatrixScramble,
    Flash,
    CursorExpand,
    Pause,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum EasingKind {
    Linear,
    EaseIn,
    EaseOut,
    #[default]
    EaseInOut,
}

impl EasingKind {
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Self::Linear => EasingCurve::Linear.apply(t),
            Self::EaseIn => EasingCurve::EaseIn.apply(t),
            Self::EaseOut => EasingCurve::EaseOut.apply(t),
            Self::EaseInOut => EasingCurve::EaseInOut.apply(t),
        }
    }

    pub fn into_curve(self) -> EasingCurve {
        match self {
            Self::Linear => EasingCurve::Linear,
            Self::EaseIn => EasingCurve::EaseIn,
            Self::EaseOut => EasingCurve::EaseOut,
            Self::EaseInOut => EasingCurve::EaseInOut,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StepTarget {
    Screen,
    #[default]
    Window,
    Content,
    Overlay,
    Background,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum StepDirection {
    Left,
    Right,
    Top,
    Bottom,
    #[default]
    Center,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DeclarativeStep {
    pub effect: DeclarativeStepEffect,
    pub duration_ms: u64,
    pub easing: EasingKind,
    pub target: StepTarget,
    pub direction: StepDirection,
    pub color: Option<String>,
    pub chars: Option<String>,
    pub intensity: f32,
}

impl Default for DeclarativeStep {
    fn default() -> Self {
        Self {
            effect: DeclarativeStepEffect::Fade,
            duration_ms: 400,
            easing: EasingKind::EaseInOut,
            target: StepTarget::Window,
            direction: StepDirection::Center,
            color: None,
            chars: None,
            intensity: 1.0,
        }
    }
}

/// Legacy schema v1 declarative animation manifest (backwards-compatible with `[[steps]]`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DeclarativeAnimation {
    pub schema_version: u32,
    pub name: String,
    pub display_name: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub steps: Vec<DeclarativeStep>,
}

impl Default for DeclarativeAnimation {
    fn default() -> Self {
        Self {
            schema_version: 1,
            name: "custom".to_string(),
            display_name: None,
            author: None,
            description: None,
            steps: Vec::new(),
        }
    }
}

impl DeclarativeAnimation {
    pub fn total_duration_secs(&self) -> f32 {
        let total_ms: u64 = self.steps.iter().map(|s| s.duration_ms.max(1)).sum();
        (total_ms as f32 / 1000.0).max(0.05)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version == 0 {
            return Err("schema_version must be >= 1".to_string());
        }
        if self.steps.is_empty() {
            return Err("animation must define at least one [[steps]] entry".to_string());
        }
        Ok(())
    }

    /// Converts a legacy v1 step sequence into a unified `AnimationDefinition`.
    pub fn into_definition(self) -> AnimationDefinition {
        let mut cursor_ms = 0u64;
        let mut tracks = Vec::with_capacity(self.steps.len());
        let mut max_duration = 0u64;
        for (idx, step) in self.steps.iter().enumerate() {
            let dur = step.duration_ms;
            let track = TrackSpec {
                id: format!("step_{idx}"),
                kind: TrackKind::Transition,
                layer: Some("transition".to_string()),
                z_index: 100 + idx as i32,
                effect: Some(step.effect),
                transition_easing: step.easing.into_curve(),
                target: step.target,
                transition_direction: step.direction,
                color: step.color.clone(),
                chars: step.chars.clone(),
                intensity: step.intensity,
                start_ms: cursor_ms,
                duration_ms: Some(dur),
                ..TrackSpec::default()
            };
            cursor_ms = cursor_ms.saturating_add(dur.max(1));
            max_duration = max_duration.max(cursor_ms);
            tracks.push(track);
        }

        let is_instant = self
            .steps
            .iter()
            .all(|s| s.duration_ms == 0 || s.effect == DeclarativeStepEffect::Pause);

        AnimationDefinition {
            schema_version: self.schema_version,
            name: self.name,
            display_name: self.display_name,
            author: self.author,
            description: self.description,
            duration_ms: if is_instant { 0 } else { max_duration },
            fps: 30,
            speed: 1.0,
            target: StepTarget::Window,
            mode: AnimationRenderMode::Transition,
            loop_cfg: LoopConfig::default(),
            layers: vec![LayerSpec {
                id: "transition".to_string(),
                z_index: 100,
                visible: true,
                opacity: 1.0,
            }],
            tracks,
            backgrounds: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnimationRenderMode {
    #[default]
    Scene,
    Transition,
    Composite,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrackKind {
    #[default]
    Shape,
    Text,
    Ascii,
    Particles,
    Transition,
    Background,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum MorphTransitionMode {
    #[default]
    Morph,
    Snap,
    Fade,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct KeyframeSpec {
    pub at_ms: u64,
    pub shape: Option<ShapePrimitive>,
    pub sides: Option<u16>,
    pub path: Option<Vec<[f32; 2]>>,
    pub position: Option<[CoordValue; 2]>,
    pub size: Option<[CoordValue; 2]>,
    pub color: Option<String>,
    pub fill_color: Option<String>,
    pub rotation: Option<f32>,
    pub scale: Option<f32>,
    pub opacity: Option<f32>,
    pub intensity: Option<f32>,
    pub speed: Option<f32>,
    pub visible: Option<bool>,
    pub text: Option<String>,
    pub frame: Option<usize>,
    pub transition: MorphTransitionMode,
    pub easing: EasingCurve,
}

impl Default for KeyframeSpec {
    fn default() -> Self {
        Self {
            at_ms: 0,
            shape: None,
            sides: None,
            path: None,
            position: None,
            size: None,
            color: None,
            fill_color: None,
            rotation: None,
            scale: None,
            opacity: None,
            intensity: None,
            speed: None,
            visible: None,
            text: None,
            frame: None,
            transition: MorphTransitionMode::Morph,
            easing: EasingCurve::EaseInOut,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TrackSpec {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: TrackKind,
    pub layer: Option<String>,
    pub z_index: i32,
    pub visible: bool,
    pub opacity: f32,
    pub position: [CoordValue; 2],
    pub size: [CoordValue; 2],
    pub color: Option<String>,
    pub fill_color: Option<String>,
    pub rotation: f32,
    pub scale: f32,
    pub speed: f32,
    pub intensity: f32,
    // Geometry properties
    pub primitive: ShapePrimitive,
    pub sides: u16,
    pub renderer: GeometryRenderer,
    pub fill: bool,
    pub stroke: bool,
    pub stroke_char: String,
    pub fill_char: String,
    pub path: Vec<[f32; 2]>,
    // Text properties
    pub text: Option<String>,
    pub text_effect: TextEffectKind,
    pub direction: TextDirection,
    pub palette: Vec<String>,
    pub chars: Option<String>,
    // ASCII / Particle properties
    pub asset: Option<String>,
    pub sprite: Option<String>,
    pub frames: Vec<String>,
    pub count: usize,
    // Transition step properties
    pub effect: Option<DeclarativeStepEffect>,
    pub transition_easing: EasingCurve,
    pub target: StepTarget,
    pub transition_direction: StepDirection,
    pub start_ms: u64,
    pub duration_ms: Option<u64>,
    // Keyframes
    pub keyframes: Vec<KeyframeSpec>,
}

impl Default for TrackSpec {
    fn default() -> Self {
        Self {
            id: "track".to_string(),
            kind: TrackKind::Shape,
            layer: None,
            z_index: 10,
            visible: true,
            opacity: 1.0,
            position: [CoordValue::default(), CoordValue::default()],
            size: [CoordValue::Cells(20.0), CoordValue::Cells(12.0)],
            color: None,
            fill_color: None,
            rotation: 0.0,
            scale: 1.0,
            speed: 1.0,
            intensity: 1.0,
            primitive: ShapePrimitive::Circle,
            sides: 6,
            renderer: GeometryRenderer::Braille,
            fill: false,
            stroke: true,
            stroke_char: "*".to_string(),
            fill_char: "#".to_string(),
            path: Vec::new(),
            text: None,
            text_effect: TextEffectKind::None,
            direction: TextDirection::Left,
            palette: Vec::new(),
            chars: None,
            asset: None,
            sprite: None,
            frames: Vec::new(),
            count: 36,
            effect: None,
            transition_easing: EasingCurve::EaseInOut,
            target: StepTarget::Window,
            transition_direction: StepDirection::Center,
            start_ms: 0,
            duration_ms: None,
            keyframes: Vec::new(),
        }
    }
}

/// Unified declarative animation definition shared identically by bundled and community packages.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationDefinition {
    pub schema_version: u32,
    pub name: String,
    pub display_name: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub duration_ms: u64,
    pub fps: u32,
    pub speed: f32,
    pub target: StepTarget,
    pub mode: AnimationRenderMode,
    pub loop_cfg: LoopConfig,
    pub layers: Vec<LayerSpec>,
    pub tracks: Vec<TrackSpec>,
    pub backgrounds: Vec<BackgroundLayerSpec>,
}

impl AnimationDefinition {

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version == 0 || self.schema_version > CURRENT_ANIMATION_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported schema_version {} (supported: 1..={CURRENT_ANIMATION_SCHEMA_VERSION})",
                self.schema_version
            ));
        }
        if self.name.trim().is_empty() {
            return Err("Animation name cannot be empty".to_string());
        }
        if self.fps == 0 || self.fps > 120 {
            return Err(format!("fps must be within 1..=120 (got {})", self.fps));
        }
        if self.duration_ms > MAX_ANIMATION_DURATION_MS {
            return Err(format!(
                "duration_ms {} exceeds limit {MAX_ANIMATION_DURATION_MS}",
                self.duration_ms
            ));
        }
        if self.layers.len() > MAX_LAYERS {
            return Err(format!("Too many layers (max {MAX_LAYERS})"));
        }
        if self.tracks.len() > MAX_TRACKS {
            return Err(format!("Too many tracks (max {MAX_TRACKS})"));
        }
        if self.backgrounds.len() > MAX_BACKGROUNDS {
            return Err(format!(
                "Too many background layers (max {MAX_BACKGROUNDS})"
            ));
        }
        if self.tracks.is_empty() && self.backgrounds.is_empty() {
            return Err(
                "Animation must define at least one [[tracks]], [[backgrounds]], or [[steps]] entry"
                    .to_string(),
            );
        }
        for track in &self.tracks {
            if track.keyframes.len() > MAX_KEYFRAMES_PER_TRACK {
                return Err(format!(
                    "Track '{}' exceeds max {MAX_KEYFRAMES_PER_TRACK} keyframes",
                    track.id
                ));
            }
            if track.count > MAX_PARTICLES_PER_TRACK {
                return Err(format!(
                    "Track '{}' particle count {} exceeds max {MAX_PARTICLES_PER_TRACK}",
                    track.id, track.count
                ));
            }
            if track.path.len() > MAX_PATH_POINTS {
                return Err(format!(
                    "Track '{}' path points exceed max {MAX_PATH_POINTS}",
                    track.id
                ));
            }
            if let Some(asset) = &track.asset {
                validate_safe_asset_path(asset)?;
            }
            for kf in &track.keyframes {
                if let Some(p) = &kf.path
                    && p.len() > MAX_PATH_POINTS
                {
                    return Err(format!(
                        "Keyframe path points exceed max {MAX_PATH_POINTS} in track '{}'",
                        track.id
                    ));
                }
            }
        }
        for bg in &self.backgrounds {
            if let Some(asset) = &bg.asset {
                validate_safe_asset_path(asset)?;
            }
        }
        Ok(())
    }

    pub fn is_looping(&self) -> bool {
        matches!(
            self.loop_cfg.mode,
            LoopMode::Infinite | LoopMode::Repeat | LoopMode::PingPong
        )
    }

    pub fn has_scene_elements(&self) -> bool {
        self.tracks
            .iter()
            .any(|t| !matches!(t.kind, TrackKind::Transition))
            || !self.backgrounds.is_empty()
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageOrigin {
    Bundled,
    Community {
        root_dir: Option<PathBuf>,
        manifest_path: PathBuf,
    },
}

/// Self-contained animation package with manifest, validated relative assets, and origin metadata.
#[derive(Debug, Clone)]
pub struct AnimationPackage {
    pub definition: AnimationDefinition,
    pub origin: PackageOrigin,
    pub assets: BTreeMap<String, String>,
    pub has_preview: bool,
}

/// Validates that an asset reference stays strictly relative inside its package directory.
pub fn validate_safe_asset_path(raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Asset path cannot be empty".to_string());
    }
    if trimmed.len() > 128
        || trimmed.contains('\0')
        || trimmed.contains("://")
        || trimmed.contains('\\')
    {
        return Err(format!("Unsafe asset path '{raw}'"));
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        return Err(format!("Absolute asset path is forbidden: '{raw}'"));
    }
    for comp in p.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "Path traversal in asset reference is forbidden: '{raw}'"
                ));
            }
        }
    }
    Ok(())
}
