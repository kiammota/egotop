//! High-density volumetric ASCII scene rendering engine for Egotop.
//!
//! Provides reusable, Z-buffered, truecolor ASCII art primitives powered by:
//! - Directional 3D lighting, ambient light, indirect sky bounce, and inter-cluster ambient occlusion.
//! - Continuous spatio-temporal wind fields driving coherent canopy sway, branch flex, and petals.
//! - Purposeful conventional ASCII density ramps (`. , : ; - ~ = + * # % @ / \ | _`).
//! - Static backdrop caching (rebuilt only on resize or slow lighting phase transitions).
//! - Multi-depth physically coherent particle simulation with parallax and Z-occlusion.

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
            _ => Self::new(220.0, 200.0, 215.0),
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

/// 3D directional lighting + ambient & indirect bounce light configuration.
#[derive(Debug, Clone, Copy)]
pub struct DirectionalLight {
    pub dir_x: f32,
    pub dir_y: f32,
    pub dir_z: f32,
    pub ambient: f32,
    pub intensity: f32,
    pub color: Rgb,
    pub indirect_color: Rgb,
}

impl Default for DirectionalLight {
    fn default() -> Self {
        Self::new(
            -0.68,
            -0.58,
            0.45,
            0.26,
            1.05,
            Rgb::new(255.0, 232.0, 220.0),
            Rgb::new(150.0, 82.0, 132.0),
        )
    }
}

impl DirectionalLight {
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
            intensity: intensity.clamp(0.1, 2.5),
            color,
            indirect_color,
        }
    }

    /// Evaluates total normalized luminance `[0..1]` for a 3D surface normal `(nx, ny, nz)`
    /// with optional ambient occlusion `[0..1]` (`1.0` = fully open, `0.0` = fully occluded).
    pub fn shade(&self, nx: f32, ny: f32, nz: f32, occlusion: f32) -> f32 {
        let n_dot_l = (nx * self.dir_x + ny * self.dir_y + nz * self.dir_z).max(0.0);
        // Subtle indirect bounce from the horizon/sky on the opposite/bottom sides
        let indirect = ((-ny).max(0.0) * 0.14 + (-nx * self.dir_x).max(0.0) * 0.10) * occlusion;
        let lit = (self.ambient * (0.45 + 0.55 * occlusion)
            + n_dot_l * (0.76 * self.intensity) * (0.35 + 0.65 * occlusion)
            + indirect)
            .clamp(0.0, 1.0);
        lit
    }
}

/// Continuous spatio-temporal wind field driving coherent tree sway, foliage rustle, and petals.
#[derive(Debug, Clone, Copy)]
pub struct WindField {
    pub speed: f32,
    pub strength: f32,
    pub gust: f32,
    /// Horizontal prevailing wind direction (`-1.0` = blowing right-to-left, `+1.0` = left-to-right).
    pub direction: f32,
}

impl Default for WindField {
    fn default() -> Self {
        Self {
            speed: 1.0,
            strength: 0.015,
            gust: 0.45,
            direction: -1.0,
        }
    }
}

impl WindField {
    /// Returns coherent `(du, dv)` displacement in normalized screen space at `(u, v)` and time `t`.
    pub fn sample(&self, u: f32, v: f32, t: f32) -> (f32, f32) {
        let wt = t * self.speed;
        let primary = (wt * 0.85 + u * 3.2 - v * 2.1).sin();
        let gust_wave = (wt * 1.95 + u * 6.5 + v * 1.7).sin() * self.gust;
        let micro = (wt * 3.4 - u * 11.0 + v * 5.0).cos() * 0.18;
        let du = self.strength * (self.direction * 0.35 + primary * 0.55 + gust_wave * 0.35 + micro);
        let dv = self.strength * 0.28 * ((wt * 1.15 + u * 4.4).cos() + gust_wave * 0.3);
        (du, dv)
    }
}

/// Parameters for the atmospheric ASCII sky layer.
#[derive(Debug, Clone)]
pub struct AsciiSkySpec {
    pub time: f32,
    pub top: Rgb,
    pub mid: Rgb,
    pub horizon: Rgb,
    pub glow: Rgb,
    pub moon_u: f32,
    pub moon_v: f32,
    pub moon_radius: f32,
    pub moon_halo: f32,
    pub stars: usize,
    pub mist: bool,
}

impl Default for AsciiSkySpec {
    fn default() -> Self {
        Self {
            time: 0.0,
            top: Rgb::new(13.0, 11.0, 31.0),
            mid: Rgb::new(41.0, 24.0, 67.0),
            horizon: Rgb::new(132.0, 62.0, 102.0),
            glow: Rgb::new(212.0, 134.0, 152.0),
            moon_u: 0.16,
            moon_v: 0.19,
            moon_radius: 0.045,
            moon_halo: 0.23,
            stars: 52,
            mist: true,
        }
    }
}

/// Parameters for a depth-layered ASCII mountain silhouette.
#[derive(Debug, Clone)]
pub struct AsciiMountainSpec {
    pub seed: u32,
    pub base_y: f32,
    pub peak_u: f32,
    pub peak_height: f32,
    pub peak_width: f32,
    pub snow_line: Option<f32>,
    pub z: f32,
    pub color: Rgb,
    pub ridge_color: Rgb,
    pub snow_color: Rgb,
    pub density: f32,
}

/// Parameters for the foreground ASCII ground & vegetation plane.
#[derive(Debug, Clone)]
pub struct AsciiGroundSpec {
    pub base_y: f32,
    pub right_rise: f32,
    pub z: f32,
    pub color: Rgb,
    pub highlight: Rgb,
    pub grass_density: f32,
}

/// Parameters for the volumetric ASCII Sakura tree (trunk + boughs + multi-depth canopy).
#[derive(Debug, Clone)]
pub struct AsciiSakuraTreeSpec {
    pub time: f32,
    pub root_u: f32,
    pub root_v: f32,
    pub scale: f32,
    pub sway: f32,
    pub z_base: f32,
    pub bark_dark: Rgb,
    pub bark_mid: Rgb,
    pub bark_lit: Rgb,
    pub blossom_shadow: Rgb,
    pub blossom_mid: Rgb,
    pub blossom_pink: Rgb,
    pub blossom_lit: Rgb,
    pub light: DirectionalLight,
    pub wind: WindField,
}

impl Default for AsciiSakuraTreeSpec {
    fn default() -> Self {
        Self {
            time: 0.0,
            root_u: 0.85,
            root_v: 0.98,
            scale: 1.0,
            sway: 1.0,
            z_base: 2.0,
            bark_dark: Rgb::new(34.0, 19.0, 28.0),
            bark_mid: Rgb::new(78.0, 46.0, 58.0),
            bark_lit: Rgb::new(138.0, 92.0, 108.0),
            blossom_shadow: Rgb::new(66.0, 28.0, 68.0),
            blossom_mid: Rgb::new(172.0, 74.0, 124.0),
            blossom_pink: Rgb::new(236.0, 140.0, 182.0),
            blossom_lit: Rgb::new(255.0, 230.0, 242.0),
            light: DirectionalLight::default(),
            wind: WindField::default(),
        }
    }
}

/// Parameters for multi-depth physically coherent drifting ASCII particles/petals.
#[derive(Debug, Clone)]
pub struct AsciiParticlesSpec {
    pub time: f32,
    pub count: usize,
    pub seed: u32,
    pub palette: Vec<Rgb>,
    pub glyphs: Vec<char>,
    pub z_min: f32,
    pub z_max: f32,
    pub wind: WindField,
}

// ── Static Sky Backdrop Cache ──────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SkyCacheKey {
    w: u16,
    h: u16,
    phase: i32,
    moon_u_q: i32,
    moon_v_q: i32,
}

#[derive(Debug, Clone)]
struct CachedSkyGrid {
    bg: Vec<Rgb>,
}

fn sky_cache() -> &'static Mutex<HashMap<SkyCacheKey, CachedSkyGrid>> {
    static CACHE: OnceLock<Mutex<HashMap<SkyCacheKey, CachedSkyGrid>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn sample_sky_rgb(u: f32, v: f32, spec: &AsciiSkySpec, breathe: f32) -> Rgb {
    let tv = (v + breathe).clamp(0.0, 1.0);
    let mut col = if tv < 0.30 {
        spec.top.lerp(spec.mid, tv / 0.30)
    } else if tv < 0.64 {
        spec.mid.lerp(spec.horizon, (tv - 0.30) / 0.34)
    } else {
        spec.horizon.lerp(spec.glow, (tv - 0.64) / 0.36)
    };

    // Soft atmospheric moon halo (no harsh solid white disc blocking text)
    let du = (u - spec.moon_u) * 1.9;
    let dv = v - spec.moon_v;
    let dist = (du * du + dv * dv).sqrt();
    if dist < spec.moon_halo {
        let halo = (-(dist / spec.moon_halo.max(0.01)) * 2.6).exp();
        col = col.lerp(Rgb::new(242.0, 198.0, 206.0), halo * 0.34);
    }
    col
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

/// Renders the atmospheric ASCII sky (cached gradient backdrop + ASCII crescent/full moon,
/// twinkling stars, and subtle drifting mist ribbons).
pub fn render_ascii_sky(buf: &mut CanvasBuffer, spec: &AsciiSkySpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 {
        return;
    }

    // Quantize slow sky breathing phase so the static gradient cache is reused across ~15+ frames
    let breathe_raw = 0.025 * (spec.time * 0.22).sin();
    let phase = (breathe_raw * 100.0).round() as i32;
    let key = SkyCacheKey {
        w,
        h,
        phase,
        moon_u_q: (spec.moon_u * 200.0) as i32,
        moon_v_q: (spec.moon_v * 200.0) as i32,
    };

    let bg_grid = {
        let mut cache = sky_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.get(&key) {
            hit.bg.clone()
        } else {
            if cache.len() > 8 {
                cache.clear();
            }
            let len = (w as usize) * (h as usize);
            let mut bg = Vec::with_capacity(len);
            let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
            let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);
            for y in 0..h {
                let v = (y as f32) * inv_h;
                for x in 0..w {
                    let u = (x as f32) * inv_w;
                    bg.push(sample_sky_rgb(u, v, spec, (phase as f32) / 100.0));
                }
            }
            cache.insert(key, CachedSkyGrid { bg: bg.clone() });
            bg
        }
    };

    let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
    let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);
    let moon_ramp = [' ', '.', ':', '-', '=', '+', '*', '#'];

    for y in 0..h {
        let v = (y as f32) * inv_h;
        for x in 0..w {
            let u = (x as f32) * inv_w;
            let idx = (y as usize) * (w as usize) + (x as usize);
            let bg = bg_grid[idx];

            // Sculpted ASCII moon using density characters instead of a solid block
            let du = (u - spec.moon_u) * 1.95;
            let dv = v - spec.moon_v;
            let dist = (du * du + dv * dv).sqrt();
            if dist < spec.moon_radius {
                let norm = (1.0 - dist / spec.moon_radius.max(0.001)).clamp(0.0, 1.0);
                // Subtle crater texture via value noise
                let crater = value_noise_3d((u * 42.0) as f64, (v * 42.0) as f64, 1.0) as f32;
                let lum = (norm * 0.78 + crater * 0.22).clamp(0.0, 1.0);
                let ci = ((lum * (moon_ramp.len() - 1) as f32).round() as usize)
                    .min(moon_ramp.len() - 1);
                let fg = Rgb::new(255.0, 240.0, 224.0).lerp(Rgb::new(225.0, 196.0, 206.0), 1.0 - lum);
                let mut ch_buf = [0u8; 4];
                let ch = moon_ramp[ci].encode_utf8(&mut ch_buf);
                buf.put_z(x as i32, y as i32, 0.05, ch, Some(fg.to_color()), Some(bg.to_color()), 1.0);
                continue;
            }

            // Subtle drifting ASCII atmospheric mist ribbons in the mid-sky
            if spec.mist && v > 0.18 && v < 0.62 {
                let n = value_noise_3d(
                    (u * 5.2 - spec.time * 0.03) as f64,
                    (v * 9.0) as f64,
                    0.5,
                ) as f32;
                if n > 0.78 {
                    let glyph = if n > 0.87 { "~" } else if n > 0.82 { "-" } else { "." };
                    let fg = bg.lerp(Rgb::new(236.0, 178.0, 200.0), 0.32);
                    buf.put_z(
                        x as i32,
                        y as i32,
                        0.02,
                        glyph,
                        Some(fg.to_color()),
                        Some(bg.to_color()),
                        1.0,
                    );
                    continue;
                }
            }

            buf.put_z(
                x as i32,
                y as i32,
                0.0,
                " ",
                None,
                Some(bg.to_color()),
                1.0,
            );
        }
    }

    // Crisp conventional ASCII stars in the upper dark sky
    for i in 0..spec.stars {
        let su = hash_f32((i as u32).wrapping_mul(37).wrapping_add(11));
        let sv = hash_f32((i as u32).wrapping_mul(91).wrapping_add(29)) * 0.42 + 0.02;
        let phase = hash_f32((i as u32).wrapping_mul(131).wrapping_add(7)) * 6.283;
        let twinkle = 0.5 + 0.5 * (spec.time * 1.9 + phase).sin();
        if twinkle < 0.42 {
            continue;
        }
        let sx = (su * (w.saturating_sub(1) as f32)).round() as i32;
        let sy = (sv * (h.saturating_sub(1) as f32)).round() as i32;
        if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
            continue;
        }
        let idx = (sy as usize) * (w as usize) + (sx as usize);
        let bg = bg_grid[idx];
        let glyph = if twinkle > 0.90 {
            "*"
        } else if twinkle > 0.74 {
            "+"
        } else if twinkle > 0.58 {
            "."
        } else {
            ","
        };
        let fg = bg.lerp(Rgb::new(252.0, 232.0, 246.0), 0.45 + 0.55 * twinkle);
        buf.put_z(sx, sy, 0.06, glyph, Some(fg.to_color()), Some(bg.to_color()), 1.0);
    }
}

/// Renders a layered ASCII mountain range with ridge silhouettes (`/ \ ^`),
/// snow caps, atmospheric haze, and depth-based character density.
pub fn render_ascii_mountain(buf: &mut CanvasBuffer, spec: &AsciiMountainSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 {
        return;
    }
    let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
    let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);

    let ridge_h = |u: f32| -> f32 {
        let s = spec.seed as f32;
        let peak = spec.peak_height * (-((u - spec.peak_u) * spec.peak_width).powi(2)).exp();
        let crater = if spec.snow_line.is_some() {
            0.013 * (-((u - spec.peak_u) * 26.0).powi(2)).exp()
        } else {
            0.0
        };
        let undul = 0.048 * (u * 5.6 + s * 1.3).sin()
            + 0.028 * (u * 12.1 - s * 0.7).cos()
            + 0.014 * (u * 23.0 + s * 2.1).sin();
        (spec.base_y - (peak - crater) - undul.max(0.0)).clamp(0.18, 0.96)
    };

    let body_ramp = ['.', ':', ';', '-', '~', '=', '+'];

    for x in 0..w {
        let u = (x as f32) * inv_w;
        let top_v = ridge_h(u);
        let prev_v = ridge_h((u - inv_w).clamp(0.0, 1.0));
        let next_v = ridge_h((u + inv_w).clamp(0.0, 1.0));
        let slope = (next_v - prev_v) * 0.5;
        let start_y = (top_v * (h.saturating_sub(1) as f32)).floor() as i32;

        for y in start_y.max(0)..(h as i32) {
            let v = (y as f32) * inv_h;
            let depth_below = ((v - top_v) / (1.0 - top_v).max(0.05)).clamp(0.0, 1.0);
            let existing_bg = buf
                .get_cell(x, y as u16)
                .and_then(|c| c.bg)
                .map(Rgb::from_color)
                .unwrap_or(spec.color);

            let is_ridge = y == start_y;
            let snow_active = spec.snow_line.is_some_and(|sl| {
                let jagged = 0.018 * (u * 46.0).sin() + 0.010 * (u * 88.0).cos();
                v < sl + jagged && (u - spec.peak_u).abs() < 0.14
            });

            if snow_active {
                let snow_ch = if is_ridge {
                    if slope < -0.002 {
                        "/"
                    } else if slope > 0.002 {
                        "\\"
                    } else {
                        "^"
                    }
                } else {
                    let n = value_noise_3d((u * 30.0) as f64, (v * 25.0) as f64, 3.0) as f32;
                    if n > 0.62 {
                        "*"
                    } else if n > 0.36 {
                        ":"
                    } else {
                        "."
                    }
                };
                let lit_snow = spec.snow_color.lerp(spec.ridge_color, depth_below * 0.35);
                let cell_bg = existing_bg.lerp(spec.color.lerp(spec.snow_color, 0.32), 0.72);
                buf.put_z(
                    x as i32,
                    y,
                    spec.z,
                    snow_ch,
                    Some(lit_snow.to_color()),
                    Some(cell_bg.to_color()),
                    1.0,
                );
                continue;
            }

            let cell_bg = spec.color.lerp(spec.ridge_color, (1.0 - depth_below) * 0.22);
            if is_ridge {
                let ridge_ch = if slope < -0.0025 {
                    "/"
                } else if slope > 0.0025 {
                    "\\"
                } else {
                    "_"
                };
                let fg = spec.ridge_color.lerp(Rgb::new(220.0, 165.0, 195.0), 0.25);
                buf.put_z(
                    x as i32,
                    y,
                    spec.z,
                    ridge_ch,
                    Some(fg.to_color()),
                    Some(existing_bg.lerp(cell_bg, 0.65).to_color()),
                    1.0,
                );
            } else {
                let tex = value_noise_3d(
                    (u as f64) * 28.0 + spec.seed as f64,
                    (v * 22.0) as f64,
                    spec.seed as f64,
                ) as f32;
                let threshold = 1.0 - spec.density.clamp(0.15, 0.95);
                if tex > threshold {
                    let norm = ((tex - threshold) / (1.0 - threshold).max(0.05)).clamp(0.0, 1.0);
                    // Sunlit left slopes get slightly denser/brighter texture than shadowed right slopes
                    let slope_lit = (-slope * 80.0).clamp(-0.3, 0.35);
                    let lum = (norm * 0.65 + (1.0 - depth_below) * 0.25 + slope_lit).clamp(0.0, 1.0);
                    let ci = ((lum * (body_ramp.len() - 1) as f32).round() as usize)
                        .min(body_ramp.len() - 1);
                    let fg = spec.color.lerp(spec.ridge_color, 0.45 + 0.55 * lum);
                    let mut ch_buf = [0u8; 4];
                    let ch = body_ramp[ci].encode_utf8(&mut ch_buf);
                    buf.put_z(
                        x as i32,
                        y,
                        spec.z,
                        ch,
                        Some(fg.to_color()),
                        Some(cell_bg.to_color()),
                        1.0,
                    );
                } else {
                    buf.put_z(x as i32, y, spec.z, " ", None, Some(cell_bg.to_color()), 1.0);
                }
            }
        }
    }
}

/// Renders the foreground hillside ground with textured ASCII grass & fallen petal accents.
pub fn render_ascii_ground(buf: &mut CanvasBuffer, spec: &AsciiGroundSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 {
        return;
    }
    let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
    let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);
    let grass_glyphs = [',', '.', ';', ':', '\'', '"', '/', '\\', '~'];

    for x in 0..w {
        let u = (x as f32) * inv_w;
        let rise = spec.right_rise * (-(u - 0.88).powi(2) * 5.2).exp();
        let wave = 0.016 * (u * 8.0 + 0.6).sin();
        let top_v = (spec.base_y - rise - wave).clamp(0.65, 0.97);
        let start_y = (top_v * (h.saturating_sub(1) as f32)).floor() as i32;

        for y in start_y.max(0)..(h as i32) {
            let v = (y as f32) * inv_h;
            let depth = ((v - top_v) / (1.0 - top_v).max(0.04)).clamp(0.0, 1.0);
            let cell_bg = spec.color.lerp(spec.highlight, (1.0 - depth) * 0.24);
            let n = value_noise_3d((u * 38.0) as f64, (v * 32.0) as f64, 7.0) as f32;

            if y == start_y {
                let ch = if n > 0.6 { "~" } else if n > 0.3 { "_" } else { "-" };
                let fg = spec.highlight.lerp(Rgb::new(140.0, 165.0, 138.0), 0.35);
                buf.put_z(x as i32, y, spec.z, ch, Some(fg.to_color()), Some(cell_bg.to_color()), 1.0);
            } else if n > (1.0 - spec.grass_density.clamp(0.1, 0.95)) {
                // Occasional fallen pink petal resting on the hillside under the tree
                let is_fallen_petal = u > 0.56 && n > 0.88;
                if is_fallen_petal {
                    let fg = Rgb::new(235.0, 148.0, 184.0).lerp(Rgb::new(255.0, 214.0, 230.0), (n - 0.88) * 8.0);
                    let ch = if (x + y as u16) % 2 == 0 { "." } else { "," };
                    buf.put_z(x as i32, y, spec.z, ch, Some(fg.to_color()), Some(cell_bg.to_color()), 1.0);
                } else {
                    let gi = ((n * 19.0) as usize) % grass_glyphs.len();
                    let fg = spec.color.lerp(spec.highlight, 0.45 + 0.5 * (1.0 - depth));
                    let mut ch_buf = [0u8; 4];
                    let ch = grass_glyphs[gi].encode_utf8(&mut ch_buf);
                    buf.put_z(x as i32, y, spec.z, ch, Some(fg.to_color()), Some(cell_bg.to_color()), 1.0);
                }
            } else {
                buf.put_z(x as i32, y, spec.z, " ", None, Some(cell_bg.to_color()), 1.0);
            }
        }
    }
}

// ── Volumetric 3D-Shaded High-Density ASCII Sakura Tree ────────────────────────

#[derive(Clone, Copy)]
struct BranchSeg {
    u0: f32,
    v0: f32,
    u1: f32,
    v1: f32,
    r0: f32,
    r1: f32,
    z: f32,
    flex: f32,
}

#[derive(Clone, Copy)]
struct CanopyCluster {
    u: f32,
    v: f32,
    rx: f32,
    ry: f32,
    z: f32,
    phase: f32,
    occlusion: f32,
    density: f32,
}

fn draw_bark_segment(
    buf: &mut CanvasBuffer,
    seg: BranchSeg,
    spec: &AsciiSakuraTreeSpec,
) {
    let w = buf.width as f32;
    let h = buf.height as f32;
    if w <= 1.0 || h <= 1.0 {
        return;
    }

    // Apply coherent wind flex (anchored at roots, swaying gracefully higher up)
    let (w0x, w0y) = spec.wind.sample(seg.u0, seg.v0, spec.time);
    let (w1x, w1y) = spec.wind.sample(seg.u1, seg.v1, spec.time);
    let u0 = seg.u0 + w0x * seg.flex * spec.sway * 0.45;
    let v0 = seg.v0 + w0y * seg.flex * spec.sway * 0.25;
    let u1 = seg.u1 + w1x * seg.flex * spec.sway * 0.90;
    let v1 = seg.v1 + w1y * seg.flex * spec.sway * 0.45;

    let x0 = u0 * (w - 1.0);
    let y0 = v0 * (h - 1.0);
    let x1 = u1 * (w - 1.0);
    let y1 = v1 * (h - 1.0);

    let dx = x1 - x0;
    let dy = y1 - y0;
    let steps = (dx.hypot(dy) * 1.8).ceil().max(6.0) as i32;

    // Choose structural ASCII angle glyph from branch direction
    let slope_ratio = if dy.abs() < 0.001 {
        99.0
    } else {
        dx / dy
    };

    for s in 0..=steps {
        let t = (s as f32) / (steps as f32);
        let cx = x0 + dx * t;
        let cy = y0 + dy * t;
        let radius_cells = ((seg.r0 + (seg.r1 - seg.r0) * t) * w * spec.scale).max(0.45);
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

            // Cylindrical 3D surface normal across the trunk/branch width
            let nx = (((px as f32) - cx) / radius_cells.max(0.5)).clamp(-1.0, 1.0);
            let nz = (1.0 - nx * nx).max(0.0).sqrt();
            let ny = -0.15;
            let lum = spec.light.shade(nx, ny, nz, 0.85);

            let bark_n = value_noise_3d((px as f64) * 0.42, (py as f64) * 0.55, 2.3) as f32;
            let shaded_lum = (lum * 0.82 + bark_n * 0.22).clamp(0.0, 1.0);

            let is_edge = dist > radius_cells - 0.75;
            let glyph: &str = if radius_cells < 0.9 {
                // Fine twigs: crisp directional structural ASCII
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
            } else if shaded_lum > 0.72 {
                if bark_n > 0.55 { ":" } else { "|" }
            } else if shaded_lum > 0.50 {
                if bark_n > 0.5 { ";" } else { "=" }
            } else if shaded_lum > 0.30 {
                if bark_n > 0.5 { "#" } else { "H" }
            } else if bark_n > 0.45 {
                "%"
            } else {
                "M"
            };

            let fg = if shaded_lum < 0.48 {
                spec.bark_dark.lerp(spec.bark_mid, shaded_lum / 0.48)
            } else {
                spec.bark_mid
                    .lerp(spec.bark_lit, (shaded_lum - 0.48) / 0.52)
                    .add_scaled(spec.light.color, 0.08 * shaded_lum)
            };

            let existing_bg = buf
                .get_cell(px as u16, py as u16)
                .and_then(|c| c.bg)
                .map(Rgb::from_color)
                .unwrap_or(spec.bark_dark);
            let cell_bg = existing_bg.lerp(spec.bark_dark, if radius_cells >= 1.2 { 0.86 } else { 0.45 });

            buf.put_z(
                px,
                py,
                seg.z + nz * 0.15,
                glyph,
                Some(fg.to_color()),
                Some(cell_bg.to_color()),
                1.0,
            );
        }
    }
}

/// Renders the high-density, 3D-shaded ASCII Sakura tree with:
/// - Flared roots, irregular textured trunk, and multi-tier organic boughs & twigs
/// - Thousands of purposeful ASCII characters across 3 depth-layered blossom canopy planes
/// - Directional lighting, ambient occlusion, and coherent wind sway
pub fn render_ascii_sakura_tree(buf: &mut CanvasBuffer, spec: &AsciiSakuraTreeSpec) {
    let w = buf.width;
    let h = buf.height;
    if w < 10 || h < 6 {
        return;
    }
    let ru = spec.root_u;
    let rv = spec.root_v;
    let sc = spec.scale;
    let zb = spec.z_base;

    // 1. Sculpted multi-tier trunk, roots, primary boughs, and fine twigs
    let branches = [
        // Flared roots anchoring into the hillside
        BranchSeg { u0: ru - 0.050 * sc, v0: rv + 0.01, u1: ru - 0.008 * sc, v1: rv - 0.07 * sc, r0: 0.010, r1: 0.022, z: zb + 0.2, flex: 0.02 },
        BranchSeg { u0: ru + 0.048 * sc, v0: rv + 0.01, u1: ru + 0.012 * sc, v1: rv - 0.07 * sc, r0: 0.010, r1: 0.022, z: zb + 0.2, flex: 0.02 },
        // Irregular curved main trunk rising gracefully from right-ground
        BranchSeg { u0: ru + 0.004 * sc, v0: rv, u1: ru - 0.004 * sc, v1: rv - 0.16 * sc, r0: 0.026, r1: 0.021, z: zb + 0.3, flex: 0.08 },
        BranchSeg { u0: ru - 0.004 * sc, v0: rv - 0.16 * sc, u1: ru - 0.018 * sc, v1: rv - 0.33 * sc, r0: 0.021, r1: 0.016, z: zb + 0.35, flex: 0.22 },
        BranchSeg { u0: ru - 0.018 * sc, v0: rv - 0.33 * sc, u1: ru - 0.036 * sc, v1: rv - 0.48 * sc, r0: 0.016, r1: 0.011, z: zb + 0.4, flex: 0.42 },
        // Primary sweeping left bough reaching dramatically toward center
        BranchSeg { u0: ru - 0.016 * sc, v0: rv - 0.31 * sc, u1: ru - 0.125 * sc, v1: rv - 0.43 * sc, r0: 0.013, r1: 0.008, z: zb + 0.55, flex: 0.60 },
        BranchSeg { u0: ru - 0.125 * sc, v0: rv - 0.43 * sc, u1: ru - 0.255 * sc, v1: rv - 0.51 * sc, r0: 0.008, r1: 0.004, z: zb + 0.60, flex: 0.85 },
        BranchSeg { u0: ru - 0.255 * sc, v0: rv - 0.51 * sc, u1: ru - 0.355 * sc, v1: rv - 0.55 * sc, r0: 0.004, r1: 0.002, z: zb + 0.62, flex: 1.00 },
        // Secondary lower-left bough (visible beneath mid foliage)
        BranchSeg { u0: ru - 0.095 * sc, v0: rv - 0.40 * sc, u1: ru - 0.205 * sc, v1: rv - 0.41 * sc, r0: 0.006, r1: 0.003, z: zb + 0.65, flex: 0.78 },
        // Upper-left crown limb
        BranchSeg { u0: ru - 0.032 * sc, v0: rv - 0.46 * sc, u1: ru - 0.135 * sc, v1: rv - 0.63 * sc, r0: 0.010, r1: 0.005, z: zb + 0.50, flex: 0.82 },
        BranchSeg { u0: ru - 0.135 * sc, v0: rv - 0.63 * sc, u1: ru - 0.245 * sc, v1: rv - 0.72 * sc, r0: 0.005, r1: 0.002, z: zb + 0.52, flex: 1.00 },
        // Central high apex limb
        BranchSeg { u0: ru - 0.035 * sc, v0: rv - 0.48 * sc, u1: ru - 0.055 * sc, v1: rv - 0.71 * sc, r0: 0.009, r1: 0.004, z: zb + 0.48, flex: 0.90 },
        BranchSeg { u0: ru - 0.055 * sc, v0: rv - 0.71 * sc, u1: ru - 0.095 * sc, v1: rv - 0.81 * sc, r0: 0.004, r1: 0.002, z: zb + 0.50, flex: 1.05 },
        // Right overhanging bough framing the right edge
        BranchSeg { u0: ru - 0.014 * sc, v0: rv - 0.34 * sc, u1: ru + 0.075 * sc, v1: rv - 0.47 * sc, r0: 0.011, r1: 0.006, z: zb + 0.52, flex: 0.62 },
        BranchSeg { u0: ru + 0.075 * sc, v0: rv - 0.47 * sc, u1: ru + 0.135 * sc, v1: rv - 0.54 * sc, r0: 0.006, r1: 0.003, z: zb + 0.55, flex: 0.85 },
        // Upper-right crown branch
        BranchSeg { u0: ru - 0.028 * sc, v0: rv - 0.48 * sc, u1: ru + 0.048 * sc, v1: rv - 0.66 * sc, r0: 0.008, r1: 0.003, z: zb + 0.46, flex: 0.85 },
    ];

    // 2. Volumetric 3-depth-plane foliage clusters:
    //    - Back shadow clusters (z = zb - 0.1..zb + 0.1) sit BEHIND the main boughs
    //    - Mid canopy clusters (z = zb + 0.35..zb + 0.75) interleave WITH branches so wood peeks through
    //    - Foreground sunlit crown clusters (z = zb + 0.85..zb + 1.25) create rich 3D volume
    let clusters = [
        // Back deep-shadow depth clusters (behind branches)
        CanopyCluster { u: ru - 0.08 * sc, v: rv - 0.58 * sc, rx: 0.16 * sc, ry: 0.12 * sc, z: zb - 0.15, phase: 0.3, occlusion: 0.38, density: 0.92 },
        CanopyCluster { u: ru - 0.22 * sc, v: rv - 0.54 * sc, rx: 0.14 * sc, ry: 0.10 * sc, z: zb - 0.10, phase: 1.1, occlusion: 0.44, density: 0.88 },
        CanopyCluster { u: ru + 0.05 * sc, v: rv - 0.56 * sc, rx: 0.13 * sc, ry: 0.11 * sc, z: zb - 0.12, phase: 2.0, occlusion: 0.36, density: 0.90 },
        CanopyCluster { u: ru - 0.14 * sc, v: rv - 0.72 * sc, rx: 0.15 * sc, ry: 0.11 * sc, z: zb - 0.05, phase: 0.8, occlusion: 0.52, density: 0.88 },
        CanopyCluster { u: ru - 0.02 * sc, v: rv - 0.74 * sc, rx: 0.14 * sc, ry: 0.10 * sc, z: zb - 0.08, phase: 2.7, occlusion: 0.48, density: 0.88 },
        // Mid structural blossom clouds (interleaved with branches)
        CanopyCluster { u: ru - 0.33 * sc, v: rv - 0.56 * sc, rx: 0.11 * sc, ry: 0.075 * sc, z: zb + 0.42, phase: 1.6, occlusion: 0.78, density: 0.86 },
        CanopyCluster { u: ru - 0.24 * sc, v: rv - 0.64 * sc, rx: 0.13 * sc, ry: 0.090 * sc, z: zb + 0.45, phase: 0.5, occlusion: 0.82, density: 0.92 },
        CanopyCluster { u: ru - 0.17 * sc, v: rv - 0.47 * sc, rx: 0.12 * sc, ry: 0.075 * sc, z: zb + 0.38, phase: 2.3, occlusion: 0.62, density: 0.86 },
        CanopyCluster { u: ru - 0.06 * sc, v: rv - 0.63 * sc, rx: 0.14 * sc, ry: 0.095 * sc, z: zb + 0.44, phase: 3.1, occlusion: 0.74, density: 0.92 },
        CanopyCluster { u: ru + 0.08 * sc, v: rv - 0.63 * sc, rx: 0.12 * sc, ry: 0.090 * sc, z: zb + 0.40, phase: 1.9, occlusion: 0.66, density: 0.90 },
        CanopyCluster { u: ru + 0.11 * sc, v: rv - 0.50 * sc, rx: 0.11 * sc, ry: 0.075 * sc, z: zb + 0.42, phase: 4.1, occlusion: 0.58, density: 0.86 },
        // High crown apex clusters (catching direct moonlight / twilight glow)
        CanopyCluster { u: ru - 0.19 * sc, v: rv - 0.76 * sc, rx: 0.11 * sc, ry: 0.072 * sc, z: zb + 0.86, phase: 0.9, occlusion: 0.96, density: 0.92 },
        CanopyCluster { u: ru - 0.08 * sc, v: rv - 0.81 * sc, rx: 0.13 * sc, ry: 0.078 * sc, z: zb + 0.92, phase: 1.8, occlusion: 1.00, density: 0.94 },
        CanopyCluster { u: ru + 0.04 * sc, v: rv - 0.76 * sc, rx: 0.11 * sc, ry: 0.075 * sc, z: zb + 0.84, phase: 2.9, occlusion: 0.86, density: 0.90 },
        // Foreground sculpted blossom puffs (rich volume & overhangs)
        CanopyCluster { u: ru - 0.29 * sc, v: rv - 0.48 * sc, rx: 0.095 * sc, ry: 0.060 * sc, z: zb + 0.90, phase: 3.6, occlusion: 0.84, density: 0.84 },
        CanopyCluster { u: ru - 0.14 * sc, v: rv - 0.56 * sc, rx: 0.115 * sc, ry: 0.074 * sc, z: zb + 0.96, phase: 0.2, occlusion: 0.88, density: 0.90 },
        CanopyCluster { u: ru - 0.01 * sc, v: rv - 0.55 * sc, rx: 0.110 * sc, ry: 0.072 * sc, z: zb + 0.94, phase: 2.4, occlusion: 0.80, density: 0.88 },
        CanopyCluster { u: ru + 0.09 * sc, v: rv - 0.56 * sc, rx: 0.095 * sc, ry: 0.064 * sc, z: zb + 0.88, phase: 4.5, occlusion: 0.72, density: 0.84 },
        CanopyCluster { u: ru - 0.22 * sc, v: rv - 0.41 * sc, rx: 0.085 * sc, ry: 0.052 * sc, z: zb + 0.78, phase: 1.3, occlusion: 0.70, density: 0.80 },
        CanopyCluster { u: ru - 0.09 * sc, v: rv - 0.71 * sc, rx: 0.115 * sc, ry: 0.072 * sc, z: zb + 1.05, phase: 3.9, occlusion: 0.95, density: 0.92 },
    ];

    // Draw trunk & branches first into the Z-buffer (interleaved depths let canopy wrap naturally)
    for seg in &branches {
        draw_bark_segment(buf, *seg, spec);
    }

    // Conventional ASCII density ramp for cherry blossom foliage:
    // sparse outer petals -> textured mid foliage -> rich dense blossoms -> sunlit highlights
    let blossom_ramp = ['.', ',', ':', ';', '-', '~', '=', '+', '*', '#', '%', '@'];
    let inv_w = 1.0 / (w.saturating_sub(1).max(1) as f32);
    let inv_h = 1.0 / (h.saturating_sub(1).max(1) as f32);

    for (c_idx, cl) in clusters.iter().enumerate() {
        let (wx, wy) = spec.wind.sample(cl.u, cl.v, spec.time + cl.phase * 0.15);
        let cu = cl.u + wx * spec.sway;
        let cv = cl.v + wy * spec.sway * 0.55;

        let min_x = (((cu - cl.rx * 1.18) * (w as f32)).floor() as i32).max(0);
        let max_x = (((cu + cl.rx * 1.18) * (w as f32)).ceil() as i32).min(w as i32 - 1);
        let min_y = (((cv - cl.ry * 1.18) * (h as f32)).floor() as i32).max(0);
        let max_y = (((cv + cl.ry * 1.18) * (h as f32)).ceil() as i32).min(h as i32 - 1);

        for py in min_y..=max_y {
            let v = (py as f32) * inv_h;
            let dy = (v - cv) / cl.ry.max(0.005);
            for px in min_x..=max_x {
                let u = (px as f32) * inv_w;
                let dx = (u - cu) / cl.rx.max(0.005);
                let r2 = dx * dx + dy * dy;
                if r2 > 1.25 {
                    continue;
                }

                // Organic ragged blossom silhouette via 3D value noise (gently breathing with wind)
                let flutter = (spec.time * 0.55 + cl.phase) as f64;
                let edge_n = value_noise_3d(
                    (u as f64) * 26.0 + (c_idx as f64) * 1.7,
                    (v * 22.0) as f64,
                    flutter * 0.35,
                ) as f32;
                let boundary = 0.78 + edge_n * 0.42;
                if r2 > boundary {
                    continue;
                }

                // Preserve tiny natural negative-space air pockets so branches & twilight sky peek through
                let fine_n = value_noise_3d(
                    (u as f64) * 62.0 + (c_idx as f64) * 3.1,
                    (v * 52.0) as f64,
                    flutter * 0.25,
                ) as f32;
                let core_factor = (1.0 - r2 / boundary).clamp(0.0, 1.0);
                if core_factor < 0.26 && fine_n < (1.0 - cl.density) + 0.18 {
                    continue;
                }

                // 3D normal on the organic blossom puff
                let nx = (dx * 0.92 + (fine_n - 0.5) * 0.35).clamp(-1.0, 1.0);
                let ny = (dy * 0.92 + (edge_n - 0.5) * 0.25).clamp(-1.0, 1.0);
                let nz = (1.0 - (nx * nx + ny * ny).min(0.98)).sqrt();

                // Directional lighting + ambient occlusion + underside self-shadow
                let underside_ao = (1.0 - dy.max(0.0) * 0.52).clamp(0.35, 1.0);
                let eff_ao = (cl.occlusion * underside_ao * (0.65 + 0.35 * core_factor)).clamp(0.15, 1.0);
                let lum = spec.light.shade(nx, ny, nz, eff_ao);
                let micro_lum = (lum * 0.84 + fine_n * 0.24 - (1.0 - core_factor) * 0.14).clamp(0.0, 1.0);

                // Select purposeful ASCII glyph by density & lighting region
                let ch: char = if core_factor < 0.20 {
                    // Airy outer blossom fringe
                    if micro_lum > 0.65 {
                        '*'
                    } else if fine_n > 0.55 {
                        '.'
                    } else {
                        ','
                    }
                } else {
                    let ramp_t = (micro_lum * 0.72 + core_factor * 0.28).clamp(0.0, 1.0);
                    let ri = ((ramp_t * (blossom_ramp.len() - 1) as f32).round() as usize)
                        .min(blossom_ramp.len() - 1);
                    blossom_ramp[ri]
                };

                // Rich 4-stop Sakura truecolor shading (deep plum shadow -> magenta -> pink -> moonlit highlight)
                let fg = if micro_lum < 0.34 {
                    spec.blossom_shadow
                        .lerp(spec.blossom_mid, micro_lum / 0.34)
                } else if micro_lum < 0.72 {
                    spec.blossom_mid
                        .lerp(spec.blossom_pink, (micro_lum - 0.34) / 0.38)
                } else {
                    spec.blossom_pink
                        .lerp(spec.blossom_lit, (micro_lum - 0.72) / 0.28)
                        .add_scaled(spec.light.color, 0.08)
                };

                // Preserve atmospheric backdrop transparency on airy edges; subtle soft tint only in dense core
                let existing_bg = buf
                    .get_cell(px as u16, py as u16)
                    .and_then(|c| c.bg)
                    .map(Rgb::from_color)
                    .unwrap_or(spec.blossom_shadow);
                let bg_tint_alpha = (core_factor * 0.32).clamp(0.0, 0.30);
                let cell_bg = existing_bg.lerp(spec.blossom_shadow.lerp(fg, 0.22), bg_tint_alpha);

                let z = cl.z + nz * 0.28;
                let mut ch_buf = [0u8; 4];
                let ch_str = ch.encode_utf8(&mut ch_buf);
                buf.put_z(
                    px,
                    py,
                    z,
                    ch_str,
                    Some(fg.to_color()),
                    Some(cell_bg.to_color()),
                    1.0,
                );
            }
        }
    }
}

/// Renders physically coherent, multi-depth drifting ASCII particles (petals & wind motes)
/// with depth-based parallax speed, wind gusts, flutter, and Z-buffer occlusion.
pub fn render_ascii_particles(buf: &mut CanvasBuffer, spec: &AsciiParticlesSpec) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 || spec.count == 0 || spec.palette.is_empty() || spec.glyphs.is_empty() {
        return;
    }
    let wf = (w.saturating_sub(1).max(1)) as f32;
    let hf = (h.saturating_sub(1).max(1)) as f32;

    for i in 0..spec.count {
        let base = spec.seed.wrapping_add((i as u32).wrapping_mul(197));
        let depth = hash_f32(base.wrapping_add(1)); // 0.0 = far slow, 1.0 = near fast
        let u0 = hash_f32(base.wrapping_add(2));
        let v0 = hash_f32(base.wrapping_add(3));
        let phase = hash_f32(base.wrapping_add(4)) * 6.283;
        let speed_var = 0.65 + hash_f32(base.wrapping_add(5)) * 0.70;

        // Parallax velocity: closer petals fall and drift faster than distant petals
        let depth_scale = 0.42 + depth * 0.85;
        let vx = spec.wind.direction * (0.048 + spec.wind.strength * 2.4) * depth_scale * speed_var;
        let vy = (0.032 + 0.030 * depth_scale) * speed_var;

        let t = spec.time * spec.wind.speed;
        let flutter_u = 0.018 * (t * (1.4 + depth) + phase).sin();
        let flutter_v = 0.008 * (t * (2.1 + depth * 0.6) + phase * 1.3).cos();

        let u = (u0 + vx * t + flutter_u).rem_euclid(1.0);
        let v = (v0 + vy * t + flutter_v).rem_euclid(1.0);

        let px = (u * wf).round() as i32;
        let py = (v * hf).round() as i32;
        if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
            continue;
        }

        let z = spec.z_min + (spec.z_max - spec.z_min) * depth;

        // Depth-aware glyph selection: far petals use tiny `.` / `,`, near petals spin across all glyphs
        let glyph = if depth < 0.30 {
            if (i % 2) == 0 { '.' } else { ',' }
        } else {
            let spin = ((t * (1.8 + depth) + phase) as usize + i) % spec.glyphs.len();
            spec.glyphs[spin]
        };

        let col_idx = (i + (depth * 3.0) as usize) % spec.palette.len();
        let base_col = spec.palette[col_idx];
        let fg = base_col.scale(0.55 + 0.45 * depth);

        let existing_bg = buf
            .get_cell(px as u16, py as u16)
            .and_then(|c| c.bg);

        let mut ch_buf = [0u8; 4];
        let ch_str = glyph.encode_utf8(&mut ch_buf);
        buf.put_z(px, py, z, ch_str, Some(fg.to_color()), existing_bg, 1.0);
    }
}
