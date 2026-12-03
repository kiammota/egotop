//! Domain-agnostic 2D/2.5D mathematical surface, lighting, field, geometry, and ASCII shading engine.
//!
//! This module contains zero artistic or environmental concepts. It provides reusable
//! computational primitives (3D directional lighting, continuous vector fields, cached gradients,
//! radial fields, 1D heightfields, cylindrical tapered segments, normal-shaded volumetric
//! ellipsoids, wave-modulated bands, deterministic scatter distributions, and multi-depth
//! particle fields) that Lua configurations can freely compose into any visual subject.

use crate::lua::canvas::{CanvasBuffer, value_noise_3d};
use ratatui::style::Color;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Copy)]
pub struct Rgb {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Rgb {
    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }

    pub fn from_color(c: Color) -> Self {
        match c {
            Color::Rgb(r, g, b) => Self::new(r as f32, g as f32, b as f32),
            Color::Black => Self::new(0.0, 0.0, 0.0),
            Color::White => Self::new(255.0, 255.0, 255.0),
            _ => Self::new(220.0, 220.0, 220.0),
        }
    }

    pub fn to_color(self) -> Color {
        Color::Rgb(
            self.r.clamp(0.0, 255.0).round() as u8,
            self.g.clamp(0.0, 255.0).round() as u8,
            self.b.clamp(0.0, 255.0).round() as u8,
        )
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
        }
    }

    pub fn scale(self, factor: f32) -> Self {
        Self {
            r: (self.r * factor).clamp(0.0, 255.0),
            g: (self.g * factor).clamp(0.0, 255.0),
            b: (self.b * factor).clamp(0.0, 255.0),
        }
    }

    pub fn add_scaled(self, other: Self, factor: f32) -> Self {
        Self {
            r: (self.r + other.r * factor).clamp(0.0, 255.0),
            g: (self.g + other.g * factor).clamp(0.0, 255.0),
            b: (self.b + other.b * factor).clamp(0.0, 255.0),
        }
    }
}

/// Generic 3D directional lighting model with ambient and indirect fill terms.
#[derive(Debug, Clone, Copy)]
pub struct LightModel {
    pub dir_x: f32,
    pub dir_y: f32,
    pub dir_z: f32,
    pub ambient: f32,
    pub intensity: f32,
    pub color: Rgb,
    pub indirect_color: Rgb,
}

impl Default for LightModel {
    fn default() -> Self {
        Self::new(
            -0.65,
            -0.58,
            0.48,
            0.25,
            1.0,
            Rgb::new(255.0, 255.0, 255.0),
            Rgb::new(140.0, 140.0, 160.0),
        )
    }
}

impl LightModel {
    pub fn new(
        dx: f32,
        dy: f32,
        dz: f32,
        ambient: f32,
        intensity: f32,
        color: Rgb,
        indirect_color: Rgb,
    ) -> Self {
        let len = (dx * dx + dy * dy + dz * dz).sqrt().max(1e-5);
        Self {
            dir_x: dx / len,
            dir_y: dy / len,
            dir_z: dz / len,
            ambient: ambient.clamp(0.0, 1.0),
            intensity: intensity.clamp(0.0, 3.0),
            color,
            indirect_color,
        }
    }

    /// Computes normalized surface luminance `[0..1]` for normal `(nx, ny, nz)` and occlusion `[0..1]`.
    pub fn shade(&self, nx: f32, ny: f32, nz: f32, occlusion: f32) -> f32 {
        let n_dot_l = (nx * self.dir_x + ny * self.dir_y + nz * self.dir_z).max(0.0);
        let indirect = ((-ny).max(0.0) * 0.14 + (-nx * self.dir_x).max(0.0) * 0.10) * occlusion;
        (self.ambient * (0.45 + 0.55 * occlusion)
            + n_dot_l * (0.76 * self.intensity) * (0.35 + 0.65 * occlusion)
            + indirect)
            .clamp(0.0, 1.0)
    }
}

/// Generic continuous 2D spatio-temporal harmonic vector field.
///
/// The engine assigns no physical or environmental meaning to this field; Lua scripts
/// decide how to interpret and apply the sampled `(dx, dy)` displacement vectors.
#[derive(Debug, Clone, Copy)]
pub struct VectorField {
    pub speed: f32,
    pub amplitude: f32,
    pub frequency: f32,
    pub turbulence: f32,
    pub bias_x: f32,
    pub bias_y: f32,
}

impl Default for VectorField {
    fn default() -> Self {
        Self {
            speed: 1.0,
            amplitude: 0.014,
            frequency: 3.2,
            turbulence: 0.45,
            bias_x: 0.0,
            bias_y: 0.0,
        }
    }
}

impl VectorField {
    /// Evaluates continuous field displacement `(dx, dy)` at normalized coordinates `(u, v)` and time `t`.
    pub fn sample(&self, u: f32, v: f32, t: f32) -> (f32, f32) {
        let wt = t * self.speed;
        let f = self.frequency.max(0.1);
        let primary = (wt * 0.85 + u * f - v * (f * 0.65)).sin();
        let harmonic = (wt * 1.95 + u * (f * 2.0) + v * (f * 0.52)).sin() * self.turbulence;
        let micro = (wt * 3.4 - u * (f * 3.4) + v * (f * 1.5)).cos() * 0.18;
        let dx = self.amplitude * (self.bias_x + primary * 0.55 + harmonic * 0.35 + micro);
        let dy = self.amplitude
            * (self.bias_y + 0.28 * ((wt * 1.15 + u * (f * 1.35)).cos() + harmonic * 0.3));
        (dx, dy)
    }
}

fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

fn hash_f32(seed: u32) -> f32 {
    (hash_u32(seed) as f32) / (u32::MAX as f32)
}

// ── 1. Cached Multi-Stop Gradient Fill ─────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct GradientStop {
    pub t: f32,
    pub color: Rgb,
}

#[derive(Debug, Clone)]
pub struct GradientFillSpec {
    pub stops: Vec<GradientStop>,
    pub horizontal: bool,
    pub phase_offset: f32,
    pub z: f32,
    pub cache_tag: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct GradCacheKey {
    w: u16,
    h: u16,
    horizontal: bool,
    phase_q: i32,
    tag: u64,
}

fn gradient_cache() -> &'static Mutex<HashMap<GradCacheKey, Vec<Rgb>>> {
    static CACHE: OnceLock<Mutex<HashMap<GradCacheKey, Vec<Rgb>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn eval_stops(stops: &[GradientStop], t: f32) -> Rgb {
    if stops.is_empty() {
        return Rgb::new(0.0, 0.0, 0.0);
    }
    let t = t.clamp(0.0, 1.0);
    if t <= stops[0].t {
        return stops[0].color;
    }
    for win in stops.windows(2) {
        let a = win[0];
        let b = win[1];
        if t <= b.t {
            let span = (b.t - a.t).max(1e-5);
            return a.color.lerp(b.color, (t - a.t) / span);
        }
    }
    stops[stops.len() - 1].color
}

/// Renders a cached multi-stop truecolor gradient across the canvas at depth `z`.
pub fn render_gradient_fill(buf: &mut CanvasBuffer, spec: &GradientFillSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 || spec.stops.is_empty() {
        return;
    }
    let phase_q = (spec.phase_offset * 100.0).round() as i32;
    let key = GradCacheKey {
        w,
        h,
        horizontal: spec.horizontal,
        phase_q,
        tag: spec.cache_tag,
    };

    let grid = {
        let mut cache = gradient_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(&key) {
            hit.clone()
        } else {
            if cache.len() > 16 {
                cache.clear();
            }
            let len = (w as usize) * (h as usize);
            let mut out = Vec::with_capacity(len);
            let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
            let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);
            let phase = (phase_q as f32) / 100.0;
            for y in 0..h {
                let v = (y as f32) * inv_h;
                for x in 0..w {
                    let u = (x as f32) * inv_w;
                    let axis_t = if spec.horizontal { u } else { v };
                    out.push(eval_stops(&spec.stops, axis_t + phase));
                }
            }
            cache.insert(key, out.clone());
            out
        }
    };

    for y in 0..h {
        for x in 0..w {
            let col = grid[(y as usize) * (w as usize) + (x as usize)];
            buf.put_z(
                x as i32,
                y as i32,
                spec.z,
                " ",
                None,
                Some(col.to_color()),
                1.0,
            );
        }
    }
}

// ── 2. Generic 2D Radial Field / Density Disc ──────────────────────────────────

#[derive(Debug, Clone)]
pub struct RadialFieldSpec {
    pub u: f32,
    pub v: f32,
    pub radius: f32,
    pub halo_radius: f32,
    pub aspect: f32,
    pub inner_color: Rgb,
    pub outer_color: Rgb,
    pub halo_color: Rgb,
    pub halo_strength: f32,
    pub noise_scale: f32,
    pub z: f32,
    pub ramp: Vec<char>,
}

/// Renders a generic 2D radial intensity field (optional soft halo + noise-textured ASCII density core).
pub fn render_radial_field(buf: &mut CanvasBuffer, spec: &RadialFieldSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 {
        return;
    }
    let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
    let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);
    let max_r = spec.radius.max(spec.halo_radius);
    let aspect = spec.aspect.max(0.2);

    let min_x = (((spec.u - max_r / aspect) * (w as f32)).floor() as i32).max(0);
    let max_x = (((spec.u + max_r / aspect) * (w as f32)).ceil() as i32).min(w as i32 - 1);
    let min_y = (((spec.v - max_r) * (h as f32)).floor() as i32).max(0);
    let max_y = (((spec.v + max_r) * (h as f32)).ceil() as i32).min(h as i32 - 1);

    for y in min_y..=max_y {
        let v = (y as f32) * inv_h;
        let dv = v - spec.v;
        for x in min_x..=max_x {
            let u = (x as f32) * inv_w;
            let du = (u - spec.u) * aspect;
            let dist = (du * du + dv * dv).sqrt();
            if dist > max_r {
                continue;
            }
            let existing_bg = buf
                .get_cell(x as u16, y as u16)
                .and_then(|c| c.bg)
                .map(Rgb::from_color)
                .unwrap_or(Rgb::new(0.0, 0.0, 0.0));

            let bg = if spec.halo_radius > 0.001 && dist < spec.halo_radius {
                let falloff = (-(dist / spec.halo_radius) * 2.6).exp();
                existing_bg.lerp(
                    spec.halo_color,
                    (falloff * spec.halo_strength).clamp(0.0, 1.0),
                )
            } else {
                existing_bg
            };

            if dist < spec.radius && !spec.ramp.is_empty() {
                let norm = (1.0 - dist / spec.radius.max(0.001)).clamp(0.0, 1.0);
                let n = if spec.noise_scale > 0.0 {
                    value_noise_3d(
                        (u as f64) * (spec.noise_scale as f64),
                        (v as f64) * (spec.noise_scale as f64),
                        1.0,
                    ) as f32
                } else {
                    0.5
                };
                let lum = (norm * 0.78 + n * 0.22).clamp(0.0, 1.0);
                let ri = ((lum * (spec.ramp.len() - 1) as f32).round() as usize)
                    .min(spec.ramp.len() - 1);
                let fg = spec.inner_color.lerp(spec.outer_color, 1.0 - lum);
                let mut ch_buf = [0u8; 4];
                let ch = spec.ramp[ri].encode_utf8(&mut ch_buf);
                buf.put_z(
                    x,
                    y,
                    spec.z,
                    ch,
                    Some(fg.to_color()),
                    Some(bg.to_color()),
                    1.0,
                );
            } else if spec.halo_radius > 0.001 && dist < spec.halo_radius {
                let existing_ch = buf
                    .get_cell(x as u16, y as u16)
                    .map(|c| c.ch.clone())
                    .unwrap_or_else(|| " ".to_string());
                let existing_fg = buf.get_cell(x as u16, y as u16).and_then(|c| c.fg);
                buf.put_z(
                    x,
                    y,
                    spec.z - 0.001,
                    &existing_ch,
                    existing_fg,
                    Some(bg.to_color()),
                    1.0,
                );
            }
        }
    }
}

// ── 3. Deterministic Seeded Point Scatter ──────────────────────────────────────

#[derive(Debug, Clone)]
pub struct ScatterPointsSpec {
    pub time: f32,
    pub count: usize,
    pub seed: u32,
    pub u_min: f32,
    pub u_max: f32,
    pub v_min: f32,
    pub v_max: f32,
    pub pulse_speed: f32,
    pub threshold: f32,
    pub z: f32,
    pub color: Rgb,
    pub glyphs: Vec<char>,
}

/// Renders deterministic seeded points with optional sinusoidal intensity modulation.
pub fn render_scatter_points(buf: &mut CanvasBuffer, spec: &ScatterPointsSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 || spec.glyphs.is_empty() {
        return;
    }
    let wf = (w.saturating_sub(1).max(1)) as f32;
    let hf = (h.saturating_sub(1).max(1)) as f32;
    let u_span = (spec.u_max - spec.u_min).max(0.0);
    let v_span = (spec.v_max - spec.v_min).max(0.0);

    for i in 0..spec.count {
        let base = spec.seed.wrapping_add((i as u32).wrapping_mul(53));
        let u = spec.u_min + hash_f32(base.wrapping_add(11)) * u_span;
        let v = spec.v_min + hash_f32(base.wrapping_add(29)) * v_span;
        let phase = hash_f32(base.wrapping_add(47)) * std::f32::consts::TAU;
        let pulse = 0.5 + 0.5 * (spec.time * spec.pulse_speed + phase).sin();
        if pulse < spec.threshold {
            continue;
        }
        let sx = (u * wf).round() as i32;
        let sy = (v * hf).round() as i32;
        if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
            continue;
        }
        let existing_bg = buf
            .get_cell(sx as u16, sy as u16)
            .and_then(|c| c.bg)
            .map(Rgb::from_color)
            .unwrap_or(Rgb::new(0.0, 0.0, 0.0));
        let norm = ((pulse - spec.threshold) / (1.0 - spec.threshold).max(0.05)).clamp(0.0, 1.0);
        let gi =
            ((norm * (spec.glyphs.len() - 1) as f32).round() as usize).min(spec.glyphs.len() - 1);
        let fg = existing_bg.lerp(spec.color, 0.40 + 0.60 * pulse);
        let mut ch_buf = [0u8; 4];
        let ch = spec.glyphs[gi].encode_utf8(&mut ch_buf);
        buf.put_z(
            sx,
            sy,
            spec.z,
            ch,
            Some(fg.to_color()),
            Some(existing_bg.to_color()),
            1.0,
        );
    }
}

// ── 4. Generic 1D Heightfield / Filled Contour Surface ─────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct HeightfieldPeak {
    pub u: f32,
    pub height: f32,
    pub width: f32,
    pub indent: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct HeightfieldHarmonic {
    pub amp: f32,
    pub freq: f32,
    pub phase: f32,
}

#[derive(Debug, Clone)]
pub struct HeightfieldBand {
    pub max_v: f32,
    pub u_center: f32,
    pub u_half_width: f32,
    pub color: Rgb,
    pub glyphs: Vec<char>,
}

#[derive(Debug, Clone)]
pub struct HeightfieldSpec {
    pub seed: u32,
    pub base_y: f32,
    pub peaks: Vec<HeightfieldPeak>,
    pub harmonics: Vec<HeightfieldHarmonic>,
    pub accent_band: Option<HeightfieldBand>,
    pub z: f32,
    pub color: Rgb,
    pub edge_color: Rgb,
    pub density: f32,
    pub ramp: Vec<char>,
    pub edge_glyphs: [char; 3], // [ascending '/', descending '\', flat '_']
    pub speck_color: Option<Rgb>,
    pub speck_u_min: f32,
}

/// Renders a generic filled 1D heightfield contour with slope-aware edge glyphs and textured body.
pub fn render_heightfield(buf: &mut CanvasBuffer, spec: &HeightfieldSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 {
        return;
    }
    let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
    let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);

    let eval_y = |u: f32| -> f32 {
        let mut y = spec.base_y;
        for pk in &spec.peaks {
            let g = pk.height * (-((u - pk.u) * pk.width).powi(2)).exp();
            let ind = if pk.indent > 0.0 {
                pk.indent * (-((u - pk.u) * (pk.width * 4.8)).powi(2)).exp()
            } else {
                0.0
            };
            y -= g - ind;
        }
        let mut wave = 0.0f32;
        for hm in &spec.harmonics {
            wave += hm.amp * (u * hm.freq + hm.phase).sin();
        }
        y -= wave.max(0.0);
        y.clamp(0.08, 0.98)
    };

    for x in 0..w {
        let u = (x as f32) * inv_w;
        let top_v = eval_y(u);
        let prev_v = eval_y((u - inv_w).clamp(0.0, 1.0));
        let next_v = eval_y((u + inv_w).clamp(0.0, 1.0));
        let slope = (next_v - prev_v) * 0.5;
        let start_y = (top_v * (h.saturating_sub(1) as f32)).floor() as i32;

        for y in start_y.max(0)..(h as i32) {
            let v = (y as f32) * inv_h;
            let depth = ((v - top_v) / (1.0 - top_v).max(0.05)).clamp(0.0, 1.0);
            let existing_bg = buf
                .get_cell(x, y as u16)
                .and_then(|c| c.bg)
                .map(Rgb::from_color)
                .unwrap_or(spec.color);
            let is_edge = y == start_y;

            if let Some(band) = &spec.accent_band {
                let jagged = 0.016 * (u * 46.0).sin() + 0.009 * (u * 88.0).cos();
                if v < band.max_v + jagged && (u - band.u_center).abs() < band.u_half_width {
                    let ch = if is_edge {
                        if slope < -0.002 {
                            spec.edge_glyphs[0]
                        } else if slope > 0.002 {
                            spec.edge_glyphs[1]
                        } else {
                            '^'
                        }
                    } else if !band.glyphs.is_empty() {
                        let n = value_noise_3d((u as f64) * 30.0, (v as f64) * 25.0, 3.0) as f32;
                        let gi = ((n * (band.glyphs.len() - 1) as f32).round() as usize)
                            .min(band.glyphs.len() - 1);
                        band.glyphs[gi]
                    } else {
                        '.'
                    };
                    let fg = band.color.lerp(spec.edge_color, depth * 0.35);
                    let cell_bg = existing_bg.lerp(spec.color.lerp(band.color, 0.30), 0.72);
                    let mut ch_buf = [0u8; 4];
                    buf.put_z(
                        x as i32,
                        y,
                        spec.z,
                        ch.encode_utf8(&mut ch_buf),
                        Some(fg.to_color()),
                        Some(cell_bg.to_color()),
                        1.0,
                    );
                    continue;
                }
            }

            let cell_bg = spec.color.lerp(spec.edge_color, (1.0 - depth) * 0.22);
            if is_edge {
                let ch = if slope < -0.0025 {
                    spec.edge_glyphs[0]
                } else if slope > 0.0025 {
                    spec.edge_glyphs[1]
                } else {
                    spec.edge_glyphs[2]
                };
                let fg = spec.edge_color.lerp(Rgb::new(225.0, 200.0, 220.0), 0.22);
                let mut ch_buf = [0u8; 4];
                buf.put_z(
                    x as i32,
                    y,
                    spec.z,
                    ch.encode_utf8(&mut ch_buf),
                    Some(fg.to_color()),
                    Some(existing_bg.lerp(cell_bg, 0.65).to_color()),
                    1.0,
                );
            } else {
                let tex = value_noise_3d(
                    (u as f64) * 28.0 + (spec.seed as f64),
                    (v as f64) * 22.0,
                    spec.seed as f64,
                ) as f32;
                let threshold = 1.0 - spec.density.clamp(0.05, 0.98);
                if tex > threshold && !spec.ramp.is_empty() {
                    if let Some(scol) = spec.speck_color
                        && u >= spec.speck_u_min
                        && tex > 0.89
                    {
                        let ch = if (x + y as u16).is_multiple_of(2) {
                            "."
                        } else {
                            ","
                        };
                        buf.put_z(
                            x as i32,
                            y,
                            spec.z,
                            ch,
                            Some(scol.to_color()),
                            Some(cell_bg.to_color()),
                            1.0,
                        );
                        continue;
                    }
                    let norm = ((tex - threshold) / (1.0 - threshold).max(0.05)).clamp(0.0, 1.0);
                    let slope_lit = (-slope * 80.0).clamp(-0.3, 0.35);
                    let lum = (norm * 0.65 + (1.0 - depth) * 0.25 + slope_lit).clamp(0.0, 1.0);
                    let ri = ((lum * (spec.ramp.len() - 1) as f32).round() as usize)
                        .min(spec.ramp.len() - 1);
                    let fg = spec.color.lerp(spec.edge_color, 0.45 + 0.55 * lum);
                    let mut ch_buf = [0u8; 4];
                    buf.put_z(
                        x as i32,
                        y,
                        spec.z,
                        spec.ramp[ri].encode_utf8(&mut ch_buf),
                        Some(fg.to_color()),
                        Some(cell_bg.to_color()),
                        1.0,
                    );
                } else {
                    buf.put_z(
                        x as i32,
                        y,
                        spec.z,
                        " ",
                        None,
                        Some(cell_bg.to_color()),
                        1.0,
                    );
                }
            }
        }
    }
}

// ── 5. Generic Cylindrical-Normal-Shaded Tapered Segment ───────────────────────

#[derive(Debug, Clone)]
pub struct TaperedSegmentSpec {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
    pub r0: f32,
    pub r1: f32,
    pub z: f32,
    pub color_dark: Rgb,
    pub color_mid: Rgb,
    pub color_lit: Rgb,
    pub bg_blend: f32,
    pub noise_scale: f32,
    pub ramp: Vec<char>,
    pub light: LightModel,
}

/// Renders a generic 3D cylindrical-normal-shaded tapered capsule segment in normalized coordinates.
pub fn render_tapered_segment(buf: &mut CanvasBuffer, spec: &TaperedSegmentSpec) {
    let w = buf.width as f32;
    let h = buf.height as f32;
    if w <= 1.0 || h <= 1.0 {
        return;
    }

    let x0 = spec.u0 * (w - 1.0);
    let y0 = spec.v0 * (h - 1.0);
    let x1 = spec.u1 * (w - 1.0);
    let y1 = spec.v1 * (h - 1.0);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = (dx.hypot(dy) * 1.8).ceil().max(6.0) as i32;
    let slope_ratio = if dy.abs() < 0.001 { 99.0 } else { dx / dy };

    for s in 0..=steps {
        let t = (s as f32) / (steps as f32);
        let cx = x0 + dx * t;
        let cy = y0 + dy * t;
        let radius_cells = ((spec.r0 + (spec.r1 - spec.r0) * t) * w).max(0.45);
        let half_r = radius_cells.ceil() as i32;
        let py = cy.round() as i32;
        if py < 0 || py >= buf.height as i32 {
            continue;
        }

        for ox in -half_r..=half_r {
            let px = (cx.round() as i32) + ox;
            if px < 0 || px >= buf.width as i32 {
                continue;
            }
            let dist = ((px as f32) - cx).abs();
            if dist > radius_cells + 0.35 {
                continue;
            }

            let nx = (((px as f32) - cx) / radius_cells.max(0.5)).clamp(-1.0, 1.0);
            let nz = (1.0 - nx * nx).max(0.0).sqrt();
            let lum = spec.light.shade(nx, -0.15, nz, 0.85);
            let n = value_noise_3d(
                (px as f64) * (spec.noise_scale as f64),
                (py as f64) * (spec.noise_scale as f64) * 1.25,
                2.3,
            ) as f32;
            let shaded = (lum * 0.82 + n * 0.22).clamp(0.0, 1.0);

            let is_edge = dist > radius_cells - 0.75;
            let mut ch_buf = [0u8; 4];
            let glyph: &str = if radius_cells < 0.9 {
                if slope_ratio.abs() > 2.2 {
                    "-"
                } else if slope_ratio > 0.35 {
                    "\\"
                } else if slope_ratio < -0.35 {
                    "/"
                } else {
                    "|"
                }
            } else if is_edge {
                if slope_ratio > 0.45 {
                    "\\"
                } else if slope_ratio < -0.45 {
                    "/"
                } else if nx < 0.0 {
                    "("
                } else {
                    ")"
                }
            } else if !spec.ramp.is_empty() {
                let ri = ((shaded * (spec.ramp.len() - 1) as f32).round() as usize)
                    .min(spec.ramp.len() - 1);
                spec.ramp[ri].encode_utf8(&mut ch_buf)
            } else {
                "#"
            };

            let fg = if shaded < 0.48 {
                spec.color_dark.lerp(spec.color_mid, shaded / 0.48)
            } else {
                spec.color_mid
                    .lerp(spec.color_lit, (shaded - 0.48) / 0.52)
                    .add_scaled(spec.light.color, 0.08 * shaded)
            };

            let existing_bg = buf
                .get_cell(px as u16, py as u16)
                .and_then(|c| c.bg)
                .map(Rgb::from_color)
                .unwrap_or(spec.color_dark);
            let alpha = if radius_cells >= 1.2 {
                spec.bg_blend
            } else {
                spec.bg_blend * 0.5
            };
            let cell_bg = existing_bg.lerp(spec.color_dark, alpha.clamp(0.0, 1.0));

            buf.put_z(
                px,
                py,
                spec.z + nz * 0.15,
                glyph,
                Some(fg.to_color()),
                Some(cell_bg.to_color()),
                1.0,
            );
        }
    }
}

// ── 6. Generic 3D Normal-Shaded Volumetric Ellipsoid ───────────────────────────

#[derive(Debug, Clone)]
pub struct ShadedEllipsoidSpec {
    pub u: f32,
    pub v: f32,
    pub rx: f32,
    pub ry: f32,
    pub z: f32,
    pub occlusion: f32,
    pub density: f32,
    pub noise_seed: f32,
    pub noise_phase: f32,
    pub palette: [Rgb; 4],
    pub ramp: Vec<char>,
    pub bg_blend: f32,
    pub light: LightModel,
}

/// Renders a generic 3D normal-shaded volumetric ellipsoid with noise-perturbed silhouette,
/// ambient occlusion, and luminance-mapped ASCII density glyphs.
pub fn render_shaded_ellipsoid(buf: &mut CanvasBuffer, spec: &ShadedEllipsoidSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 || spec.ramp.is_empty() {
        return;
    }
    let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
    let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);

    let min_x = (((spec.u - spec.rx * 1.18) * (w as f32)).floor() as i32).max(0);
    let max_x = (((spec.u + spec.rx * 1.18) * (w as f32)).ceil() as i32).min(w as i32 - 1);
    let min_y = (((spec.v - spec.ry * 1.18) * (h as f32)).floor() as i32).max(0);
    let max_y = (((spec.v + spec.ry * 1.18) * (h as f32)).ceil() as i32).min(h as i32 - 1);

    for py in min_y..=max_y {
        let v = (py as f32) * inv_h;
        let dy = (v - spec.v) / spec.ry.max(0.004);
        for px in min_x..=max_x {
            let u = (px as f32) * inv_w;
            let dx = (u - spec.u) / spec.rx.max(0.004);
            let r2 = dx * dx + dy * dy;
            if r2 > 1.25 {
                continue;
            }

            let edge_n = value_noise_3d(
                (u as f64) * 26.0 + (spec.noise_seed as f64) * 1.7,
                (v as f64) * 22.0,
                (spec.noise_phase as f64) * 0.35,
            ) as f32;
            let boundary = 0.78 + edge_n * 0.42;
            if r2 > boundary {
                continue;
            }

            let fine_n = value_noise_3d(
                (u as f64) * 62.0 + (spec.noise_seed as f64) * 3.1,
                (v as f64) * 52.0,
                (spec.noise_phase as f64) * 0.25,
            ) as f32;
            let core_factor = (1.0 - r2 / boundary).clamp(0.0, 1.0);
            if core_factor < 0.26 && fine_n < (1.0 - spec.density) + 0.18 {
                continue;
            }

            let nx = (dx * 0.92 + (fine_n - 0.5) * 0.35).clamp(-1.0, 1.0);
            let ny = (dy * 0.92 + (edge_n - 0.5) * 0.25).clamp(-1.0, 1.0);
            let nz = (1.0 - (nx * nx + ny * ny).min(0.98)).sqrt();

            let underside_ao = (1.0 - dy.max(0.0) * 0.52).clamp(0.35, 1.0);
            let eff_ao =
                (spec.occlusion * underside_ao * (0.65 + 0.35 * core_factor)).clamp(0.15, 1.0);
            let lum = spec.light.shade(nx, ny, nz, eff_ao);
            let micro = (lum * 0.84 + fine_n * 0.24 - (1.0 - core_factor) * 0.14).clamp(0.0, 1.0);

            let ch = if core_factor < 0.20 {
                if micro > 0.65 {
                    '*'
                } else if fine_n > 0.55 {
                    '.'
                } else {
                    ','
                }
            } else {
                let ramp_t = (micro * 0.72 + core_factor * 0.28).clamp(0.0, 1.0);
                let ri = ((ramp_t * (spec.ramp.len() - 1) as f32).round() as usize)
                    .min(spec.ramp.len() - 1);
                spec.ramp[ri]
            };

            let fg = if micro < 0.34 {
                spec.palette[0].lerp(spec.palette[1], micro / 0.34)
            } else if micro < 0.72 {
                spec.palette[1].lerp(spec.palette[2], (micro - 0.34) / 0.38)
            } else {
                spec.palette[2]
                    .lerp(spec.palette[3], (micro - 0.72) / 0.28)
                    .add_scaled(spec.light.color, 0.08)
            };

            let existing_bg = buf
                .get_cell(px as u16, py as u16)
                .and_then(|c| c.bg)
                .map(Rgb::from_color)
                .unwrap_or(spec.palette[0]);
            let bg_alpha = (core_factor * spec.bg_blend).clamp(0.0, 0.65);
            let cell_bg = existing_bg.lerp(spec.palette[0].lerp(fg, 0.22), bg_alpha);

            let mut ch_buf = [0u8; 4];
            buf.put_z(
                px,
                py,
                spec.z + nz * 0.28,
                ch.encode_utf8(&mut ch_buf),
                Some(fg.to_color()),
                Some(cell_bg.to_color()),
                1.0,
            );
        }
    }
}

// ── 7. Generic Wave-Modulated Shaded Band ──────────────────────────────────────

#[derive(Debug, Clone)]
pub struct WaveBandSpec {
    pub time: f32,
    pub u_min: f32,
    pub u_max: f32,
    pub top_v: f32,
    pub bottom_v: f32,
    pub z: f32,
    pub wave_speed: f32,
    pub color_dark: Rgb,
    pub color_mid: Rgb,
    pub highlight: Rgb,
    pub highlight_u: f32,
}

/// Renders a generic tapered horizontal wave-modulated surface with specular highlight column.
pub fn render_wave_band(buf: &mut CanvasBuffer, spec: &WaveBandSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 {
        return;
    }
    let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
    let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);
    let u_center = (spec.u_min + spec.u_max) * 0.5;
    let u_half = ((spec.u_max - spec.u_min) * 0.5).max(0.02);
    let v_span = (spec.bottom_v - spec.top_v).max(0.02);

    let y_start = (spec.top_v * (h.saturating_sub(1) as f32)).floor() as i32;
    let y_end = (spec.bottom_v * (h.saturating_sub(1) as f32)).ceil() as i32;

    for y in y_start.max(0)..=y_end.min(h as i32 - 1) {
        let v = (y as f32) * inv_h;
        let vt = ((v - spec.top_v) / v_span).clamp(0.0, 1.0);
        let taper = (0.48 + 0.58 * (vt * std::f32::consts::PI * 0.78).sin()).clamp(0.25, 1.05);
        let row_half = u_half * taper;

        for x in 0..w {
            let u = (x as f32) * inv_w;
            let du_center = (u - u_center).abs();
            let wobble = 0.014 * (v * 34.0 + (x as f32) * 0.05).sin();
            if du_center > row_half + wobble {
                continue;
            }
            let edge_dist = ((row_half + wobble - du_center) / row_half.max(0.01)).clamp(0.0, 1.0);
            let t = spec.time * spec.wave_speed;
            let ripple = (u * 42.0 + t * 2.2 + v * 19.0).sin() * 0.55
                + (u * 23.0 - t * 1.4 + v * 31.0).cos() * 0.45;

            let hl_dist = ((u - spec.highlight_u) * 3.8).abs();
            let primary_hl = (-hl_dist * hl_dist * 1.6).exp() * (0.55 + 0.45 * ripple);
            let secondary_hl = if u > u_center {
                ((u - u_center) / u_half.max(0.01)).clamp(0.0, 1.0)
                    * (0.35 + 0.35 * ripple.max(0.0))
            } else {
                0.0
            };

            let base_bg = spec
                .color_dark
                .lerp(spec.color_mid, 0.25 + 0.55 * (1.0 - vt));
            let cell_bg = base_bg.lerp(
                spec.highlight,
                (primary_hl * 0.22 + secondary_hl * 0.14).clamp(0.0, 0.35),
            );

            let (glyph, fg) = if y == y_start || edge_dist < 0.09 {
                ("_", spec.color_mid.lerp(spec.highlight, 0.35))
            } else if primary_hl > 0.62 {
                (
                    "=",
                    spec.highlight.lerp(Rgb::new(255.0, 248.0, 242.0), 0.55),
                )
            } else if primary_hl > 0.38 || secondary_hl > 0.42 {
                ("~", spec.color_mid.lerp(spec.highlight, 0.65))
            } else if ripple > 0.35 {
                ("-", spec.color_mid.lerp(spec.highlight, 0.32))
            } else if ripple < -0.45 {
                (
                    ".",
                    spec.color_mid.lerp(Rgb::new(150.0, 180.0, 224.0), 0.35),
                )
            } else {
                (" ", base_bg)
            };

            let fg_opt = if glyph == " " {
                None
            } else {
                Some(fg.to_color())
            };
            buf.put_z(
                x as i32,
                y,
                spec.z,
                glyph,
                fg_opt,
                Some(cell_bg.to_color()),
                1.0,
            );
        }
    }
}

// ── 8. Generic Multi-Depth Parallax Particle Field ─────────────────────────────

#[derive(Debug, Clone)]
pub struct ParticleFieldSpec {
    pub time: f32,
    pub count: usize,
    pub seed: u32,
    pub vx: f32,
    pub vy: f32,
    pub osc_ax: f32,
    pub osc_ay: f32,
    pub osc_fx: f32,
    pub osc_fy: f32,
    pub z_min: f32,
    pub z_max: f32,
    pub palette: Vec<Rgb>,
    pub glyphs: Vec<char>,
    pub far_glyphs: Vec<char>,
}

/// Renders deterministic multi-depth parallax particles with configurable velocity and oscillation.
pub fn render_particle_field(buf: &mut CanvasBuffer, spec: &ParticleFieldSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 || spec.count == 0 || spec.palette.is_empty() || spec.glyphs.is_empty() {
        return;
    }
    let wf = (w.saturating_sub(1).max(1)) as f32;
    let hf = (h.saturating_sub(1).max(1)) as f32;

    for i in 0..spec.count {
        let base = spec.seed.wrapping_add((i as u32).wrapping_mul(197));
        let depth = hash_f32(base.wrapping_add(1));
        let u0 = hash_f32(base.wrapping_add(2));
        let v0 = hash_f32(base.wrapping_add(3));
        let phase = hash_f32(base.wrapping_add(4)) * std::f32::consts::TAU;
        let speed_var = 0.65 + hash_f32(base.wrapping_add(5)) * 0.70;

        let depth_scale = 0.42 + depth * 0.85;
        let t = spec.time;
        let osc_u = spec.osc_ax * (t * (spec.osc_fx + depth) + phase).sin();
        let osc_v = spec.osc_ay * (t * (spec.osc_fy + depth * 0.6) + phase * 1.3).cos();

        let u = (u0 + spec.vx * depth_scale * speed_var * t + osc_u).rem_euclid(1.0);
        let v = (v0 + spec.vy * depth_scale * speed_var * t + osc_v).rem_euclid(1.0);

        let px = (u * wf).round() as i32;
        let py = (v * hf).round() as i32;
        if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
            continue;
        }

        let z = spec.z_min + (spec.z_max - spec.z_min) * depth;
        let glyph = if depth < 0.30 && !spec.far_glyphs.is_empty() {
            spec.far_glyphs[i % spec.far_glyphs.len()]
        } else {
            let spin = ((t * (1.8 + depth) + phase) as usize + i) % spec.glyphs.len();
            spec.glyphs[spin]
        };

        let col_idx = (i + (depth * 3.0) as usize) % spec.palette.len();
        let fg = spec.palette[col_idx].scale(0.55 + 0.45 * depth);
        let existing_bg = buf.get_cell(px as u16, py as u16).and_then(|c| c.bg);

        let mut ch_buf = [0u8; 4];
        buf.put_z(
            px,
            py,
            z,
            glyph.encode_utf8(&mut ch_buf),
            Some(fg.to_color()),
            existing_bg,
            1.0,
        );
    }
}
