//! Linear-space multi-channel Surface framebuffer, ping-pong state, blending compositor,
//! and anti-aliased 2D geometry rasterizer (points, lines, variable-width polylines,
//! quadratic/cubic Béziers with taper, supersampled polygons, circles, rects, and analytical gradients).

use crate::render::budget::{RenderCaps, ResourceTracker, TrackedAllocation, WorkBudget};
use crate::render::color::{ColorRamp, Rgba};
use crate::render::math::{Vec2, atan2, clamp, floor, mix, smoothstep, sqrt};
use rayon::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendMode {
    /// Overwrites destination RGB while keeping source color cleanly (for opaque/coverage passes).
    Overwrite,
    /// Standard Porter-Duff straight-alpha / linear over composite.
    #[default]
    Alpha,
    /// Alias for linear src-over composite.
    Normal,
    /// Additive HDR blend (`dst + src * src.a`).
    Add,
    /// Screen blend (`1 - (1 - dst) * (1 - src)` clamped to `[0, 1]` before HDR preserve).
    Screen,
    /// Multiplicative modulation (`dst * mix(1, src, src.a)`).
    Multiply,
    /// Channel-wise maximum (`max(dst, src * src.a)`).
    Max,
}

impl BlendMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "overwrite" | "replace" => Ok(Self::Overwrite),
            "alpha" => Ok(Self::Alpha),
            "normal" | "over" => Ok(Self::Normal),
            "add" | "additive" => Ok(Self::Add),
            "screen" => Ok(Self::Screen),
            "multiply" | "mul" => Ok(Self::Multiply),
            "max" => Ok(Self::Max),
            other => Err(format!(
                "Invalid blend mode '{other}' (expected 'normal', 'alpha', 'add', 'screen', 'multiply', 'max', or 'overwrite')"
            )),
        }
    }

    #[inline]
    pub fn blend_pixel(self, dst: Rgba, src: Rgba, coverage: f32) -> Rgba {
        let cov = coverage.clamp(0.0, 1.0);
        let a = (src.a * cov).clamp(0.0, 1.0);
        if a <= 1e-6 && self != Self::Overwrite {
            return dst;
        }
        match self {
            Self::Overwrite => {
                if cov >= 0.9999 {
                    src
                } else {
                    Rgba::new(
                        mix(dst.r, src.r, cov),
                        mix(dst.g, src.g, cov),
                        mix(dst.b, src.b, cov),
                        mix(dst.a, src.a, cov),
                    )
                }
            }
            Self::Alpha | Self::Normal => Rgba::new(
                dst.r * (1.0 - a) + src.r * a,
                dst.g * (1.0 - a) + src.g * a,
                dst.b * (1.0 - a) + src.b * a,
                a + dst.a * (1.0 - a),
            ),
            Self::Add => Rgba::new(
                dst.r + src.r * a,
                dst.g + src.g * a,
                dst.b + src.b * a,
                (dst.a + a).min(1.0),
            ),
            Self::Screen => {
                let sr = src.r.clamp(0.0, 1.0);
                let sg = src.g.clamp(0.0, 1.0);
                let sb = src.b.clamp(0.0, 1.0);
                let dr = dst.r.clamp(0.0, 1.0);
                let dg = dst.g.clamp(0.0, 1.0);
                let db = dst.b.clamp(0.0, 1.0);
                let nr = 1.0 - (1.0 - dr) * (1.0 - sr);
                let ng = 1.0 - (1.0 - dg) * (1.0 - sg);
                let nb = 1.0 - (1.0 - db) * (1.0 - sb);
                Rgba::new(
                    mix(dst.r, nr, a),
                    mix(dst.g, ng, a),
                    mix(dst.b, nb, a),
                    (dst.a + a * (1.0 - dst.a)).min(1.0),
                )
            }
            Self::Multiply => Rgba::new(
                mix(dst.r, dst.r * src.r, a),
                mix(dst.g, dst.g * src.g, a),
                mix(dst.b, dst.b * src.b, a),
                (dst.a + a * (1.0 - dst.a)).min(1.0),
            ),
            Self::Max => Rgba::new(
                dst.r.max(src.r * a),
                dst.g.max(src.g * a),
                dst.b.max(src.b * a),
                dst.a.max(a),
            ),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurfaceChannelsSpec {
    pub depth: bool,
    pub normal: bool,
    pub emissive: bool,
    pub id: bool,
    pub custom_count: usize,
}

impl SurfaceChannelsSpec {
    pub fn parse_list<'a, I: IntoIterator<Item = &'a str>>(
        names: I,
        caps: &RenderCaps,
    ) -> Result<Self, String> {
        let mut spec = Self::default();
        for raw in names {
            match raw.trim().to_ascii_lowercase().as_str() {
                "depth" => spec.depth = true,
                "normal" => spec.normal = true,
                "emissive" => spec.emissive = true,
                "id" => spec.id = true,
                "custom0" => spec.custom_count = spec.custom_count.max(1),
                "custom1" => spec.custom_count = spec.custom_count.max(2),
                "custom2" => spec.custom_count = spec.custom_count.max(3),
                "custom3" => spec.custom_count = spec.custom_count.max(4),
                s if s.starts_with("custom") => {
                    return Err(format!(
                        "Custom channel '{raw}' exceeds maximum {} aux custom channels (custom0..custom3)",
                        caps.max_aux_channels
                    ));
                }
                other => {
                    return Err(format!(
                        "Unknown surface auxiliary channel '{other}' (expected depth, normal, emissive, id, custom0..custom3)"
                    ));
                }
            }
        }
        if spec.custom_count > caps.max_aux_channels {
            return Err(format!(
                "Custom channel count {} exceeds limit {}",
                spec.custom_count, caps.max_aux_channels
            ));
        }
        Ok(spec)
    }

    pub fn bytes_per_pixel(&self, has_back: bool) -> usize {
        let base = std::mem::size_of::<Rgba>() * if has_back { 2 } else { 1 };
        let d = if self.depth { 4 } else { 0 };
        let n = if self.normal { 12 } else { 0 };
        let e = if self.emissive { 12 } else { 0 };
        let i = if self.id { 4 } else { 0 };
        let c = self.custom_count * 4;
        base + d + n + e + i + c
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl ClipRect {
    pub fn full(w: u32, h: u32) -> Self {
        Self {
            x0: 0,
            y0: 0,
            x1: w as i32,
            y1: h as i32,
        }
    }

    #[inline]
    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.x0.max(other.x0);
        let y0 = self.y0.max(other.y0);
        let x1 = self.x1.min(other.x1).max(x0);
        let y1 = self.y1.min(other.y1).max(y0);
        Self { x0, y0, x1, y1 }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum GradientFillKind {
    Linear { p0: Vec2, p1: Vec2 },
    Radial { center: Vec2, radius: f32 },
    Conic { center: Vec2, angle_offset: f32 },
}

/// Linear RGBA pixel framebuffer with optional auxiliary channels, ping-pong buffer,
/// clipping stack, anti-aliased 2D rasterization, and container memory tracking.
pub struct Surface {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub rgba: Vec<Rgba>,
    pub back_rgba: Option<Vec<Rgba>>,
    pub depth: Option<Vec<f32>>,
    pub normal: Option<Vec<[f32; 3]>>,
    pub emissive: Option<Vec<[f32; 3]>>,
    pub id: Option<Vec<u32>>,
    pub custom: Vec<Vec<f32>>,
    pub channels: SurfaceChannelsSpec,
    clip_stack: Vec<ClipRect>,
    tracker: ResourceTracker,
    allocation: TrackedAllocation,
}

impl Surface {
    pub fn validate_dims(w: u32, h: u32, caps: &RenderCaps) -> Result<usize, String> {
        if w == 0 || h == 0 {
            return Err(format!("Surface dimensions must be positive (got {w}x{h})"));
        }
        if w > caps.max_surface_dim || h > caps.max_surface_dim {
            return Err(format!(
                "[SECURITY] Surface dimensions {w}x{h} exceed cap {}",
                caps.max_surface_dim
            ));
        }
        let pixels = (w as usize).saturating_mul(h as usize);
        if pixels > caps.max_surface_pixels {
            return Err(format!(
                "[SECURITY] Surface pixel count {pixels} ({w}x{h}) exceeds cap {}",
                caps.max_surface_pixels
            ));
        }
        Ok(pixels)
    }

    pub fn new(
        width: u32,
        height: u32,
        scale: f32,
        channels: SurfaceChannelsSpec,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        let caps = RenderCaps::default();
        let pixels = Self::validate_dims(width, height, &caps)?;
        let bytes = pixels.saturating_mul(channels.bytes_per_pixel(false));
        let allocation = tracker.try_alloc(bytes, "Surface")?;
        let scale = if scale.is_finite() {
            scale.clamp(0.25, 2.0)
        } else {
            1.0
        };
        let depth = channels.depth.then(|| vec![f32::INFINITY; pixels]);
        let normal = channels.normal.then(|| vec![[0.0, 0.0, 1.0]; pixels]);
        let emissive = channels.emissive.then(|| vec![[0.0, 0.0, 0.0]; pixels]);
        let id = channels.id.then(|| vec![0u32; pixels]);
        let mut custom = Vec::with_capacity(channels.custom_count);
        for _ in 0..channels.custom_count {
            custom.push(vec![0.0f32; pixels]);
        }

        Ok(Self {
            width,
            height,
            scale,
            rgba: vec![Rgba::TRANSPARENT; pixels],
            back_rgba: None,
            depth,
            normal,
            emissive,
            id,
            custom,
            channels,
            clip_stack: Vec::new(),
            tracker,
            allocation,
        })
    }

    pub fn memory_bytes(&self) -> usize {
        self.allocation.bytes()
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        if self.width == width && self.height == height {
            return Ok(());
        }
        let caps = RenderCaps::default();
        let pixels = Self::validate_dims(width, height, &caps)?;
        let has_back = self.back_rgba.is_some();
        let new_bytes = pixels.saturating_mul(self.channels.bytes_per_pixel(has_back));
        self.allocation.resize(new_bytes, "Surface")?;

        self.width = width;
        self.height = height;
        self.rgba = vec![Rgba::TRANSPARENT; pixels];
        if has_back {
            self.back_rgba = Some(vec![Rgba::TRANSPARENT; pixels]);
        }
        if self.channels.depth {
            self.depth = Some(vec![f32::INFINITY; pixels]);
        }
        if self.channels.normal {
            self.normal = Some(vec![[0.0, 0.0, 1.0]; pixels]);
        }
        if self.channels.emissive {
            self.emissive = Some(vec![[0.0, 0.0, 0.0]; pixels]);
        }
        if self.channels.id {
            self.id = Some(vec![0u32; pixels]);
        }
        for ch in &mut self.custom {
            *ch = vec![0.0f32; pixels];
        }
        self.clip_stack.clear();
        Ok(())
    }

    pub fn ensure_back_buffer(&mut self) -> Result<(), String> {
        if self.back_rgba.is_some() {
            return Ok(());
        }
        let pixels = (self.width as usize).saturating_mul(self.height as usize);
        let new_bytes = pixels.saturating_mul(self.channels.bytes_per_pixel(true));
        self.allocation.resize(new_bytes, "Surface(ping-pong)")?;
        self.back_rgba = Some(vec![Rgba::TRANSPARENT; pixels]);
        Ok(())
    }

    /// Swaps primary `rgba` with `back_rgba` cleanly in O(1) pointer exchange (allocates back on first use).
    pub fn swap_ping_pong(&mut self) -> Result<(), String> {
        self.ensure_back_buffer()?;
        if let Some(back) = &mut self.back_rgba {
            core::mem::swap(&mut self.rgba, back);
        }
        Ok(())
    }

    pub fn tracker(&self) -> &ResourceTracker {
        &self.tracker
    }

    pub fn active_clip(&self) -> ClipRect {
        self.clip_stack
            .last()
            .copied()
            .unwrap_or_else(|| ClipRect::full(self.width, self.height))
    }

    pub fn push_clip(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let req = ClipRect {
            x0: x,
            y0: y,
            x1: x.saturating_add(w.max(0)),
            y1: y.saturating_add(h.max(0)),
        };
        let merged = self.active_clip().intersect(req);
        self.clip_stack.push(merged);
    }

    pub fn pop_clip(&mut self) -> bool {
        self.clip_stack.pop().is_some()
    }

    pub fn clear(&mut self, col: Rgba) {
        self.rgba.par_chunks_mut(1024).for_each(|chunk| {
            chunk.fill(col);
        });
        if let Some(d) = &mut self.depth {
            d.par_chunks_mut(4096).for_each(|c| c.fill(f32::INFINITY));
        }
        if let Some(n) = &mut self.normal {
            n.par_chunks_mut(2048).for_each(|c| c.fill([0.0, 0.0, 1.0]));
        }
        if let Some(e) = &mut self.emissive {
            e.par_chunks_mut(2048).for_each(|c| c.fill([0.0, 0.0, 0.0]));
        }
        if let Some(id) = &mut self.id {
            id.par_chunks_mut(4096).for_each(|c| c.fill(0));
        }
        for c in &mut self.custom {
            c.par_chunks_mut(4096).for_each(|ch| ch.fill(0.0));
        }
    }

    #[inline]
    pub fn pixel_index(&self, x: i32, y: i32) -> Option<usize> {
        let clip = self.active_clip();
        if x < clip.x0 || x >= clip.x1 || y < clip.y0 || y >= clip.y1 {
            return None;
        }
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        Some((y as usize) * (self.width as usize) + (x as usize))
    }

    #[inline]
    pub fn get_pixel(&self, x: i32, y: i32) -> Rgba {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return Rgba::TRANSPARENT;
        }
        self.rgba[(y as usize) * (self.width as usize) + (x as usize)]
    }

    #[inline]
    pub fn blend_pixel_at(&mut self, x: i32, y: i32, col: Rgba, coverage: f32, blend: BlendMode) {
        if let Some(idx) = self.pixel_index(x, y) {
            self.rgba[idx] = blend.blend_pixel(self.rgba[idx], col, coverage);
        }
    }

    /// Bilinear normalized UV sampling (`u, v in [0, 1]`, edge-clamped).
    pub fn sample_bilinear(&self, u: f32, v: f32) -> Rgba {
        if self.width == 0 || self.height == 0 {
            return Rgba::TRANSPARENT;
        }
        let fx = u.clamp(0.0, 1.0) * (self.width as f32) - 0.5;
        let fy = v.clamp(0.0, 1.0) * (self.height as f32) - 0.5;
        let x0 = floor(fx) as i32;
        let y0 = floor(fy) as i32;
        let tx = fx - (x0 as f32);
        let ty = fy - (y0 as f32);
        let max_x = (self.width - 1) as i32;
        let max_y = (self.height - 1) as i32;

        let cx0 = x0.clamp(0, max_x) as usize;
        let cx1 = (x0 + 1).clamp(0, max_x) as usize;
        let cy0 = y0.clamp(0, max_y) as usize;
        let cy1 = (y0 + 1).clamp(0, max_y) as usize;
        let stride = self.width as usize;

        let p00 = self.rgba[cy0 * stride + cx0];
        let p10 = self.rgba[cy0 * stride + cx1];
        let p01 = self.rgba[cy1 * stride + cx0];
        let p11 = self.rgba[cy1 * stride + cx1];
        p00.lerp_linear(p10, tx)
            .lerp_linear(p01.lerp_linear(p11, tx), ty)
    }

    /// Composites `src` onto `self` inside optional destination pixel rect.
    #[allow(clippy::too_many_arguments)]
    pub fn composite(
        &mut self,
        src: &Surface,
        blend: BlendMode,
        opacity: f32,
        dst_x: i32,
        dst_y: i32,
        dst_w: i32,
        dst_h: i32,
        budget: Option<&mut WorkBudget>,
    ) -> Result<(), String> {
        let dw = if dst_w <= 0 { src.width as i32 } else { dst_w };
        let dh = if dst_h <= 0 { src.height as i32 } else { dst_h };
        let clip = self.active_clip();
        let x0 = dst_x.max(clip.x0).max(0);
        let y0 = dst_y.max(clip.y0).max(0);
        let x1 = (dst_x + dw).min(clip.x1).min(self.width as i32);
        let y1 = (dst_y + dh).min(clip.y1).min(self.height as i32);
        if x1 <= x0 || y1 <= y0 {
            return Ok(());
        }
        let op = opacity.clamp(0.0, 1.0);
        if let Some(b) = budget {
            let area = ((x1 - x0) as u64) * ((y1 - y0) as u64);
            b.charge(area, "surface:composite")
                .map_err(|e| e.to_string())?;
        }

        let same_size = dw as u32 == src.width && dh as u32 == src.height;
        let self_w = self.width as usize;
        self.rgba
            .par_chunks_mut(self_w)
            .enumerate()
            .filter(|(y, _)| (*y as i32) >= y0 && (*y as i32) < y1)
            .for_each(|(y, row)| {
                let py = y as i32;
                let v = (py - dst_y) as f32 / (dh.max(1) as f32);
                for x in x0..x1 {
                    let s_col = if same_size {
                        let sx = (x - dst_x) as usize;
                        let sy = (py - dst_y) as usize;
                        src.rgba[sy * (src.width as usize) + sx]
                    } else {
                        let u = (x - dst_x) as f32 / (dw.max(1) as f32);
                        src.sample_bilinear(u, v)
                    };
                    row[x as usize] = blend.blend_pixel(row[x as usize], s_col, op);
                }
            });
        Ok(())
    }

    // -------------------------------------------------------------------------
    // 2D Anti-Aliased Rasterizer (distance-based capsule/disc/SSAA coverage)
    // -------------------------------------------------------------------------

    pub fn draw_point(
        &mut self,
        x: f32,
        y: f32,
        radius: f32,
        col: Rgba,
        softness: f32,
        blend: BlendMode,
    ) {
        let r = radius.max(0.5);
        let aa = softness.clamp(0.5, r.max(1.0));
        let outer = r + aa * 0.5;
        let clip = self.active_clip();
        let x0 = (floor(x - outer) as i32).max(clip.x0);
        let x1 = (crate::render::math::ceil(x + outer) as i32).min(clip.x1 - 1);
        let y0 = (floor(y - outer) as i32).max(clip.y0);
        let y1 = (crate::render::math::ceil(y + outer) as i32).min(clip.y1 - 1);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let dx = (px as f32 + 0.5) - x;
                let dy = (py as f32 + 0.5) - y;
                let d = sqrt(dx * dx + dy * dy);
                let cov = 1.0 - smoothstep(r - aa * 0.5, r + aa * 0.5, d);
                if cov > 1e-4 {
                    self.blend_pixel_at(px, py, col, cov, blend);
                }
            }
        }
    }

    /// Draws an analytical anti-aliased variable-width capsule segment from `(x0, y0, r0)` to `(x1, y1, r1)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_tapered_segment(
        &mut self,
        p0: Vec2,
        p1: Vec2,
        w0: f32,
        w1: f32,
        col: Rgba,
        blend: BlendMode,
    ) {
        let r0 = (w0 * 0.5).max(0.45);
        let r1 = (w1 * 0.5).max(0.45);
        let max_r = r0.max(r1) + 1.0;
        let clip = self.active_clip();
        let bx0 = (floor(p0.x.min(p1.x) - max_r) as i32).max(clip.x0);
        let bx1 = (crate::render::math::ceil(p0.x.max(p1.x) + max_r) as i32).min(clip.x1 - 1);
        let by0 = (floor(p0.y.min(p1.y) - max_r) as i32).max(clip.y0);
        let by1 = (crate::render::math::ceil(p0.y.max(p1.y) + max_r) as i32).min(clip.y1 - 1);
        if bx1 < bx0 || by1 < by0 {
            return;
        }
        let ab = p1 - p0;
        let len_sq = ab.length_sq();
        for py in by0..=by1 {
            for px in bx0..=bx1 {
                let p = Vec2::new(px as f32 + 0.5, py as f32 + 0.5);
                let t = if len_sq > 1e-8 {
                    clamp((p - p0).dot(ab) / len_sq, 0.0, 1.0)
                } else {
                    0.0
                };
                let closest = p0 + ab * t;
                let dist = (p - closest).length();
                let rad = mix(r0, r1, t);
                let cov = clamp(rad + 0.5 - dist, 0.0, 1.0);
                if cov > 1e-4 {
                    self.blend_pixel_at(px, py, col, cov, blend);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        col: Rgba,
        blend: BlendMode,
    ) {
        self.draw_tapered_segment(
            Vec2::new(x0, y0),
            Vec2::new(x1, y1),
            width,
            width,
            col,
            blend,
        );
    }

    pub fn draw_polyline(
        &mut self,
        points: &[Vec2],
        widths: &[f32],
        default_w: f32,
        col: Rgba,
        closed: bool,
        blend: BlendMode,
    ) {
        if points.len() < 2 {
            if let Some(p) = points.first() {
                let w = widths.first().copied().unwrap_or(default_w);
                self.draw_point(p.x, p.y, (w * 0.5).max(0.5), col, 1.0, blend);
            }
            return;
        }
        let count = if closed {
            points.len()
        } else {
            points.len() - 1
        };
        for i in 0..count {
            let j = (i + 1) % points.len();
            let w0 = widths.get(i).copied().unwrap_or(default_w);
            let w1 = widths.get(j).copied().unwrap_or(default_w);
            self.draw_tapered_segment(points[i], points[j], w0, w1, col, blend);
        }
    }

    /// Evaluates quadratic or cubic Bézier curve, subdivides into deterministic arc-length steps,
    /// and strokes smoothly with tapered width `(w0 -> w1)` and analytical capsule AA.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_bezier(
        &mut self,
        p0: Vec2,
        p1: Vec2,
        p2: Vec2,
        p3: Option<Vec2>,
        w0: f32,
        w1: f32,
        steps: usize,
        col: Rgba,
        blend: BlendMode,
    ) {
        let n = steps.clamp(4, 256);
        let eval = |t: f32| -> Vec2 {
            let it = 1.0 - t;
            match p3 {
                Some(q3) => {
                    p0 * (it * it * it)
                        + p1 * (3.0 * it * it * t)
                        + p2 * (3.0 * it * t * t)
                        + q3 * (t * t * t)
                }
                None => p0 * (it * it) + p1 * (2.0 * it * t) + p2 * (t * t),
            }
        };
        let mut prev_p = p0;
        let mut prev_w = w0;
        for i in 1..=n {
            let t = (i as f32) / (n as f32);
            let cur_p = eval(t);
            let cur_w = mix(w0, w1, t);
            self.draw_tapered_segment(prev_p, cur_p, prev_w, cur_w, col, blend);
            prev_p = cur_p;
            prev_w = cur_w;
        }
    }

    /// 4x4 subpixel supersampled scanline polygon fill (non-zero / even-odd clean).
    pub fn draw_polygon_fill(&mut self, points: &[Vec2], col: Rgba, blend: BlendMode) {
        if points.len() < 3 {
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for p in points {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
        }
        let clip = self.active_clip();
        let x0 = (floor(min_x) as i32).max(clip.x0);
        let x1 = (crate::render::math::ceil(max_x) as i32).min(clip.x1 - 1);
        let y0 = (floor(min_y) as i32).max(clip.y0);
        let y1 = (crate::render::math::ceil(max_y) as i32).min(clip.y1 - 1);
        if x1 < x0 || y1 < y0 {
            return;
        }

        const SUB: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
        let mut inter_x = Vec::with_capacity(16);
        for py in y0..=y1 {
            // Track 4 subpixel scanlines across row py -> accumulate coverage per pixel
            let row_w = (x1 - x0 + 1) as usize;
            let mut hits = vec![0u8; row_w];
            for &sy_off in &SUB {
                let sy = (py as f32) + sy_off;
                inter_x.clear();
                let n = points.len();
                for i in 0..n {
                    let a = points[i];
                    let b = points[(i + 1) % n];
                    if (a.y <= sy && b.y > sy) || (b.y <= sy && a.y > sy) {
                        let t = (sy - a.y) / (b.y - a.y);
                        inter_x.push(a.x + t * (b.x - a.x));
                    }
                }
                inter_x.sort_by(f32::total_cmp);
                for pair in inter_x.chunks_exact(2) {
                    let xa = pair[0];
                    let xb = pair[1];
                    let ix0 = (floor(xa) as i32).max(x0);
                    let ix1 = (crate::render::math::ceil(xb) as i32).min(x1);
                    for px in ix0..=ix1 {
                        let mut c = 0u8;
                        for &sx_off in &SUB {
                            let sx = (px as f32) + sx_off;
                            if sx >= xa && sx < xb {
                                c += 1;
                            }
                        }
                        hits[(px - x0) as usize] += c;
                    }
                }
            }
            for (dx, &hcount) in hits.iter().enumerate() {
                if hcount > 0 {
                    let cov = (hcount as f32) * (1.0 / 16.0);
                    self.blend_pixel_at(x0 + dx as i32, py, col, cov, blend);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_circle(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        fill: bool,
        stroke_w: f32,
        col: Rgba,
        blend: BlendMode,
    ) {
        let r = radius.max(0.0);
        let half_s = (stroke_w * 0.5).max(0.5);
        let outer = r + half_s + 1.0;
        let clip = self.active_clip();
        let x0 = (floor(cx - outer) as i32).max(clip.x0);
        let x1 = (crate::render::math::ceil(cx + outer) as i32).min(clip.x1 - 1);
        let y0 = (floor(cy - outer) as i32).max(clip.y0);
        let y1 = (crate::render::math::ceil(cy + outer) as i32).min(clip.y1 - 1);
        for py in y0..=y1 {
            for px in x0..=x1 {
                let d = sqrt(((px as f32 + 0.5) - cx).powi(2) + ((py as f32 + 0.5) - cy).powi(2));
                let cov = if fill {
                    clamp(r + 0.5 - d, 0.0, 1.0)
                } else {
                    clamp(half_s + 0.5 - (d - r).abs(), 0.0, 1.0)
                };
                if cov > 1e-4 {
                    self.blend_pixel_at(px, py, col, cov, blend);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fill: bool,
        stroke_w: f32,
        col: Rgba,
        blend: BlendMode,
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        if fill {
            let pts = [
                Vec2::new(x, y),
                Vec2::new(x + w, y),
                Vec2::new(x + w, y + h),
                Vec2::new(x, y + h),
            ];
            self.draw_polygon_fill(&pts, col, blend);
        } else {
            let pts = [
                Vec2::new(x, y),
                Vec2::new(x + w, y),
                Vec2::new(x + w, y + h),
                Vec2::new(x, y + h),
            ];
            let sw = stroke_w.max(1.0);
            self.draw_polyline(&pts, &[sw, sw, sw, sw], sw, col, true, blend);
        }
    }

    pub fn fill_gradient(
        &mut self,
        kind: GradientFillKind,
        ramp: &ColorRamp,
        blend: BlendMode,
        opacity: f32,
    ) {
        let clip = self.active_clip();
        let w = self.width;
        let op = opacity.clamp(0.0, 1.0);
        let fw = self.width.max(1) as f32;
        let fh = self.height.max(1) as f32;

        self.rgba
            .par_chunks_mut(w as usize)
            .enumerate()
            .filter(|(y, _)| (*y as i32) >= clip.y0 && (*y as i32) < clip.y1)
            .for_each(|(py, row)| {
                let v = (py as f32 + 0.5) / fh;
                for px in clip.x0..clip.x1 {
                    let u = (px as f32 + 0.5) / fw;
                    let t = match kind {
                        GradientFillKind::Linear { p0, p1 } => {
                            let d = p1 - p0;
                            let len_sq = d.length_sq();
                            if len_sq > 1e-8 {
                                clamp((Vec2::new(u, v) - p0).dot(d) / len_sq, 0.0, 1.0)
                            } else {
                                0.0
                            }
                        }
                        GradientFillKind::Radial { center, radius } => {
                            let r = radius.max(1e-6);
                            clamp((Vec2::new(u, v) - center).length() / r, 0.0, 1.0)
                        }
                        GradientFillKind::Conic {
                            center,
                            angle_offset,
                        } => {
                            let dv = Vec2::new(u, v) - center;
                            let ang = atan2(dv.y, dv.x) - angle_offset;
                            let wrapped = ang.rem_euclid(core::f32::consts::TAU);
                            wrapped / core::f32::consts::TAU
                        }
                    };
                    let col = ramp.sample(t);
                    row[px as usize] = blend.blend_pixel(row[px as usize], col, op);
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_rejects_excessive_dimensions_and_tracks_memory() {
        let tracker = ResourceTracker::new("surf_test", 1024 * 1024);
        assert!(
            Surface::new(
                100_000,
                100_000,
                1.0,
                SurfaceChannelsSpec::default(),
                tracker.clone()
            )
            .is_err()
        );
        assert_eq!(tracker.allocated_bytes(), 0);

        {
            let mut s =
                Surface::new(64, 32, 1.0, SurfaceChannelsSpec::default(), tracker.clone()).unwrap();
            assert_eq!(tracker.allocated_bytes(), 64 * 32 * 16);
            s.swap_ping_pong().unwrap();
            assert_eq!(tracker.allocated_bytes(), 64 * 32 * 32);
        }
        assert_eq!(tracker.allocated_bytes(), 0);
    }

    #[test]
    fn raster_2d_draws_bezier_taper_and_respects_clip_rect() {
        let tracker = ResourceTracker::for_container("clip_test");
        let mut s = Surface::new(40, 20, 1.0, SurfaceChannelsSpec::default(), tracker).unwrap();
        s.push_clip(5, 5, 10, 10);
        s.draw_bezier(
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 20.0),
            Vec2::new(20.0, 10.0),
            None,
            4.0,
            1.0,
            16,
            Rgba::WHITE,
            BlendMode::Alpha,
        );
        // Outside clip must stay transparent
        assert_eq!(s.get_pixel(1, 1).a, 0.0);
        assert_eq!(s.get_pixel(25, 12).a, 0.0);
        // Inside clip along quadratic midpoint (t=0.5 -> (10.0, 12.5)) must have coverage
        assert!(s.get_pixel(10, 12).a > 0.5);
        let clip_cov: usize = (5..15)
            .flat_map(|y| (5..15).map(move |x| (x, y)))
            .filter(|&(x, y)| s.get_pixel(x, y).a > 0.05)
            .count();
        assert!(clip_cov > 10);
    }
}
