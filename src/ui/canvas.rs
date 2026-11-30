use crate::config::Align;
use crate::config::schema::is_valid_color_spec;
use crate::ui::components::{
    ComponentAnimationStore, blit_isolated_canvas, render_animation_node_in_allocation,
};
use crate::ui::theme::{blend_color, parse_color};
use crate::ui::widgets::{RenderContext, apply_color_opacity};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthChar;

/// Tiling direction used by a Container-owned `Canvas` to distribute its child nodes.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum LayoutDirection {
    #[default]
    Vertical,
    Horizontal,
}

impl LayoutDirection {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "vertical" | "v" | "column" => Ok(Self::Vertical),
            "horizontal" | "h" | "row" => Ok(Self::Horizontal),
            other => Err(format!(
                "Invalid canvas layout direction '{other}' (expected 'horizontal' or 'vertical')"
            )),
        }
    }
}

/// Text alignment within a node's allocated Canvas region.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TextAlignment {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl TextAlignment {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "left" => Ok(Self::Left),
            "center" => Ok(Self::Center),
            "right" => Ok(Self::Right),
            "justify" => Ok(Self::Justify),
            other => Err(format!(
                "Invalid alignment '{other}' (expected 'left', 'center', 'right', or 'justify')"
            )),
        }
    }
}

impl From<Align> for TextAlignment {
    fn from(value: Align) -> Self {
        match value {
            Align::Left => Self::Left,
            Align::Center => Self::Center,
            Align::Right => Self::Right,
        }
    }
}

/// Color and opacity configuration for node foreground/background compositing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ColorStyle {
    pub color: Option<String>,
    pub opacity: f32,
}

impl Default for ColorStyle {
    fn default() -> Self {
        Self {
            color: None,
            opacity: 1.0,
        }
    }
}

impl ColorStyle {
    pub fn new(color: impl Into<String>, opacity: f32) -> Result<Self, String> {
        let color = color.into();
        if !color.trim().is_empty() && !is_valid_color_spec(&color) {
            return Err(format!(
                "Invalid color '{color}' (use #RRGGBB, a named color, or 'reset')"
            ));
        }
        if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
            return Err(format!(
                "Invalid opacity {opacity} (expected a finite number in 0.0..=1.0)"
            ));
        }
        Ok(Self {
            color: if color.trim().is_empty() {
                None
            } else {
                Some(color)
            },
            opacity,
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(c) = &self.color
            && !c.trim().is_empty()
            && !is_valid_color_spec(c)
        {
            return Err(format!(
                "Invalid color '{c}' (use #RRGGBB, a named color, or 'reset')"
            ));
        }
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity) {
            return Err(format!(
                "Invalid opacity {} (expected 0.0..=1.0)",
                self.opacity
            ));
        }
        Ok(())
    }
}

/// Per-node layout preferences consumed by the Canvas automatic tiling engine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NodeLayout {
    pub weight: f32,
    pub min_size: Option<u16>,
    pub max_size: Option<u16>,
    pub align: Option<TextAlignment>,
}

impl Default for NodeLayout {
    fn default() -> Self {
        Self {
            weight: 1.0,
            min_size: None,
            max_size: None,
            align: None,
        }
    }
}

impl NodeLayout {
    pub fn validate(&self) -> Result<(), String> {
        if !self.weight.is_finite() || self.weight <= 0.0 {
            return Err(format!(
                "Node layout weight must be a finite number > 0 (got {})",
                self.weight
            ));
        }
        if let (Some(min_s), Some(max_s)) = (self.min_size, self.max_size)
            && min_s > max_s
        {
            return Err(format!(
                "Node layout min_size ({min_s}) cannot exceed max_size ({max_s})"
            ));
        }
        Ok(())
    }
}

/// Canvas-level tiling configuration owned by a Container's Canvas.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CanvasLayoutConfig {
    pub direction: LayoutDirection,
    pub gap: u16,
}

impl Default for CanvasLayoutConfig {
    fn default() -> Self {
        Self {
            direction: LayoutDirection::Vertical,
            gap: 0,
        }
    }
}

/// Native Rust text node rendered strictly within the region allocated by its owning Canvas.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TextNode {
    pub content: String,
    pub alignment: TextAlignment,
    pub wrap: bool,
    pub foreground: ColorStyle,
    pub background: Option<ColorStyle>,
    pub layout: NodeLayout,
}

impl Default for TextNode {
    fn default() -> Self {
        Self {
            content: String::new(),
            alignment: TextAlignment::Left,
            wrap: true,
            foreground: ColorStyle::default(),
            background: None,
            layout: NodeLayout::default(),
        }
    }
}

impl TextNode {
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            ..Self::default()
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.foreground.validate()?;
        if let Some(bg) = &self.background {
            bg.validate()?;
        }
        self.layout.validate()?;
        Ok(())
    }

    /// Module-private render: only `Canvas` may invoke node rendering within a validated allocation.
    fn render_in_allocation(
        &self,
        buf: &mut Buffer,
        alloc: Rect,
        container_bg: Color,
        ctx: &RenderContext,
    ) {
        if alloc.width == 0 || alloc.height == 0 {
            return;
        }

        let effective_align = self.layout.align.unwrap_or(self.alignment);
        let default_fg = ctx.theme.text;
        let raw_fg = self
            .foreground
            .color
            .as_deref()
            .map(|c| parse_color(c, default_fg))
            .unwrap_or(default_fg);
        let fg_opacity = self.foreground.opacity.clamp(0.0, 1.0);

        let bg_spec = self.background.as_ref().map(|bg| {
            let raw = bg
                .color
                .as_deref()
                .map(|c| parse_color(c, container_bg))
                .unwrap_or(container_bg);
            (raw, bg.opacity.clamp(0.0, 1.0))
        });

        // Paint optional node background across the node's allocated surface without touching
        // any cell outside `alloc`. When `background` is None, preserve the container's background.
        if let Some((raw_bg, bg_opacity)) = bg_spec
            && bg_opacity > 0.0
        {
            for dy in 0..alloc.height {
                for dx in 0..alloc.width {
                    if let Some(cell) = buf.cell_mut((alloc.x + dx, alloc.y + dy)) {
                        let base_bg = if cell.bg != Color::Reset {
                            cell.bg
                        } else {
                            container_bg
                        };
                        let composited_bg = composite_color(base_bg, raw_bg, bg_opacity);
                        cell.set_bg(composited_bg);
                    }
                }
            }
        }

        let visual_lines = layout_text_lines(&self.content, alloc.width as usize, self.wrap);

        for (row_idx, vline) in visual_lines.iter().enumerate() {
            if row_idx >= alloc.height as usize {
                break;
            }
            let y = alloc.y + row_idx as u16;
            let clusters = if effective_align == TextAlignment::Justify && !vline.is_last_in_para {
                justify_line_clusters(&vline.clusters, alloc.width as usize)
            } else {
                vline.clusters.clone()
            };

            let line_width: usize = clusters.iter().map(|c| c.width).sum();
            let start_col: u16 = match effective_align {
                TextAlignment::Left | TextAlignment::Justify => 0,
                TextAlignment::Center => {
                    (alloc.width as usize).saturating_sub(line_width) as u16 / 2
                }
                TextAlignment::Right => (alloc.width as usize).saturating_sub(line_width) as u16,
            };

            let mut col = start_col;
            for cluster in &clusters {
                if cluster.width == 0 {
                    continue;
                }
                let w = cluster.width as u16;
                if col.saturating_add(w) > alloc.width {
                    break;
                }
                if let Some(cell) = buf.cell_mut((alloc.x + col, y)) {
                    let eff_bg = if cell.bg != Color::Reset {
                        cell.bg
                    } else {
                        container_bg
                    };
                    let composited_fg = composite_color(eff_bg, raw_fg, fg_opacity);
                    cell.set_symbol(&cluster.glyph);
                    cell.set_fg(composited_fg);
                }
                // For double-width characters, clear the trailing cell so no stale glyph bleeds.
                if w == 2
                    && col + 1 < alloc.width
                    && let Some(trail) = buf.cell_mut((alloc.x + col + 1, y))
                {
                    trail.set_symbol("");
                }
                col = col.saturating_add(w);
            }
        }
    }
}

/// Supported native animation kinds for `AnimationNode`, backed by the existing animation engine.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnimationNodeKind {
    #[default]
    Spinner,
    Typewriter,
    Matrix,
    Particles,
    Frames,
    AsciiObject,
    Script,
}

impl AnimationNodeKind {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "spinner" => Ok(Self::Spinner),
            "typewriter" => Ok(Self::Typewriter),
            "matrix" => Ok(Self::Matrix),
            "particles" => Ok(Self::Particles),
            "frames" => Ok(Self::Frames),
            "ascii_object" | "asciiobject" => Ok(Self::AsciiObject),
            "script" | "canvas" | "lua" => Ok(Self::Script),
            other => Err(format!(
                "Invalid animation node type '{other}' (expected 'spinner', 'typewriter', 'matrix', 'particles', 'frames', 'ascii_object', or 'script')"
            )),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Spinner => "spinner",
            Self::Typewriter => "typewriter",
            Self::Matrix => "matrix",
            Self::Particles => "particles",
            Self::Frames => "frames",
            Self::AsciiObject => "ascii_object",
            Self::Script => "script",
        }
    }
}

/// Native Rust animation node rendered inside its Canvas allocation via the existing animation engine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnimationNode {
    #[serde(rename = "type")]
    pub kind: AnimationNodeKind,
    pub style: Option<String>,
    pub script: Option<String>,
    pub text: Option<String>,
    pub frames: Vec<String>,
    pub fps: Option<u32>,
    pub speed: f32,
    pub density: Option<f32>,
    pub loop_anim: bool,
    pub color: Option<String>,
    pub alignment: TextAlignment,
    pub layout: NodeLayout,
}

impl Default for AnimationNode {
    fn default() -> Self {
        Self {
            kind: AnimationNodeKind::Spinner,
            style: None,
            script: None,
            text: None,
            frames: Vec::new(),
            fps: None,
            speed: 1.0,
            density: None,
            loop_anim: true,
            color: None,
            alignment: TextAlignment::Center,
            layout: NodeLayout::default(),
        }
    }
}

impl AnimationNode {
    pub fn new(kind: AnimationNodeKind) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(fps) = self.fps
            && (fps == 0 || fps > 120)
        {
            return Err(format!("AnimationNode fps must be within 1..=120 (got {fps})"));
        }
        if !self.speed.is_finite() || self.speed <= 0.0 || self.speed > 20.0 {
            return Err(format!(
                "AnimationNode speed must be within (0.0, 20.0] (got {})",
                self.speed
            ));
        }
        if let Some(d) = self.density
            && (!d.is_finite() || !(0.0..=1.0).contains(&d))
        {
            return Err(format!(
                "AnimationNode density must be within 0.0..=1.0 (got {d})"
            ));
        }
        if let Some(c) = &self.color
            && !c.trim().is_empty()
            && !is_valid_color_spec(c)
        {
            return Err(format!("Invalid animation node color '{c}'"));
        }
        self.layout.validate()?;
        Ok(())
    }

    /// Module-private render: only `Canvas` may invoke node rendering within a validated allocation.
    fn render_in_allocation(
        &self,
        buf: &mut Buffer,
        alloc: Rect,
        state_key: &str,
        anim_store: &ComponentAnimationStore,
        ctx: &RenderContext,
    ) {
        if alloc.width == 0 || alloc.height == 0 {
            return;
        }
        render_animation_node_in_allocation(buf, alloc, self, state_key, anim_store, ctx);
    }
}

/// Discriminant for inspecting a `CanvasNode`'s native type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasNodeKind {
    Text,
    Animation,
}

/// Unified typed visual node owned exclusively by a Container's `Canvas`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "node_type", rename_all = "snake_case")]
pub enum CanvasNode {
    Text(TextNode),
    Animation(AnimationNode),
}

impl CanvasNode {
    pub fn kind(&self) -> CanvasNodeKind {
        match self {
            Self::Text(_) => CanvasNodeKind::Text,
            Self::Animation(_) => CanvasNodeKind::Animation,
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Text(_) => "text",
            Self::Animation(_) => "animation",
        }
    }

    pub fn is_text(&self) -> bool {
        matches!(self, Self::Text(_))
    }

    pub fn is_animation(&self) -> bool {
        matches!(self, Self::Animation(_))
    }

    pub fn layout(&self) -> &NodeLayout {
        match self {
            Self::Text(n) => &n.layout,
            Self::Animation(n) => &n.layout,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Text(n) => n.validate(),
            Self::Animation(n) => n.validate(),
        }
    }
}

/// Computed spatial allocation for a single node inside its owning Canvas's local coordinate space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeAllocation {
    pub index: usize,
    pub rect: Rect,
}

/// Native Rust Canvas owned exclusively by a single Container.
///
/// Ownership invariants:
/// - Every `ContainerConfig` owns exactly one `Canvas`.
/// - Every `Canvas` records its owning container ID and cannot be constructed or rendered without one.
/// - Every `CanvasNode` belongs exclusively to the `Canvas` that owns it and cannot render directly to the terminal.
/// - `Canvas` operates strictly on abstract dimensions supplied by its owning Container.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Canvas {
    owner_id: String,
    pub layout: CanvasLayoutConfig,
    nodes: Vec<CanvasNode>,
    #[serde(skip)]
    last_area: Option<Rect>,
    #[serde(skip)]
    cached_allocations: Vec<NodeAllocation>,
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new_for_container("container")
    }
}

impl Canvas {
    /// Constructs a Canvas bound to a specific owning Container ID.
    pub fn new_for_container(owner_id: impl Into<String>) -> Self {
        Self {
            owner_id: owner_id.into(),
            layout: CanvasLayoutConfig::default(),
            nodes: Vec::new(),
            last_area: None,
            cached_allocations: Vec::new(),
        }
    }

    /// Returns the ID of the Container that owns this Canvas.
    pub fn owner_id(&self) -> &str {
        &self.owner_id
    }

    /// Updates the owning Container ID when a container is renamed or initialized.
    pub fn set_owner(&mut self, owner_id: impl Into<String>) {
        self.owner_id = owner_id.into();
    }

    /// Adds a validated node into this Canvas, transferring ownership to the Canvas.
    pub fn add_node(&mut self, node: CanvasNode) -> Result<(), String> {
        if self.owner_id.trim().is_empty() {
            return Err("Canvas must belong to a valid Container before accepting nodes".into());
        }
        node.validate()?;
        self.nodes.push(node);
        self.invalidate_layout();
        Ok(())
    }

    /// Replaces all nodes owned by this Canvas after validating each one.
    pub fn set_nodes(&mut self, nodes: Vec<CanvasNode>) -> Result<(), String> {
        if self.owner_id.trim().is_empty() {
            return Err("Canvas must belong to a valid Container before accepting nodes".into());
        }
        for node in &nodes {
            node.validate()?;
        }
        self.nodes = nodes;
        self.invalidate_layout();
        Ok(())
    }

    /// Removes all owned nodes and clears cached layout allocations.
    pub fn clear_nodes(&mut self) {
        self.nodes.clear();
        self.invalidate_layout();
    }

    pub fn nodes(&self) -> &[CanvasNode] {
        &self.nodes
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn set_layout(&mut self, layout: CanvasLayoutConfig) {
        if self.layout != layout {
            self.layout = layout;
            self.invalidate_layout();
        }
    }

    pub fn invalidate_layout(&mut self) {
        self.last_area = None;
        self.cached_allocations.clear();
    }

    /// Deterministic state key for an animation node owned by this Canvas.
    pub fn node_state_key(container_name: &str, node_index: usize) -> String {
        format!("{container_name}::node::{node_index}")
    }

    /// Computes and caches node allocations for the given abstract container content area.
    /// Recalculates automatically whenever dimensions or nodes change.
    pub fn resolve_layout(&mut self, area: Rect) -> &[NodeAllocation] {
        if self.last_area != Some(area) || self.cached_allocations.len() != self.nodes.len() {
            self.cached_allocations = compute_canvas_layout(area, &self.nodes, &self.layout);
            self.last_area = Some(area);
        }
        &self.cached_allocations
    }

    /// Pure layout calculation without mutating cache (useful for immutable render/update passes).
    pub fn compute_allocations(&self, area: Rect) -> Vec<NodeAllocation> {
        compute_canvas_layout(area, &self.nodes, &self.layout)
    }

    /// Renders all owned nodes strictly within their calculated allocations inside the Container's
    /// local content buffer. Rejects rendering if the Canvas has no valid Container owner.
    pub fn render(
        &self,
        canvas_buf: &mut Buffer,
        local_area: Rect,
        container_bg: Color,
        anim_store: &ComponentAnimationStore,
        ctx: &RenderContext,
    ) -> Result<(), String> {
        if self.owner_id.trim().is_empty() {
            return Err("Cannot render an unowned Canvas without a parent Container".into());
        }
        if self.nodes.is_empty() || local_area.width == 0 || local_area.height == 0 {
            return Ok(());
        }

        let allocations = self.compute_allocations(local_area);
        for alloc in allocations {
            if alloc.rect.width == 0 || alloc.rect.height == 0 {
                continue;
            }
            let Some(node) = self.nodes.get(alloc.index) else {
                continue;
            };
            // Each node renders into its own isolated scratch surface sized strictly to `alloc.rect`,
            // guaranteeing no node can ever draw outside its allocated Canvas region.
            blit_isolated_canvas(canvas_buf, alloc.rect, |node_buf, node_local| {
                // Seed the isolated node surface with the Container's background so opacity
                // compositing blends accurately against the underlying Container background.
                if container_bg != Color::Reset {
                    for y in 0..node_local.height {
                        for x in 0..node_local.width {
                            if let Some(cell) = node_buf.cell_mut((x, y)) {
                                cell.set_bg(container_bg);
                            }
                        }
                    }
                }
                match node {
                    CanvasNode::Text(text_node) => {
                        text_node.render_in_allocation(node_buf, node_local, container_bg, ctx);
                    }
                    CanvasNode::Animation(anim_node) => {
                        let key = Self::node_state_key(&self.owner_id, alloc.index);
                        anim_node.render_in_allocation(node_buf, node_local, &key, anim_store, ctx);
                    }
                }
            });
        }
        Ok(())
    }
}

/// Deterministic automatic tiling layout engine for a Canvas's nodes.
///
/// Guarantees:
/// - Allocations never overlap.
/// - Allocations never exceed `area` boundaries.
/// - Equal distribution when all weights are equal (default `1.0`).
/// - Weighted distribution with `min_size` and `max_size` constraints via iterative clamping.
/// - Deterministic largest-remainder rounding with lowest-index tie breaking.
/// - Predictable proportional fallback when `sum(min_size)` exceeds available space.
pub fn compute_canvas_layout(
    area: Rect,
    nodes: &[CanvasNode],
    layout: &CanvasLayoutConfig,
) -> Vec<NodeAllocation> {
    let n = nodes.len();
    if n == 0 {
        return Vec::new();
    }
    if area.width == 0 || area.height == 0 {
        return (0..n)
            .map(|index| NodeAllocation {
                index,
                rect: Rect::new(area.x, area.y, 0, 0),
            })
            .collect();
    }

    let total_main = match layout.direction {
        LayoutDirection::Horizontal => area.width,
        LayoutDirection::Vertical => area.height,
    };

    // Determine effective gap so gaps never cause overflow or negative space.
    let gap_count = (n.saturating_sub(1)) as u16;
    let total_gap = layout.gap.saturating_mul(gap_count);
    let effective_gap = if gap_count == 0 {
        0
    } else if total_gap < total_main {
        layout.gap
    } else {
        // Insufficient space for configured gap: fall back to 0 so nodes can still receive cells.
        0
    };
    let distributable = total_main.saturating_sub(effective_gap.saturating_mul(gap_count));

    let weights: Vec<f64> = nodes
        .iter()
        .map(|node| {
            let w = node.layout().weight as f64;
            if w.is_finite() && w > 0.0 { w } else { 1.0 }
        })
        .collect();
    let mins: Vec<u16> = nodes
        .iter()
        .map(|node| node.layout().min_size.unwrap_or(0))
        .collect();
    let maxs: Vec<Option<u16>> = nodes
        .iter()
        .enumerate()
        .map(|(i, node)| node.layout().max_size.map(|m| m.max(mins[i])))
        .collect();

    let sizes = solve_constrained_sizes(distributable, &weights, &mins, &maxs);

    let mut allocations = Vec::with_capacity(n);
    let mut cursor: u16 = 0;

    for (index, &size) in sizes.iter().enumerate() {
        let rect = match layout.direction {
            LayoutDirection::Horizontal => {
                let x = area.x.saturating_add(cursor);
                let avail_w = area.right().saturating_sub(x);
                let w = size.min(avail_w);
                Rect::new(x, area.y, w, area.height)
            }
            LayoutDirection::Vertical => {
                let y = area.y.saturating_add(cursor);
                let avail_h = area.bottom().saturating_sub(y);
                let h = size.min(avail_h);
                Rect::new(area.x, y, area.width, h)
            }
        };
        allocations.push(NodeAllocation { index, rect });
        cursor = cursor.saturating_add(size);
        if index + 1 < n {
            cursor = cursor.saturating_add(effective_gap);
        }
    }

    allocations
}

fn solve_constrained_sizes(
    total: u16,
    weights: &[f64],
    mins: &[u16],
    maxs: &[Option<u16>],
) -> Vec<u16> {
    let n = weights.len();
    if n == 0 || total == 0 {
        return vec![0; n];
    }

    let min_sum: u32 = mins.iter().map(|&m| m as u32).sum();
    if min_sum > total as u32 {
        // Predictable fallback when minimums cannot all be satisfied:
        // distribute `total` proportionally to each node's minimum request (or weights if all 0).
        let fallback_weights: Vec<f64> = mins
            .iter()
            .enumerate()
            .map(|(i, &m)| if m > 0 { m as f64 } else { weights[i] })
            .collect();
        return distribute_largest_remainder(total, &fallback_weights, &vec![None; n]);
    }

    let mut locked: Vec<Option<u16>> = vec![None; n];
    let mut remaining = total;

    // Iteratively lock any node whose unconstrained weighted share violates its min or max bound.
    loop {
        let unlocked_weight_sum: f64 = (0..n)
            .filter(|&i| locked[i].is_none())
            .map(|i| weights[i])
            .sum();

        if unlocked_weight_sum <= 0.0 {
            break;
        }

        let mut changed = false;
        for i in 0..n {
            if locked[i].is_some() {
                continue;
            }
            let exact = (remaining as f64) * (weights[i] / unlocked_weight_sum);
            if exact < mins[i] as f64 {
                locked[i] = Some(mins[i]);
                remaining = remaining.saturating_sub(mins[i]);
                changed = true;
            } else if let Some(max_s) = maxs[i]
                && exact > max_s as f64
            {
                locked[i] = Some(max_s);
                remaining = remaining.saturating_sub(max_s);
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    let unlocked_indices: Vec<usize> = (0..n).filter(|&i| locked[i].is_none()).collect();
    let mut result: Vec<u16> = locked.iter().map(|opt| opt.unwrap_or(0)).collect();

    if !unlocked_indices.is_empty() && remaining > 0 {
        let sub_weights: Vec<f64> = unlocked_indices.iter().map(|&i| weights[i]).collect();
        let sub_maxs: Vec<Option<u16>> = unlocked_indices.iter().map(|&i| maxs[i]).collect();
        let distributed = distribute_largest_remainder(remaining, &sub_weights, &sub_maxs);
        for (pos, &idx) in unlocked_indices.iter().enumerate() {
            result[idx] = distributed[pos];
        }
    }

    result
}

/// Deterministic Hamilton (largest-remainder) rounding with lowest-index tie breaking.
fn distribute_largest_remainder(total: u16, weights: &[f64], maxs: &[Option<u16>]) -> Vec<u16> {
    let n = weights.len();
    if n == 0 || total == 0 {
        return vec![0; n];
    }

    let sum_w: f64 = weights.iter().sum();
    if sum_w <= 0.0 {
        return vec![0; n];
    }

    let mut sizes = vec![0u16; n];
    let mut remainders: Vec<(usize, f64)> = Vec::with_capacity(n);
    let mut assigned: u16 = 0;

    for i in 0..n {
        let exact = (total as f64) * (weights[i] / sum_w);
        let mut base = exact.floor() as u16;
        if let Some(max_s) = maxs[i] {
            base = base.min(max_s);
        }
        sizes[i] = base;
        assigned = assigned.saturating_add(base);
        remainders.push((i, exact - (base as f64)));
    }

    let mut leftover = total.saturating_sub(assigned);
    if leftover > 0 {
        // Sort by descending fractional remainder; break ties deterministically by lowest index.
        remainders.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        for (idx, _) in remainders {
            if leftover == 0 {
                break;
            }
            if let Some(max_s) = maxs[idx]
                && sizes[idx] >= max_s
            {
                continue;
            }
            sizes[idx] = sizes[idx].saturating_add(1);
            leftover -= 1;
        }
    }

    sizes
}

fn composite_color(base_bg: Color, fg_or_overlay: Color, opacity: f32) -> Color {
    let op = opacity.clamp(0.0, 1.0);
    if op >= 0.999 {
        return fg_or_overlay;
    }
    if op <= 0.001 {
        return base_bg;
    }
    if base_bg != Color::Reset {
        blend_color(base_bg, fg_or_overlay, op)
    } else {
        apply_color_opacity(fg_or_overlay, op)
    }
}

/// A single terminal-cell grapheme unit: a base character plus any trailing zero-width combining
/// marks, paired with its terminal display width (1 or 2).
#[derive(Debug, Clone)]
struct DisplayCluster {
    glyph: String,
    width: usize,
    is_space: bool,
}

#[derive(Debug, Clone)]
struct VisualLine {
    clusters: Vec<DisplayCluster>,
    is_last_in_para: bool,
}

fn segment_display_clusters(line: &str) -> Vec<DisplayCluster> {
    let mut clusters: Vec<DisplayCluster> = Vec::new();
    for ch in line.chars() {
        if ch == '\t' {
            for _ in 0..4 {
                clusters.push(DisplayCluster {
                    glyph: " ".to_string(),
                    width: 1,
                    is_space: true,
                });
            }
            continue;
        }
        let Some(w) = ch.width() else {
            // Skip non-printable control characters.
            continue;
        };
        if w == 0 {
            // Combining character: attach to the previous cluster so it shares the same terminal cell.
            if let Some(prev) = clusters.last_mut() {
                prev.glyph.push(ch);
            }
        } else {
            clusters.push(DisplayCluster {
                glyph: ch.to_string(),
                width: w,
                is_space: ch == ' ',
            });
        }
    }
    clusters
}

fn layout_text_lines(content: &str, max_width: usize, wrap: bool) -> Vec<VisualLine> {
    if max_width == 0 {
        return Vec::new();
    }
    let mut result = Vec::new();
    // Use `split('\n')` so trailing and consecutive newlines are preserved faithfully.
    for raw_line in content.split('\n') {
        let raw_line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let clusters = segment_display_clusters(raw_line);
        if clusters.is_empty() {
            result.push(VisualLine {
                clusters: Vec::new(),
                is_last_in_para: true,
            });
            continue;
        }
        if !wrap {
            let mut clipped = Vec::new();
            let mut used = 0usize;
            for c in clusters {
                if used + c.width > max_width {
                    break;
                }
                used += c.width;
                clipped.push(c);
            }
            result.push(VisualLine {
                clusters: clipped,
                is_last_in_para: true,
            });
            continue;
        }

        // Display-width-aware word wrapping with clean fallback for long words.
        let mut cursor = 0usize;
        let mut para_lines: Vec<Vec<DisplayCluster>> = Vec::new();
        while cursor < clusters.len() {
            let mut line_w = 0usize;
            let mut end = cursor;
            let mut last_space = None;

            while end < clusters.len() {
                let cw = clusters[end].width;
                if line_w + cw > max_width {
                    break;
                }
                if clusters[end].is_space {
                    last_space = Some(end);
                }
                line_w += cw;
                end += 1;
            }

            if end == clusters.len() {
                para_lines.push(clusters[cursor..end].to_vec());
                break;
            }

            if end == cursor {
                // Single wide glyph wider than max_width: skip it to prevent infinite loop.
                cursor += 1;
                continue;
            }

            if let Some(sp) = last_space
                && sp > cursor
            {
                para_lines.push(clusters[cursor..sp].to_vec());
                cursor = sp + 1;
            } else {
                para_lines.push(clusters[cursor..end].to_vec());
                cursor = end;
            }
        }

        let count = para_lines.len();
        for (i, line_clusters) in para_lines.into_iter().enumerate() {
            result.push(VisualLine {
                clusters: line_clusters,
                is_last_in_para: i + 1 == count,
            });
        }
    }
    result
}

fn justify_line_clusters(clusters: &[DisplayCluster], target_width: usize) -> Vec<DisplayCluster> {
    let current_width: usize = clusters.iter().map(|c| c.width).sum();
    if current_width >= target_width {
        return clusters.to_vec();
    }

    // Split into runs of non-space words separated by spaces.
    let mut words: Vec<&[DisplayCluster]> = Vec::new();
    let mut i = 0;
    while i < clusters.len() {
        while i < clusters.len() && clusters[i].is_space {
            i += 1;
        }
        let start = i;
        while i < clusters.len() && !clusters[i].is_space {
            i += 1;
        }
        if start < i {
            words.push(&clusters[start..i]);
        }
    }

    if words.len() < 2 {
        return clusters.to_vec();
    }

    let words_width: usize = words
        .iter()
        .flat_map(|w| w.iter())
        .map(|c| c.width)
        .sum();
    if words_width >= target_width {
        return clusters.to_vec();
    }

    let gaps = words.len() - 1;
    let total_spaces = target_width - words_width;
    let base_spaces = total_spaces / gaps;
    let extra_spaces = total_spaces % gaps;

    let mut out = Vec::with_capacity(clusters.len() + total_spaces);
    for (idx, word) in words.iter().enumerate() {
        out.extend_from_slice(word);
        if idx < gaps {
            let count = base_spaces + usize::from(idx < extra_spaces);
            for _ in 0..count {
                out.push(DisplayCluster {
                    glyph: " ".to_string(),
                    width: 1,
                    is_space: true,
                });
            }
        }
    }
    out
}
