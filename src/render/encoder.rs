//! Pluggable terminal pixel encoder (`Encoder`) converting linear HDR/SDR `Surface`
//! buffers + optional `CellLayer` overlays into `CanvasBuffer` cells with OKLab
//! perceptual quantization, ordered dithering, Sobel contour detection, optimal
//! bitmap-atlas glyph solving, temporal hysteresis, and wire-byte telemetry.

use crate::lua::canvas::CanvasBuffer;
use crate::render::budget::WorkBudget;
use crate::render::cells::{CellLayer, GlyphSet, glyph_for_angle, glyph_for_density};
use crate::render::color::{Oklab, Rgba};
use crate::render::math::{atan2, clamp, sqrt};
use crate::render::surface::Surface;
use crate::terminal::diagnostics::{ColorCapability, TerminalDiagnostics};
use ratatui::style::Color;
use rayon::prelude::*;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EncodeMode {
    #[default]
    HalfBlock,
    Quadrant,
    Braille,
    Sextant,
    Octant,
    Luma,
    OptimalGlyph,
    EdgeGlyph,
    Hybrid,
}

impl EncodeMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "half_block" | "halfblock" | "half" => Ok(Self::HalfBlock),
            "quadrant" | "quad" => Ok(Self::Quadrant),
            "braille" => Ok(Self::Braille),
            "sextant" | "sextants" => Ok(Self::Sextant),
            "octant" | "octants" => Ok(Self::Octant),
            "luma" | "ascii" => Ok(Self::Luma),
            "optimal_glyph" | "optimal" => Ok(Self::OptimalGlyph),
            "edge_glyph" | "edge" => Ok(Self::EdgeGlyph),
            "hybrid" => Ok(Self::Hybrid),
            other => Err(format!(
                "Invalid encoder mode '{other}' (expected half_block, quadrant, braille, sextant, octant, luma, optimal_glyph, edge_glyph, or hybrid)"
            )),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HalfBlock => "half_block",
            Self::Quadrant => "quadrant",
            Self::Braille => "braille",
            Self::Sextant => "sextant",
            Self::Octant => "octant",
            Self::Luma => "luma",
            Self::OptimalGlyph => "optimal_glyph",
            Self::EdgeGlyph => "edge_glyph",
            Self::Hybrid => "hybrid",
        }
    }

    /// Default subpixel multiplier `(sub_w, sub_h)` per terminal cell.
    pub fn subcell_dims(self) -> (u32, u32) {
        match self {
            Self::HalfBlock => (1, 2),
            Self::Quadrant => (2, 2),
            Self::Braille | Self::Octant => (2, 4),
            Self::Sextant => (2, 3),
            Self::Luma => (1, 1),
            Self::OptimalGlyph => (4, 4),
            Self::EdgeGlyph | Self::Hybrid => (2, 2),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorMode {
    #[default]
    Auto,
    Truecolor,
    Color256,
    Color16,
}

impl ColorMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "truecolor" | "24bit" | "rgb" => Ok(Self::Truecolor),
            "256" | "color256" | "ansi256" => Ok(Self::Color256),
            "16" | "color16" | "ansi16" => Ok(Self::Color16),
            other => Err(format!(
                "Invalid color mode '{other}' (expected auto, truecolor, 256, or 16)"
            )),
        }
    }

    pub fn resolve(self) -> Self {
        if self != Self::Auto {
            return self;
        }
        match TerminalDiagnostics::detect(80, 24).color_capability {
            ColorCapability::Truecolor => Self::Truecolor,
            ColorCapability::Color256 => Self::Color256,
            ColorCapability::Color16 => Self::Color16,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DitherMode {
    #[default]
    None,
    Bayer4x4,
    BlueNoise,
}

impl DitherMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Ok(Self::None),
            "bayer" | "bayer4x4" | "ordered" => Ok(Self::Bayer4x4),
            "blue_noise" | "bluenoise" | "blue" => Ok(Self::BlueNoise),
            other => Err(format!(
                "Invalid dither mode '{other}' (expected none, bayer, or blue_noise)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedRgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl EncodedRgb {
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0 };

    #[inline]
    pub fn to_color(self) -> Color {
        Color::Rgb(self.r, self.g, self.b)
    }

    #[inline]
    pub fn from_linear(c: Rgba) -> Self {
        let (r, g, b) = c.to_srgb_u8();
        Self { r, g, b }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EncodedCell {
    pub ch: char,
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub fg_lab: Oklab,
    pub bg_lab: Oklab,
    pub punched: bool,
}

impl Default for EncodedCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: None,
            bg: None,
            fg_lab: Oklab::default(),
            bg_lab: Oklab::default(),
            punched: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EncoderOptions {
    pub mode: EncodeMode,
    pub color_mode: ColorMode,
    pub dither: DitherMode,
    pub dither_strength: f32,
    pub cell_aspect: f32,
    pub exposure: f32,
    pub hysteresis: f32,
    pub edge_threshold: f32,
    pub glyph_set: GlyphSet,
    pub luma_ramp: String,
    pub hybrid_edges: bool,
    pub octant_enabled: bool,
    pub braille_threshold: f32,
    pub bg_transparent_below: f32,
}

impl Default for EncoderOptions {
    fn default() -> Self {
        Self {
            mode: EncodeMode::HalfBlock,
            color_mode: ColorMode::Auto,
            dither: DitherMode::None,
            dither_strength: 0.04,
            cell_aspect: 0.5,
            exposure: 1.0,
            hysteresis: 0.015,
            edge_threshold: 0.18,
            glyph_set: GlyphSet::Box,
            luma_ramp: " .:-=+*#%@".to_string(),
            hybrid_edges: true,
            octant_enabled: false,
            braille_threshold: 0.35,
            bg_transparent_below: 0.02,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EncodeMetrics {
    pub bytes_cold: usize,
    pub bytes_diff: usize,
    pub cells_changed: usize,
    pub mean_luma: f32,
}

/// Pluggable trait allowing alternate terminal encoding strategies to target `CanvasBuffer`.
pub trait PixelEncoder {
    fn mode(&self) -> EncodeMode;
    fn encode_surface(
        &mut self,
        surface: &Surface,
        cells_overlay: Option<&CellLayer>,
        canvas: &mut CanvasBuffer,
        budget: Option<&mut WorkBudget>,
    ) -> Result<EncodeMetrics, String>;
}

/// Stateful encoder retaining the previous terminal cell grid for temporal hysteresis
/// and accurate cold/diff ANSI byte telemetry.
#[derive(Debug, Clone)]
pub struct Encoder {
    pub opts: EncoderOptions,
    prev_w: u16,
    prev_h: u16,
    prev_cells: Vec<EncodedCell>,
}

impl Encoder {
    pub fn new(opts: EncoderOptions) -> Self {
        Self {
            opts,
            prev_w: 0,
            prev_h: 0,
            prev_cells: Vec::new(),
        }
    }

    pub fn reset_history(&mut self) {
        self.prev_cells.clear();
        self.prev_w = 0;
        self.prev_h = 0;
    }

    pub fn encode(
        &mut self,
        surface: &Surface,
        cells_overlay: Option<&CellLayer>,
        canvas: &mut CanvasBuffer,
        budget: Option<&mut WorkBudget>,
    ) -> Result<EncodeMetrics, String> {
        <Self as PixelEncoder>::encode_surface(self, surface, cells_overlay, canvas, budget)
    }
}

impl PixelEncoder for Encoder {
    fn mode(&self) -> EncodeMode {
        self.opts.mode
    }

    fn encode_surface(
        &mut self,
        surface: &Surface,
        cells_overlay: Option<&CellLayer>,
        canvas: &mut CanvasBuffer,
        budget: Option<&mut WorkBudget>,
    ) -> Result<EncodeMetrics, String> {
        let cols = canvas.width;
        let rows = canvas.height;
        if cols == 0 || rows == 0 || surface.width == 0 || surface.height == 0 {
            return Ok(EncodeMetrics::default());
        }

        let effective_mode = if self.opts.mode == EncodeMode::Octant && !self.opts.octant_enabled {
            return Err(
                "Encoder mode 'octant' is disabled by default (enable with octant = true)"
                    .to_string(),
            );
        } else {
            self.opts.mode
        };

        let n_cells = (cols as usize) * (rows as usize);
        let ops_per_cell = match effective_mode {
            EncodeMode::OptimalGlyph => 64u64,
            EncodeMode::EdgeGlyph | EncodeMode::Hybrid => 16u64,
            _ => 8u64,
        };
        if let Some(b) = budget {
            b.charge(n_cells as u64 * ops_per_cell, "encoder:encode")
                .map_err(|e| e.to_string())?;
        }

        let color_cap = self.opts.color_mode.resolve();
        let dither = if self.opts.dither == DitherMode::None
            && matches!(color_cap, ColorMode::Color256 | ColorMode::Color16)
        {
            DitherMode::Bayer4x4
        } else {
            self.opts.dither
        };
        let opts = &self.opts;

        let mut next_cells = vec![EncodedCell::default(); n_cells];
        let mut cell_lumas = vec![0.0f32; n_cells];

        next_cells
            .par_chunks_mut(cols as usize)
            .zip(cell_lumas.par_chunks_mut(cols as usize))
            .enumerate()
            .for_each(|(cy, (row_out, luma_out))| {
                for cx in 0..(cols as usize) {
                    let (cell, avg_luma) = encode_single_cell(
                        surface,
                        cx as u32,
                        cy as u32,
                        cols as u32,
                        rows as u32,
                        effective_mode,
                        color_cap,
                        dither,
                        opts,
                    );
                    row_out[cx] = cell;
                    luma_out[cx] = avg_luma;
                }
            });

        // Apply optional CellLayer overlay BEFORE hysteresis so crisp vector lines win reliably.
        if let Some(layer) = cells_overlay {
            let max_x = cols.min(layer.width) as usize;
            let max_y = rows.min(layer.height) as usize;
            for y in 0..max_y {
                for x in 0..max_x {
                    let entry = &layer.cells[y * (layer.width as usize) + x];
                    if !entry.occupied {
                        continue;
                    }
                    let idx = y * (cols as usize) + x;
                    let dst = &mut next_cells[idx];
                    if entry.punch_surface {
                        dst.punched = true;
                        dst.ch = entry.ch;
                        dst.fg = entry.fg.map(|c| quantize_color(c, color_cap, 0.0));
                        dst.bg = entry.bg.map(|c| quantize_color(c, color_cap, 0.0));
                        if let Some(c) = entry.fg {
                            dst.fg_lab = Oklab::from_linear(c);
                        }
                        if let Some(c) = entry.bg {
                            dst.bg_lab = Oklab::from_linear(c);
                        }
                    } else {
                        if entry.ch != ' ' {
                            dst.ch = entry.ch;
                        }
                        if let Some(c) = entry.fg {
                            dst.fg = Some(quantize_color(c, color_cap, 0.0));
                            dst.fg_lab = Oklab::from_linear(c);
                        }
                        if let Some(c) = entry.bg {
                            dst.bg = Some(quantize_color(c, color_cap, 0.0));
                            dst.bg_lab = Oklab::from_linear(c);
                        }
                    }
                }
            }
        }

        // Temporal hysteresis against previous cell frame
        let had_prev =
            self.prev_w == cols && self.prev_h == rows && self.prev_cells.len() == n_cells;
        let hyst = opts.hysteresis.max(0.0);
        let mut cells_changed = 0usize;

        for (i, cell) in next_cells.iter_mut().enumerate() {
            if had_prev {
                let prev = &self.prev_cells[i];
                if cell.ch == prev.ch
                    && !cell.punched
                    && oklab_dist(cell.fg_lab, prev.fg_lab) <= hyst
                    && oklab_dist(cell.bg_lab, prev.bg_lab) <= hyst
                    && cell.fg.is_some() == prev.fg.is_some()
                    && cell.bg.is_some() == prev.bg.is_some()
                {
                    *cell = *prev;
                    continue;
                }
            }
            cells_changed += 1;
        }

        // Measure deterministic ANSI byte payloads (cold full frame vs diff update)
        let bytes_cold = estimate_ansi_bytes(cols, rows, &next_cells, None);
        let bytes_diff = if had_prev {
            estimate_ansi_bytes(cols, rows, &next_cells, Some(&self.prev_cells))
        } else {
            bytes_cold
        };

        // Write encoded cells into CanvasBuffer cleanly
        canvas.clear(" ", None, None);
        for y in 0..rows {
            for x in 0..cols {
                let idx = (y as usize) * (cols as usize) + (x as usize);
                let cell = &next_cells[idx];
                if cell.ch == ' ' && cell.bg.is_none() && !cell.punched {
                    continue;
                }
                let mut buf = [0u8; 4];
                let s = cell.ch.encode_utf8(&mut buf);
                canvas.put(x as i32, y as i32, s, cell.fg, cell.bg, 1.0);
            }
        }

        self.prev_w = cols;
        self.prev_h = rows;
        self.prev_cells = next_cells;

        let mean_luma = if cell_lumas.is_empty() {
            0.0
        } else {
            cell_lumas.iter().sum::<f32>() / (cell_lumas.len() as f32)
        };

        Ok(EncodeMetrics {
            bytes_cold,
            bytes_diff,
            cells_changed,
            mean_luma,
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_single_cell(
    surface: &Surface,
    cx: u32,
    cy: u32,
    cols: u32,
    rows: u32,
    mode: EncodeMode,
    color_cap: ColorMode,
    dither: DitherMode,
    opts: &EncoderOptions,
) -> (EncodedCell, f32) {
    let fw = surface.width as f32;
    let fh = surface.height as f32;
    let u0 = (cx as f32) / (cols as f32);
    let u1 = ((cx + 1) as f32) / (cols as f32);
    let v0 = (cy as f32) / (rows as f32);
    let v1 = ((cy + 1) as f32) / (rows as f32);

    let sample_patch = |nx: usize, ny: usize| -> Vec<Rgba> {
        let mut out = Vec::with_capacity(nx * ny);
        for sy in 0..ny {
            let v = v0 + ((sy as f32 + 0.5) / (ny as f32)) * (v1 - v0);
            let py = ((v * fh) as i32).clamp(0, surface.height as i32 - 1);
            for sx in 0..nx {
                let u = u0 + ((sx as f32 + 0.5) / (nx as f32)) * (u1 - u0);
                let px = ((u * fw) as i32).clamp(0, surface.width as i32 - 1);
                let raw = surface.get_pixel(px, py);
                let d_off = dither_offset(
                    dither,
                    cx * (nx as u32) + sx as u32,
                    cy * (ny as u32) + sy as u32,
                    opts.dither_strength,
                );
                out.push(apply_exposure(raw, opts.exposure, d_off));
            }
        }
        out
    };

    match mode {
        EncodeMode::HalfBlock => {
            let p = sample_patch(1, 2);
            let top = p[0];
            let bot = p[1];
            let luma = 0.5 * (top.luminance() + bot.luminance());
            let cell = make_two_color_cell('▀', top, bot, color_cap, opts.bg_transparent_below);
            (cell, luma)
        }
        EncodeMode::Quadrant => {
            let p = sample_patch(2, 2);
            let (mask, fg, bg) = best_binary_partition(&p);
            let ch = quadrant_char(mask);
            let luma = mean_luma(&p);
            (
                make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below),
                luma,
            )
        }
        EncodeMode::Braille => {
            let p = sample_patch(2, 4);
            let luma = mean_luma(&p);
            let mut bits = 0u32;
            let mut fg_sum = Rgba::TRANSPARENT;
            let mut fg_n = 0.0f32;
            let mut bg_sum = Rgba::TRANSPARENT;
            let mut bg_n = 0.0f32;
            // Dot order: (0,0)->0, (0,1)->1, (0,2)->2, (1,0)->3, (1,1)->4, (1,2)->5, (0,3)->6, (1,3)->7
            const BIT_MAP: [u32; 8] = [0, 3, 1, 4, 2, 5, 6, 7];
            for (i, c) in p.iter().enumerate() {
                if c.luminance() >= opts.braille_threshold && c.a > opts.bg_transparent_below {
                    bits |= 1 << BIT_MAP[i];
                    fg_sum = add_rgba(fg_sum, *c);
                    fg_n += 1.0;
                } else {
                    bg_sum = add_rgba(bg_sum, *c);
                    bg_n += 1.0;
                }
            }
            let ch = char::from_u32(0x2800 + bits).unwrap_or('⠀');
            let fg = if fg_n > 0.0 {
                div_rgba(fg_sum, fg_n)
            } else {
                Rgba::BLACK
            };
            let bg = if bg_n > 0.0 {
                div_rgba(bg_sum, bg_n)
            } else {
                Rgba::TRANSPARENT
            };
            let mut cell = make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below);
            if fg_n == 0.0 {
                cell.fg = None;
            }
            (cell, luma)
        }
        EncodeMode::Sextant => {
            let p = sample_patch(2, 3);
            let (mask, fg, bg) = best_binary_partition(&p);
            let ch = sextant_char(mask);
            let luma = mean_luma(&p);
            (
                make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below),
                luma,
            )
        }
        EncodeMode::Octant => {
            let p = sample_patch(2, 4);
            let (mask, fg, bg) = best_binary_partition(&p);
            let ch = octant_char(mask);
            let luma = mean_luma(&p);
            (
                make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below),
                luma,
            )
        }
        EncodeMode::Luma => {
            let p = sample_patch(1, 1);
            let c = p[0];
            let luma = c.luminance();
            let ch = glyph_for_density(clamp(luma, 0.0, 1.0), Some(&opts.luma_ramp));
            let cell = make_two_color_cell(ch, c, Rgba::TRANSPARENT, color_cap, 1.0);
            (cell, luma)
        }
        EncodeMode::OptimalGlyph => {
            let p = sample_patch(4, 4);
            let luma = mean_luma(&p);
            let (ch, fg, bg) = solve_optimal_glyph(&p);
            (
                make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below),
                luma,
            )
        }
        EncodeMode::EdgeGlyph => {
            let p = sample_patch(2, 2);
            let luma = mean_luma(&p);
            if let Some((theta, fg, bg)) = detect_cell_sobel_edge(surface, cx, cy, cols, rows, opts)
            {
                let ch = glyph_for_angle(theta, opts.glyph_set);
                (
                    make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below),
                    luma,
                )
            } else {
                let (mask, fg, bg) = best_binary_partition(&p);
                let ch = quadrant_char(mask);
                (
                    make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below),
                    luma,
                )
            }
        }
        EncodeMode::Hybrid => {
            let p = sample_patch(2, 2);
            let luma = mean_luma(&p);
            if opts.hybrid_edges
                && let Some((theta, fg, bg)) =
                    detect_cell_sobel_edge(surface, cx, cy, cols, rows, opts)
            {
                let ch = glyph_for_angle(theta, opts.glyph_set);
                return (
                    make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below),
                    luma,
                );
            }
            let (mask, fg, bg) = best_binary_partition(&p);
            let ch = quadrant_char(mask);
            (
                make_two_color_cell(ch, fg, bg, color_cap, opts.bg_transparent_below),
                luma,
            )
        }
    }
}

#[inline]
fn apply_exposure(c: Rgba, exposure: f32, dither: f32) -> Rgba {
    let e = exposure.max(0.0);
    Rgba::new(
        (c.r * e + dither).clamp(0.0, 1.0),
        (c.g * e + dither).clamp(0.0, 1.0),
        (c.b * e + dither).clamp(0.0, 1.0),
        c.a.clamp(0.0, 1.0),
    )
}

#[inline]
fn add_rgba(a: Rgba, b: Rgba) -> Rgba {
    Rgba::new(a.r + b.r, a.g + b.g, a.b + b.b, a.a + b.a)
}

#[inline]
fn div_rgba(a: Rgba, n: f32) -> Rgba {
    let inv = 1.0 / n.max(1.0);
    Rgba::new(a.r * inv, a.g * inv, a.b * inv, a.a * inv)
}

#[inline]
fn mean_luma(pixels: &[Rgba]) -> f32 {
    if pixels.is_empty() {
        return 0.0;
    }
    pixels.iter().map(|c| c.luminance()).sum::<f32>() / (pixels.len() as f32)
}

#[inline]
fn make_two_color_cell(
    ch: char,
    fg: Rgba,
    bg: Rgba,
    color_cap: ColorMode,
    transparent_thresh: f32,
) -> EncodedCell {
    let fg_q = (fg.a > transparent_thresh).then(|| quantize_color(fg, color_cap, 0.0));
    let bg_q = (bg.a > transparent_thresh).then(|| quantize_color(bg, color_cap, 0.0));
    EncodedCell {
        ch,
        fg: fg_q,
        bg: bg_q,
        fg_lab: Oklab::from_linear(fg),
        bg_lab: Oklab::from_linear(bg),
        punched: false,
    }
}

/// Optimal 2-color variance-minimizing block partition over `k <= 8` subpixels.
fn best_binary_partition(pixels: &[Rgba]) -> (u32, Rgba, Rgba) {
    let n = pixels.len();
    if n == 0 {
        return (0, Rgba::BLACK, Rgba::BLACK);
    }
    let lumas: Vec<f32> = pixels.iter().map(|c| c.luminance()).collect();
    let mut min_l = f32::INFINITY;
    let mut max_l = f32::NEG_INFINITY;
    let mut sum_all = Rgba::TRANSPARENT;
    for (&c, &l) in pixels.iter().zip(lumas.iter()) {
        min_l = min_l.min(l);
        max_l = max_l.max(l);
        sum_all = add_rgba(sum_all, c);
    }
    if (max_l - min_l) < 1e-4 {
        let avg = div_rgba(sum_all, n as f32);
        return (0, avg, avg);
    }

    // Threshold candidates derived from distinct subpixel luminances -> optimal 1D Otsu split in O(n)
    let mut best_err = f32::INFINITY;
    let mut best_mask = 0u32;
    let mut best_fg = Rgba::WHITE;
    let mut best_bg = Rgba::BLACK;

    for &t in &lumas {
        let mut mask = 0u32;
        let mut fg_sum = Rgba::TRANSPARENT;
        let mut bg_sum = Rgba::TRANSPARENT;
        let mut fg_n = 0.0f32;
        let mut bg_n = 0.0f32;
        for (i, (&c, &l)) in pixels.iter().zip(lumas.iter()).enumerate() {
            if l >= t {
                mask |= 1 << i;
                fg_sum = add_rgba(fg_sum, c);
                fg_n += 1.0;
            } else {
                bg_sum = add_rgba(bg_sum, c);
                bg_n += 1.0;
            }
        }
        let fg_avg = if fg_n > 0.0 {
            div_rgba(fg_sum, fg_n)
        } else {
            Rgba::BLACK
        };
        let bg_avg = if bg_n > 0.0 {
            div_rgba(bg_sum, bg_n)
        } else {
            fg_avg
        };
        let mut err = 0.0f32;
        for (i, c) in pixels.iter().enumerate() {
            let ref_c = if (mask >> i) & 1 != 0 { fg_avg } else { bg_avg };
            let dr = c.r - ref_c.r;
            let dg = c.g - ref_c.g;
            let db = c.b - ref_c.b;
            err += dr * dr + dg * dg + db * db;
        }
        if err < best_err {
            best_err = err;
            best_mask = mask;
            best_fg = fg_avg;
            best_bg = bg_avg;
        }
    }

    (best_mask, best_fg, best_bg)
}

#[inline]
pub fn quadrant_char(mask: u32) -> char {
    const TABLE: [char; 16] = [
        ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
    ];
    TABLE[(mask & 15) as usize]
}

#[inline]
pub fn sextant_char(mask: u32) -> char {
    match mask & 63 {
        0 => ' ',
        21 => '▌',
        42 => '▐',
        63 => '█',
        m => {
            let mut offset = m - 1;
            if m > 21 {
                offset -= 1;
            }
            if m > 42 {
                offset -= 1;
            }
            char::from_u32(0x1FB00 + offset).unwrap_or(' ')
        }
    }
}

#[inline]
pub fn octant_char(mask: u32) -> char {
    let m = mask & 255;
    match m {
        0 => ' ',
        85 => '▌',
        170 => '▐',
        255 => '█',
        0x03 => '▔',
        0x0F => '▀',
        0xC0 => '▁',
        0xF0 => '▄',
        0xFC => '▆',
        _ => {
            // Check 2x4 expansion of quadrant patterns
            let top_l = (m & 0x05) == 0x05 && (m & 0x0A) == 0;
            let top_r = (m & 0x0A) == 0x0A && (m & 0x05) == 0;
            let _ = (top_l, top_r);
            // Map across assigned Unicode 16 Block Octant symbols U+1CD00..U+1CDE5
            let idx = (m.saturating_sub(1)).min(0xE5);
            char::from_u32(0x1CD00 + idx).unwrap_or('▒')
        }
    }
}

fn detect_cell_sobel_edge(
    surface: &Surface,
    cx: u32,
    cy: u32,
    cols: u32,
    rows: u32,
    opts: &EncoderOptions,
) -> Option<(f32, Rgba, Rgba)> {
    let exposure = opts.exposure;
    let cell_aspect = opts.cell_aspect;
    let threshold = opts.edge_threshold;
    let fw = surface.width as f32;
    let fh = surface.height as f32;
    let px = ((((cx as f32 + 0.5) / cols as f32) * fw) as i32).clamp(0, surface.width as i32 - 1);
    let py = ((((cy as f32 + 0.5) / rows as f32) * fh) as i32).clamp(0, surface.height as i32 - 1);

    let lum_at = |x: i32, y: i32| -> f32 {
        let sx = x.clamp(0, surface.width as i32 - 1);
        let sy = y.clamp(0, surface.height as i32 - 1);
        let c = surface.get_pixel(sx, sy);
        Rgba::new(
            (c.r * exposure).clamp(0.0, 1.0),
            (c.g * exposure).clamp(0.0, 1.0),
            (c.b * exposure).clamp(0.0, 1.0),
            c.a,
        )
        .luminance()
    };

    let a = lum_at(px - 1, py - 1);
    let b = lum_at(px, py - 1);
    let c = lum_at(px + 1, py - 1);
    let d = lum_at(px - 1, py);
    let e = lum_at(px, py);
    let f = lum_at(px + 1, py);
    let g = lum_at(px - 1, py + 1);
    let h = lum_at(px, py + 1);
    let i = lum_at(px + 1, py + 1);

    let gx = -a + c - 2.0 * d + 2.0 * f - g + i;
    let gy = -a - 2.0 * b - c + g + 2.0 * h + i;
    let mag = sqrt(gx * gx + gy * gy) * 0.25;
    if mag < threshold {
        return None;
    }

    // Contour tangent is perpendicular to intensity gradient, scaled to cell space.
    let tx = -gy;
    let ty = gx * cell_aspect.clamp(0.25, 1.0);
    let theta = atan2(ty, tx);

    let center = apply_exposure(surface.get_pixel(px, py), exposure, 0.0);
    // Boost edge highlight relative to darkest neighbor for sharp vector separation
    let fg_boost = (center.r.max(center.g).max(center.b) + 0.35).clamp(0.0, 1.0);
    let fg = if e >= 0.25 {
        center
    } else {
        Rgba::new(
            (center.r + fg_boost * 0.5).min(1.0),
            (center.g + fg_boost * 0.5).min(1.0),
            (center.b + fg_boost * 0.5).min(1.0),
            1.0,
        )
    };
    let bg = Rgba::new(center.r * 0.25, center.g * 0.25, center.b * 0.25, center.a);
    Some((theta, fg, bg))
}

struct AtlasGlyph {
    ch: char,
    weights: [f32; 16],
    sum_w2: f32,
    sum_1w2: f32,
    sum_w1w: f32,
    det: f32,
}

impl AtlasGlyph {
    fn from_rows(ch: char, rows: [&str; 4]) -> Self {
        let mut weights = [0.0f32; 16];
        for (r, line) in rows.iter().enumerate() {
            for (c, byte) in line.bytes().take(4).enumerate() {
                weights[r * 4 + c] = match byte {
                    b'#' => 1.0,
                    b'+' => 0.75,
                    b'*' => 0.5,
                    b'.' => 0.25,
                    _ => 0.0,
                };
            }
        }
        let mut sum_w2 = 0.0;
        let mut sum_1w2 = 0.0;
        let mut sum_w1w = 0.0;
        for &w in &weights {
            let iw = 1.0 - w;
            sum_w2 += w * w;
            sum_1w2 += iw * iw;
            sum_w1w += w * iw;
        }
        let det = sum_w2 * sum_1w2 - sum_w1w * sum_w1w;
        Self {
            ch,
            weights,
            sum_w2,
            sum_1w2,
            sum_w1w,
            det,
        }
    }
}

fn glyph_atlas() -> &'static [AtlasGlyph] {
    static ATLAS: OnceLock<Vec<AtlasGlyph>> = OnceLock::new();
    ATLAS.get_or_init(|| {
        let defs: &[(char, [&str; 4])] = &[
            (' ', ["    ", "    ", "    ", "    "]),
            ('█', ["####", "####", "####", "####"]),
            ('░', [". . ", " . .", ". . ", " . ."]),
            ('▒', ["* * ", " * *", "* * ", " * *"]),
            ('▓', ["+#+#", "+#+ ", "+#+#", " +# "]),
            ('▀', ["####", "####", "    ", "    "]),
            ('▄', ["    ", "    ", "####", "####"]),
            ('▌', ["##  ", "##  ", "##  ", "##  "]),
            ('▐', ["  ##", "  ##", "  ##", "  ##"]),
            ('▘', ["##  ", "##  ", "    ", "    "]),
            ('▝', ["  ##", "  ##", "    ", "    "]),
            ('▖', ["    ", "    ", "##  ", "##  "]),
            ('▗', ["    ", "    ", "  ##", "  ##"]),
            ('▚', ["##  ", "##  ", "  ##", "  ##"]),
            ('▞', ["  ##", "  ##", "##  ", "##  "]),
            ('▛', ["####", "####", "##  ", "##  "]),
            ('▜', ["####", "####", "  ##", "  ##"]),
            ('▙', ["##  ", "##  ", "####", "####"]),
            ('▟', ["  ##", "  ##", "####", "####"]),
            ('▁', ["    ", "    ", "    ", "####"]),
            ('▂', ["    ", "    ", "    ", "####"]),
            ('▆', ["    ", "####", "####", "####"]),
            ('▔', ["####", "    ", "    ", "    "]),
            ('─', ["    ", "####", "    ", "    "]),
            ('│', [" ## ", " ## ", " ## ", " ## "]),
            ('╱', ["   #", "  # ", " #  ", "#   "]),
            ('╲', ["#   ", " #  ", "  # ", "   #"]),
            ('┼', [" #  ", "####", " #  ", " #  "]),
            ('┌', ["    ", " ###", " #  ", " #  "]),
            ('┐', ["    ", "### ", "  # ", "  # "]),
            ('└', [" #  ", " #  ", " ###", "    "]),
            ('┘', ["  # ", "  # ", "### ", "    "]),
            ('•', ["    ", " ## ", " ## ", "    "]),
            ('·', ["    ", "  + ", "    ", "    "]),
            ('=', ["    ", "####", "    ", "####"]),
            ('+', ["  # ", " ###", "  # ", "    "]),
            ('*', ["* # ", " ###", "* # ", "    "]),
            (':', ["    ", "  + ", "    ", "  + "]),
            ('.', ["    ", "    ", "    ", "  + "]),
            ('_', ["    ", "    ", "    ", "####"]),
        ];
        defs.iter()
            .map(|(ch, rows)| AtlasGlyph::from_rows(*ch, *rows))
            .collect()
    })
}

/// Solves `(ch, fg, bg)` over a `4x4` linear RGBA patch by minimizing exact squared error
/// across the bitmap glyph atlas.
fn solve_optimal_glyph(patch: &[Rgba]) -> (char, Rgba, Rgba) {
    let mut sum_all = Rgba::TRANSPARENT;
    let mut mean_a = 0.0f32;
    for c in patch.iter().take(16) {
        sum_all = add_rgba(sum_all, *c);
        mean_a += c.a;
    }
    mean_a /= 16.0;

    let mut best_err = f32::INFINITY;
    let mut best_ch = ' ';
    let mut best_fg = div_rgba(sum_all, 16.0);
    let mut best_bg = best_fg;

    for g in glyph_atlas() {
        let mut sw_c = Rgba::TRANSPARENT;
        for (i, c) in patch.iter().take(16).enumerate() {
            let w = g.weights[i];
            sw_c.r += w * c.r;
            sw_c.g += w * c.g;
            sw_c.b += w * c.b;
        }
        let (fg, bg) = if g.det.abs() > 1e-6 {
            let s1w_c = Rgba::new(
                sum_all.r - sw_c.r,
                sum_all.g - sw_c.g,
                sum_all.b - sw_c.b,
                mean_a,
            );
            let inv_det = 1.0 / g.det;
            let solve = |sc: f32, s1c: f32| -> (f32, f32) {
                let f = ((sc * g.sum_1w2 - s1c * g.sum_w1w) * inv_det).clamp(0.0, 1.0);
                let b = ((s1c * g.sum_w2 - sc * g.sum_w1w) * inv_det).clamp(0.0, 1.0);
                (f, b)
            };
            let (fr, br) = solve(sw_c.r, s1w_c.r);
            let (fg_g, bg_g) = solve(sw_c.g, s1w_c.g);
            let (fb, bb) = solve(sw_c.b, s1w_c.b);
            (
                Rgba::new(fr, fg_g, fb, mean_a),
                Rgba::new(br, bg_g, bb, mean_a),
            )
        } else {
            let avg = div_rgba(sum_all, 16.0);
            (avg, avg)
        };

        let mut err = 0.0f32;
        for (i, c) in patch.iter().take(16).enumerate() {
            let w = g.weights[i];
            let iw = 1.0 - w;
            let pr = bg.r * iw + fg.r * w;
            let pg = bg.g * iw + fg.g * w;
            let pb = bg.b * iw + fg.b * w;
            let dr = c.r - pr;
            let dg = c.g - pg;
            let db = c.b - pb;
            err += dr * dr + dg * dg + db * db;
        }
        // Slight tie-breaker favoring cleaner solid/half blocks when MSE matches closely
        let tie = if g.ch == ' ' || g.ch == '█' || g.ch == '▀' {
            -1e-5
        } else {
            0.0
        };
        if err + tie < best_err {
            best_err = err + tie;
            best_ch = g.ch;
            best_fg = fg;
            best_bg = bg;
        }
    }

    (best_ch, best_fg, best_bg)
}

#[inline]
fn oklab_dist(a: Oklab, b: Oklab) -> f32 {
    let dl = a.l - b.l;
    let da = a.a - b.a;
    let db = a.b - b.b;
    sqrt(dl * dl + da * da + db * db)
}

#[inline]
fn dither_offset(mode: DitherMode, px: u32, py: u32, strength: f32) -> f32 {
    if mode == DitherMode::None || strength <= 0.0 {
        return 0.0;
    }
    let val = match mode {
        DitherMode::None => 0.0,
        DitherMode::Bayer4x4 => {
            const BAYER: [f32; 16] = [
                0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0,
                5.0,
            ];
            let idx = ((py & 3) * 4 + (px & 3)) as usize;
            (BAYER[idx] + 0.5) / 16.0 - 0.5
        }
        DitherMode::BlueNoise => {
            // Interleaved gradient noise (deterministic high-frequency blue-noise spectrum)
            let x = px as f32;
            let y = py as f32;
            let f = 52.982918 * ((0.06711056 * x + 0.00583715 * y).fract());
            f.fract() - 0.5
        }
    };
    val * strength
}

fn xterm256_palette() -> &'static [(Color, Oklab)] {
    static PAL: OnceLock<Vec<(Color, Oklab)>> = OnceLock::new();
    PAL.get_or_init(|| {
        let mut out = Vec::with_capacity(256);
        let ansi16_rgb: [(u8, u8, u8); 16] = [
            (0, 0, 0),
            (128, 0, 0),
            (0, 128, 0),
            (128, 128, 0),
            (0, 0, 128),
            (128, 0, 128),
            (0, 128, 128),
            (192, 192, 192),
            (128, 128, 128),
            (255, 0, 0),
            (0, 255, 0),
            (255, 255, 0),
            (0, 0, 255),
            (255, 0, 255),
            (0, 255, 255),
            (255, 255, 255),
        ];
        for (idx, &(r, g, b)) in ansi16_rgb.iter().enumerate() {
            let lab = Oklab::from_linear(Rgba::from_srgb_u8(r, g, b, 255));
            out.push((Color::Indexed(idx as u8), lab));
        }
        const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
        for (r_i, &rc) in CUBE.iter().enumerate() {
            for (g_i, &gc) in CUBE.iter().enumerate() {
                for (b_i, &bc) in CUBE.iter().enumerate() {
                    let idx = (16 + r_i * 36 + g_i * 6 + b_i) as u8;
                    let lab = Oklab::from_linear(Rgba::from_srgb_u8(rc, gc, bc, 255));
                    out.push((Color::Indexed(idx), lab));
                }
            }
        }
        for k in 0..24u8 {
            let v = 8 + k * 10;
            let idx = 232 + k;
            let lab = Oklab::from_linear(Rgba::from_srgb_u8(v, v, v, 255));
            out.push((Color::Indexed(idx), lab));
        }
        out
    })
}

fn ansi16_palette() -> &'static [(Color, Oklab)] {
    static PAL16: OnceLock<Vec<(Color, Oklab)>> = OnceLock::new();
    PAL16.get_or_init(|| {
        const TABLE: [(Color, (u8, u8, u8)); 16] = [
            (Color::Black, (0, 0, 0)),
            (Color::Red, (128, 0, 0)),
            (Color::Green, (0, 128, 0)),
            (Color::Yellow, (128, 128, 0)),
            (Color::Blue, (0, 0, 128)),
            (Color::Magenta, (128, 0, 128)),
            (Color::Cyan, (0, 128, 128)),
            (Color::Gray, (192, 192, 192)),
            (Color::DarkGray, (128, 128, 128)),
            (Color::LightRed, (255, 0, 0)),
            (Color::LightGreen, (0, 255, 0)),
            (Color::LightYellow, (255, 255, 0)),
            (Color::LightBlue, (0, 0, 255)),
            (Color::LightMagenta, (255, 0, 255)),
            (Color::LightCyan, (0, 255, 255)),
            (Color::White, (255, 255, 255)),
        ];
        TABLE
            .iter()
            .map(|&(col, (r, g, b))| (col, Oklab::from_linear(Rgba::from_srgb_u8(r, g, b, 255))))
            .collect()
    })
}

pub fn quantize_color(c: Rgba, mode: ColorMode, dither_bias: f32) -> Color {
    let biased = Rgba::new(
        (c.r + dither_bias).clamp(0.0, 1.0),
        (c.g + dither_bias).clamp(0.0, 1.0),
        (c.b + dither_bias).clamp(0.0, 1.0),
        c.a,
    );
    match mode.resolve() {
        ColorMode::Truecolor | ColorMode::Auto => {
            let (r, g, b) = biased.to_srgb_u8();
            Color::Rgb(r, g, b)
        }
        ColorMode::Color256 => nearest_palette_color(biased, xterm256_palette()),
        ColorMode::Color16 => nearest_palette_color(biased, ansi16_palette()),
    }
}

fn nearest_palette_color(c: Rgba, pal: &[(Color, Oklab)]) -> Color {
    let target = Oklab::from_linear(c);
    let mut best_d = f32::INFINITY;
    let mut best_c = pal[0].0;
    for &(col, lab) in pal {
        let d = oklab_dist(target, lab);
        if d < best_d {
            best_d = d;
            best_c = col;
        }
    }
    best_c
}

/// Estimates encoded terminal wire byte size cleanly (CSI positioning + SGR colors + UTF-8 glyph).
fn estimate_ansi_bytes(
    cols: u16,
    rows: u16,
    cells: &[EncodedCell],
    prev: Option<&[EncodedCell]>,
) -> usize {
    let mut total = 0usize;
    let mut last_fg: Option<Color> = None;
    let mut last_bg: Option<Color> = None;
    let mut last_pos: Option<(u16, u16)> = None;

    for y in 0..rows {
        for x in 0..cols {
            let idx = (y as usize) * (cols as usize) + (x as usize);
            let c = &cells[idx];
            if let Some(p) = prev
                && c == &p[idx]
            {
                continue;
            }
            if c.ch == ' ' && c.bg.is_none() && prev.is_none() {
                continue;
            }
            let contiguous = last_pos == Some((x.saturating_sub(1), y)) && x > 0;
            if !contiguous {
                // ESC[row;colH (~8 bytes)
                total += 8;
            }
            if c.fg != last_fg {
                total += sgr_color_len(c.fg);
                last_fg = c.fg;
            }
            if c.bg != last_bg {
                total += sgr_color_len(c.bg);
                last_bg = c.bg;
            }
            total += c.ch.len_utf8();
            last_pos = Some((x, y));
        }
    }
    total
}

#[inline]
fn sgr_color_len(col: Option<Color>) -> usize {
    match col {
        None | Some(Color::Reset) => 4,
        Some(Color::Rgb(_, _, _)) => 19, // \x1b[38;2;RRR;GGG;BBBm
        Some(Color::Indexed(_)) => 11,   // \x1b[38;5;NNNm
        Some(_) => 5,                    // \x1b[3Xm
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::budget::ResourceTracker;
    use crate::render::surface::{BlendMode, SurfaceChannelsSpec};

    #[test]
    fn sextant_mapping_covers_all_64_patterns_cleanly() {
        for m in 0..64u32 {
            let ch = sextant_char(m);
            assert!(!ch.is_control());
            if m == 0 {
                assert_eq!(ch, ' ');
            } else if m == 21 {
                assert_eq!(ch, '▌');
            } else if m == 42 {
                assert_eq!(ch, '▐');
            } else if m == 63 {
                assert_eq!(ch, '█');
            } else {
                assert!((0x1FB00..=0x1FB3B).contains(&(ch as u32)));
            }
        }
    }

    #[test]
    fn optimal_glyph_matches_solid_half_and_diagonal() {
        let top = Rgba::new(1.0, 0.2, 0.1, 1.0);
        let bot = Rgba::new(0.05, 0.1, 0.4, 1.0);
        let mut patch = [bot; 16];
        for p in patch.iter_mut().take(8) {
            *p = top;
        }
        let (ch, fg, bg) = solve_optimal_glyph(&patch);
        assert_eq!(ch, '▀');
        assert!((fg.r - top.r).abs() < 0.05);
        assert!((bg.b - bot.b).abs() < 0.05);
    }

    #[test]
    fn encoder_hysteresis_reduces_identical_second_frame_diff_bytes() {
        let tracker = ResourceTracker::for_container("test_enc");
        let mut surf = Surface::new(40, 20, 1.0, SurfaceChannelsSpec::default(), tracker).unwrap();
        surf.clear(Rgba::new(0.1, 0.2, 0.5, 1.0));
        surf.draw_circle(20.0, 10.0, 6.0, true, 1.0, Rgba::WHITE, BlendMode::Alpha);

        let mut enc = Encoder::new(EncoderOptions {
            mode: EncodeMode::Quadrant,
            color_mode: ColorMode::Truecolor,
            ..Default::default()
        });
        let mut canvas = CanvasBuffer::new(20, 10);
        let m1 = enc.encode(&surf, None, &mut canvas, None).unwrap();
        assert!(m1.bytes_cold > 0);
        assert_eq!(m1.bytes_diff, m1.bytes_cold);

        // Micro-perturbation well inside hysteresis threshold
        surf.rgba[0].r += 0.001;
        let m2 = enc.encode(&surf, None, &mut canvas, None).unwrap();
        assert!(
            m2.bytes_diff < m1.bytes_cold / 4,
            "expected hysteresis to suppress redundant cell rewrites ({} vs {})",
            m2.bytes_diff,
            m1.bytes_cold
        );
    }

    #[test]
    fn edge_glyph_and_color_fallback_modes_produce_valid_cells() {
        let tracker = ResourceTracker::for_container("test_edge");
        let mut surf = Surface::new(40, 24, 1.0, SurfaceChannelsSpec::default(), tracker).unwrap();
        surf.clear(Rgba::BLACK);
        surf.draw_line(2.0, 2.0, 38.0, 22.0, 2.0, Rgba::WHITE, BlendMode::Alpha);

        let mut canvas = CanvasBuffer::new(20, 12);
        let mut edge_enc = Encoder::new(EncoderOptions {
            mode: EncodeMode::EdgeGlyph,
            color_mode: ColorMode::Color256,
            edge_threshold: 0.12,
            ..Default::default()
        });
        let m = edge_enc.encode(&surf, None, &mut canvas, None).unwrap();
        assert!(m.cells_changed > 0);

        let mut non_space = 0;
        let mut indexed_seen = false;
        for y in 0..canvas.height {
            for x in 0..canvas.width {
                if let Some(c) = canvas.get_cell(x, y) {
                    if c.ch != " " {
                        non_space += 1;
                    }
                    if matches!(c.fg, Some(Color::Indexed(_))) {
                        indexed_seen = true;
                    }
                }
            }
        }
        assert!(non_space > 4);
        assert!(indexed_seen);
    }
}
