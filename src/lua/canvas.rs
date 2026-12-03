use crate::animation::surface::{
    GradientFillSpec, GradientStop, HeightfieldBand, HeightfieldHarmonic, HeightfieldPeak,
    HeightfieldSpec, LightModel, ParticleFieldSpec, RadialFieldSpec, Rgb as SurfaceRgb,
    ScatterPointsSpec, ShadedEllipsoidSpec, TaperedSegmentSpec, VectorField, WaveBandSpec,
    render_gradient_fill, render_heightfield, render_particle_field, render_radial_field,
    render_scatter_points, render_shaded_ellipsoid, render_tapered_segment, render_wave_band,
};
use crate::ui::theme::{Theme, blend_color, parse_color};
use mlua::{Function, Lua, Table, UserData, UserDataFields, UserDataMethods, Value};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::sync::{Arc, Mutex};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Debug, Clone)]
pub struct CanvasCell {
    pub ch: String,
    pub fg: Option<Color>,
    pub bg: Option<Color>,
    pub intensity: f32,
}

/// Isolated, clipping, z-buffered cell canvas bound exclusively to a single rendering unit
/// (a container, the background layer, or an independent animation).
/// Rectangular clickable region registered in local Canvas coordinates during `render`.
#[derive(Debug, Clone, PartialEq)]
pub struct InteractiveRegion {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub w: u16,
    pub h: u16,
    /// When `true`, hit-testing compares against `local_y + scroll_offset` (content coordinates).
    /// When `false` (default), coordinates are already screen-local to `inner_rect`.
    pub scrollable: bool,
    pub data: Option<serde_json::Value>,
}

/// Frame render telemetry populated by `Surface`/`Encoder` presentation and native frame timing.
#[derive(Debug, Clone)]
pub struct CanvasRenderMetrics {
    pub ms_cpu: f64,
    pub work_units: u64,
    pub scale: f32,
    pub quality: String,
    pub bytes_cold: usize,
    pub bytes_diff: usize,
    pub cells_changed: usize,
    pub mean_luma: f32,
    pub suppressed_flashes: u64,
    pub flash_scale: f32,
}

impl Default for CanvasRenderMetrics {
    fn default() -> Self {
        Self {
            ms_cpu: 0.0,
            work_units: 0,
            scale: 1.0,
            quality: "auto".to_string(),
            bytes_cold: 0,
            bytes_diff: 0,
            cells_changed: 0,
            mean_luma: 0.0,
            suppressed_flashes: 0,
            flash_scale: 1.0,
        }
    }
}

/// Isolated, clipping, z-buffered cell canvas bound exclusively to a single rendering unit
/// (a container, the background layer, or an independent animation).
#[derive(Debug, Clone)]
pub struct CanvasBuffer {
    pub owner_name: String,
    pub owner_description: String,
    pub width: u16,
    pub height: u16,
    pub cell_aspect: f64,
    cells: Vec<Option<CanvasCell>>,
    zbuf: Vec<f32>,
    pub regions: Vec<InteractiveRegion>,
    pub light: LightModel,
    pub field: VectorField,
    pub render_metrics: CanvasRenderMetrics,
}

impl CanvasBuffer {
    pub fn new(width: u16, height: u16) -> Self {
        Self::new_named("canvas", "", width, height)
    }

    pub fn new_named(
        owner_name: impl Into<String>,
        owner_description: impl Into<String>,
        width: u16,
        height: u16,
    ) -> Self {
        let len = (width as usize).saturating_mul(height as usize);
        Self {
            owner_name: owner_name.into(),
            owner_description: owner_description.into(),
            width,
            height,
            cell_aspect: 0.5,
            cells: vec![None; len],
            zbuf: vec![f32::NEG_INFINITY; len],
            regions: Vec::new(),
            light: LightModel::default(),
            field: VectorField::default(),
            render_metrics: CanvasRenderMetrics::default(),
        }
    }

    pub fn set_identity(&mut self, name: impl Into<String>, description: impl Into<String>) {
        self.owner_name = name.into();
        self.owner_description = description.into();
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        if self.width == width && self.height == height {
            return;
        }
        self.width = width;
        self.height = height;
        let len = (width as usize).saturating_mul(height as usize);
        self.cells = vec![None; len];
        self.zbuf = vec![f32::NEG_INFINITY; len];
        self.regions.clear();
    }

    pub fn begin_frame(&mut self) {
        self.cells.fill(None);
        self.zbuf.fill(f32::NEG_INFINITY);
        self.regions.clear();
        self.render_metrics.ms_cpu = 0.0;
        self.render_metrics.work_units = 0;
        self.render_metrics.bytes_cold = 0;
        self.render_metrics.bytes_diff = 0;
        self.render_metrics.cells_changed = 0;
        self.render_metrics.mean_luma = 0.0;
    }

    /// Immediately invalidates all clickable regions (e.g. after page push/pop/replace)
    /// so queued mouse events in the same input pass receive `region = nil` until next render.
    /// Sets a single 2x4 Unicode Braille subpixel dot (`sx` in `0..width*2`, `sy` in `0..height*4`).
    /// Merges the dot bit into any existing Braille character at that cell so curves and waveforms
    /// compose cleanly without overwriting neighboring subpixels.
    pub fn braille_dot(&mut self, sx: i32, sy: i32, fg: Option<Color>, bg: Option<Color>, z: f32) {
        if sx < 0 || sy < 0 || self.width == 0 || self.height == 0 {
            return;
        }
        let cx = sx / 2;
        let cy = sy / 4;
        if cx < 0 || cy < 0 || cx >= self.width as i32 || cy >= self.height as i32 {
            return;
        }
        let sub_x = (sx % 2) as usize;
        let sub_y = (sy % 4) as usize;
        // Standard Unicode Braille dot bit layout:
        // col 0: bits 0,1,2,6 (0x01, 0x02, 0x04, 0x40)
        // col 1: bits 3,4,5,7 (0x08, 0x10, 0x20, 0x80)
        const BITS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
        let bit = BITS[sub_x][sub_y];

        let idx = (cy as usize) * (self.width as usize) + (cx as usize);
        if z < self.zbuf[idx] {
            return;
        }
        let existing_mask = self.cells[idx]
            .as_ref()
            .and_then(|c| c.ch.chars().next())
            .and_then(|ch| {
                let cp = ch as u32;
                if (0x2800..=0x28FF).contains(&cp) {
                    Some((cp - 0x2800) as u8)
                } else {
                    None
                }
            })
            .unwrap_or(0);
        let merged = char::from_u32(0x2800 + u32::from(existing_mask | bit)).unwrap_or('⠀');
        let prev_bg = self.cells[idx].as_ref().and_then(|c| c.bg);
        self.zbuf[idx] = z;
        self.cells[idx] = Some(CanvasCell {
            ch: merged.to_string(),
            fg,
            bg: bg.or(prev_bg),
            intensity: 1.0,
        });
    }

    /// Domain-agnostic numeric series plotter supporting 2x4 Braille waveforms
    /// (`braille_area`, `braille_line`, `braille_mirror`, `braille_top`) and Unicode block bars (`blocks`).
    #[allow(clippy::too_many_arguments)]
    pub fn plot_series(
        &mut self,
        x: i32,
        y: i32,
        w: u16,
        h: u16,
        values: &[f64],
        min_opt: Option<f64>,
        max_opt: Option<f64>,
        mode: &str,
        colors: &[Color],
        bg: Option<Color>,
        z: f32,
    ) {
        if w == 0 || h == 0 || values.is_empty() {
            return;
        }
        let mut lo = min_opt.unwrap_or(0.0);
        let mut hi = max_opt.unwrap_or_else(|| {
            values
                .iter()
                .copied()
                .filter(|v| v.is_finite())
                .fold(0.0_f64, f64::max)
        });
        if !lo.is_finite() {
            lo = 0.0;
        }
        if !hi.is_finite() || hi <= lo {
            hi = lo + 1.0;
        }
        let span = (hi - lo).max(1e-9);

        let sample_color = |norm: f32| -> Option<Color> {
            if colors.is_empty() {
                return None;
            }
            if colors.len() == 1 {
                return Some(colors[0]);
            }
            let t = norm.clamp(0.0, 1.0) * (colors.len() - 1) as f32;
            let i0 = (t.floor() as usize).min(colors.len() - 1);
            let i1 = (i0 + 1).min(colors.len() - 1);
            let frac = t - i0 as f32;
            Some(blend_color(colors[i0], colors[i1], frac))
        };

        if mode.eq_ignore_ascii_case("blocks") {
            const BLOCKS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
            let cols = w as usize;
            let rows = h as usize;
            for col in 0..cols {
                let v_idx = if cols == 1 {
                    values.len() - 1
                } else {
                    (col * (values.len() - 1)) / (cols - 1)
                };
                let raw = values[v_idx];
                if !raw.is_finite() {
                    continue;
                }
                let norm = ((raw - lo) / span).clamp(0.0, 1.0);
                let total_eighths = (norm * (rows as f64) * 8.0).round() as usize;
                for row in 0..rows {
                    let from_bottom = rows - 1 - row;
                    let cell_eighths = total_eighths.saturating_sub(from_bottom * 8).min(8);
                    if cell_eighths > 0 {
                        let ch = BLOCKS[cell_eighths - 1];
                        let h_norm = ((from_bottom as f32 + 0.5) / rows as f32).clamp(0.0, 1.0);
                        self.put_z(
                            x + col as i32,
                            y + row as i32,
                            z,
                            ch,
                            sample_color(h_norm),
                            bg,
                            1.0,
                        );
                    }
                }
            }
            return;
        }

        let sub_w = (w as usize) * 2;
        let sub_h = (h as usize) * 4;
        let base_sx = x * 2;
        let base_sy = y * 4;
        let is_mirror = mode.eq_ignore_ascii_case("braille_mirror");
        let is_top = mode.eq_ignore_ascii_case("braille_top");
        let is_line = mode.eq_ignore_ascii_case("braille_line");

        let mut prev_py: Option<i32> = None;
        for sx in 0..sub_w {
            let v_idx = if sub_w <= 1 {
                values.len() - 1
            } else {
                (sx * (values.len() - 1)) / (sub_w - 1)
            };
            let raw = values[v_idx];
            if !raw.is_finite() {
                prev_py = None;
                continue;
            }
            let norm = ((raw - lo) / span).clamp(0.0, 1.0);
            let px = base_sx + sx as i32;

            if is_mirror {
                let mid = (sub_h as f64 - 1.0) * 0.5;
                let half_extent = (norm * (sub_h as f64) * 0.5).round() as i32;
                let mid_i = mid.round() as i32;
                let y_lo = (mid_i - half_extent).max(0);
                let y_hi = (mid_i + half_extent).min(sub_h as i32 - 1);
                for sy in y_lo..=y_hi {
                    let dist =
                        ((sy - mid_i).abs() as f32 / (sub_h as f32 * 0.5).max(1.0)).clamp(0.0, 1.0);
                    self.braille_dot(
                        px,
                        base_sy + sy,
                        sample_color(dist.max(norm as f32 * 0.6)),
                        bg,
                        z,
                    );
                }
            } else if is_top {
                let fill_h = (norm * (sub_h as f64 - 1.0)).round() as i32;
                for sy in 0..=fill_h.min(sub_h as i32 - 1) {
                    let v_norm =
                        (sy as f32 / (sub_h.saturating_sub(1).max(1)) as f32).clamp(0.0, 1.0);
                    self.braille_dot(px, base_sy + sy, sample_color(v_norm), bg, z);
                }
            } else if is_line {
                let py = (sub_h as i32 - 1) - (norm * (sub_h as f64 - 1.0)).round() as i32;
                let col = sample_color(norm as f32);
                if let Some(prev) = prev_py {
                    let (a, b) = if prev <= py { (prev, py) } else { (py, prev) };
                    for sy in a..=b {
                        self.braille_dot(px, base_sy + sy, col, bg, z);
                    }
                } else {
                    self.braille_dot(px, base_sy + py, col, bg, z);
                }
                prev_py = Some(py);
            } else {
                // Default: braille_area (grows upward from bottom)
                let top_sy = (sub_h as i32 - 1) - (norm * (sub_h as f64 - 1.0)).round() as i32;
                for sy in top_sy..(sub_h as i32) {
                    let h_norm = 1.0 - (sy as f32 / (sub_h.saturating_sub(1).max(1)) as f32);
                    self.braille_dot(
                        px,
                        base_sy + sy,
                        sample_color(h_norm.clamp(0.0, 1.0)),
                        bg,
                        z,
                    );
                }
            }
        }
    }

    /// Domain-agnostic segmented horizontal meter / progress bar.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_bar(
        &mut self,
        x: i32,
        y: i32,
        w: u16,
        ratio: f64,
        filled_ch: &str,
        empty_ch: &str,
        colors: &[Color],
        empty_color: Option<Color>,
        bg: Option<Color>,
        z: f32,
    ) {
        if w == 0 {
            return;
        }
        let r = if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let filled = ((w as f64) * r).round() as usize;
        for i in 0..(w as usize) {
            let t = if w <= 1 {
                0.0
            } else {
                i as f32 / (w - 1) as f32
            };
            if i < filled {
                let col = if colors.is_empty() {
                    None
                } else if colors.len() == 1 {
                    Some(colors[0])
                } else {
                    let scaled = t * (colors.len() - 1) as f32;
                    let i0 = (scaled.floor() as usize).min(colors.len() - 1);
                    let i1 = (i0 + 1).min(colors.len() - 1);
                    Some(blend_color(colors[i0], colors[i1], scaled - i0 as f32))
                };
                self.put_z(x + i as i32, y, z, filled_ch, col, bg, 1.0);
            } else {
                self.put_z(x + i as i32, y, z, empty_ch, empty_color, bg, 1.0);
            }
        }
    }

    /// Domain-agnostic local sub-frame box with optional embedded top-left, top-right, and bottom labels.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_box(
        &mut self,
        x: i32,
        y: i32,
        w: u16,
        h: u16,
        style: &str,
        color: Option<Color>,
        bg: Option<Color>,
        title: Option<&str>,
        title_color: Option<Color>,
        right_title: Option<&str>,
        right_title_color: Option<Color>,
        footer: Option<&str>,
        footer_color: Option<Color>,
        z: f32,
    ) {
        if w < 2 || h < 2 {
            return;
        }
        let (tl, tr, bl, br, hz, vt) = match style {
            "single" => ("┌", "┐", "└", "┘", "─", "│"),
            "double" => ("╔", "╗", "╚", "╝", "═", "║"),
            "heavy" => ("┏", "┓", "┗", "┛", "━", "┃"),
            _ => ("╭", "╮", "╰", "╯", "─", "│"),
        };
        if let Some(fill_bg) = bg {
            for ry in (y + 1)..(y + h as i32 - 1) {
                for rx in (x + 1)..(x + w as i32 - 1) {
                    self.put_z(rx, ry, z, " ", None, Some(fill_bg), 1.0);
                }
            }
        }
        let x2 = x + w as i32 - 1;
        let y2 = y + h as i32 - 1;
        self.put_z(x, y, z, tl, color, bg, 1.0);
        self.put_z(x2, y, z, tr, color, bg, 1.0);
        self.put_z(x, y2, z, bl, color, bg, 1.0);
        self.put_z(x2, y2, z, br, color, bg, 1.0);
        for rx in (x + 1)..x2 {
            self.put_z(rx, y, z, hz, color, bg, 1.0);
            self.put_z(rx, y2, z, hz, color, bg, 1.0);
        }
        for ry in (y + 1)..y2 {
            self.put_z(x, ry, z, vt, color, bg, 1.0);
            self.put_z(x2, ry, z, vt, color, bg, 1.0);
        }
        if let Some(t) = title
            && !t.is_empty()
            && w > 4
        {
            let max_w = (w as usize).saturating_sub(4);
            let mut cur_x = x + 2;
            let mut used = 0usize;
            for ch in t.chars() {
                let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                if used + cw > max_w {
                    break;
                }
                self.put_z(
                    cur_x,
                    y,
                    z + 0.001,
                    &ch.to_string(),
                    title_color.or(color),
                    bg,
                    1.0,
                );
                cur_x += cw as i32;
                used += cw;
            }
        }
        if let Some(rt) = right_title
            && !rt.is_empty()
            && w > 4
        {
            let rtw = UnicodeWidthStr::width(rt);
            if rtw + 4 <= w as usize {
                let mut cur_x = x2 - 1 - rtw as i32;
                for ch in rt.chars() {
                    let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                    self.put_z(
                        cur_x,
                        y,
                        z + 0.001,
                        &ch.to_string(),
                        right_title_color.or(color),
                        bg,
                        1.0,
                    );
                    cur_x += cw as i32;
                }
            }
        }
        if let Some(ft) = footer
            && !ft.is_empty()
            && w > 4
        {
            let max_w = (w as usize).saturating_sub(4);
            let mut cur_x = x + 2;
            let mut used = 0usize;
            for ch in ft.chars() {
                let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
                if used + cw > max_w {
                    break;
                }
                self.put_z(
                    cur_x,
                    y2,
                    z + 0.001,
                    &ch.to_string(),
                    footer_color.or(color),
                    bg,
                    1.0,
                );
                cur_x += cw as i32;
                used += cw;
            }
        }
    }

    pub fn clear_regions(&mut self) {
        self.regions.clear();
    }

    /// Registers an interactive clickable region in local Canvas coordinates.
    pub fn register_region(&mut self, region: InteractiveRegion) {
        if region.w == 0 || region.h == 0 || region.id.is_empty() {
            return;
        }
        self.regions.push(region);
    }

    /// Hit-tests local `(x, y)` coordinates against registered regions in reverse draw order
    /// (topmost / last-drawn wins), applying `scroll_offset` for `scrollable` regions.
    pub fn hit_test_region(
        &self,
        local_x: i32,
        local_y: i32,
        scroll_offset: usize,
    ) -> Option<&InteractiveRegion> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        self.regions.iter().rev().find(|r| {
            let ty = if r.scrollable {
                local_y.saturating_add(scroll_offset as i32)
            } else {
                local_y
            };
            local_x >= r.x
                && local_x < r.x.saturating_add(r.w as i32)
                && ty >= r.y
                && ty < r.y.saturating_add(r.h as i32)
        })
    }

    pub fn clear(&mut self, ch: &str, fg: Option<Color>, bg: Option<Color>) {
        self.zbuf.fill(f32::NEG_INFINITY);
        if ch == " " && fg.is_none() && bg.is_none() {
            self.cells.fill(None);
            return;
        }
        let glyph = normalize_cell_glyph(ch);
        let cell = CanvasCell {
            ch: glyph,
            fg,
            bg,
            intensity: 1.0,
        };
        for slot in &mut self.cells {
            *slot = Some(cell.clone());
        }
    }

    /// Writes a cell at local coordinates `(x, y)` with strict automatic clipping to `[0..width, 0..height)`.
    pub fn put(
        &mut self,
        x: i32,
        y: i32,
        ch: &str,
        fg: Option<Color>,
        bg: Option<Color>,
        intensity: f32,
    ) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        if intensity <= 0.0 {
            return;
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        if idx >= self.cells.len() {
            return;
        }
        self.cells[idx] = Some(CanvasCell {
            ch: normalize_cell_glyph(ch),
            fg,
            bg,
            intensity: intensity.clamp(0.0, 2.0),
        });
    }

    /// Z-buffered write: only overwrites the cell if `z >= current_zbuf[x, y]`.
    #[allow(clippy::too_many_arguments)]
    pub fn put_z(
        &mut self,
        x: i32,
        y: i32,
        z: f32,
        ch: &str,
        fg: Option<Color>,
        bg: Option<Color>,
        intensity: f32,
    ) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        if intensity <= 0.0 {
            return;
        }
        let idx = (y as usize) * (self.width as usize) + (x as usize);
        if idx >= self.cells.len() {
            return;
        }
        if z < self.zbuf[idx] {
            return;
        }
        self.zbuf[idx] = z;
        self.cells[idx] = Some(CanvasCell {
            ch: normalize_cell_glyph(ch),
            fg,
            bg,
            intensity: intensity.clamp(0.0, 2.0),
        });
    }

    pub fn text(
        &mut self,
        x: i32,
        y: i32,
        s: &str,
        fg: Option<Color>,
        bg: Option<Color>,
        intensity: f32,
    ) {
        if y < 0 || y >= self.height as i32 || intensity <= 0.0 {
            return;
        }
        let mut col = x;
        for ch in s.chars() {
            if col >= self.width as i32 {
                break;
            }
            let w = ch.width().unwrap_or(1).max(1) as i32;
            if col >= 0 {
                let mut buf = [0u8; 4];
                let glyph = ch.encode_utf8(&mut buf);
                self.put(col, y, glyph, fg, bg, intensity);
            }
            col += w;
        }
    }

    /// Draws multi-line ASCII art anchored at local `(x, y)` with strict clipping.
    pub fn ascii(
        &mut self,
        x: i32,
        y: i32,
        art: &str,
        fg: Option<Color>,
        bg: Option<Color>,
        intensity: f32,
    ) {
        if intensity <= 0.0 {
            return;
        }
        for (row_offset, line) in art.lines().enumerate() {
            let py = y + row_offset as i32;
            if py < 0 {
                continue;
            }
            if py >= self.height as i32 {
                break;
            }
            self.text(x, py, line, fg, bg, intensity);
        }
    }

    pub fn get_cell(&self, x: u16, y: u16) -> Option<&CanvasCell> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.cells
            .get((y as usize) * (self.width as usize) + (x as usize))
            .and_then(|c| c.as_ref())
    }

    /// Blits cells strictly within `area ∩ buf.area()` so this canvas can never touch external cells.
    pub fn blit_to_buffer(&self, buf: &mut Buffer, area: Rect, fallback_fg: Color) {
        let clipped = area.intersection(*buf.area());
        if clipped.width == 0 || clipped.height == 0 {
            return;
        }
        let max_w = self.width.min(clipped.width);
        let max_h = self.height.min(clipped.height);
        for y in 0..max_h {
            for x in 0..max_w {
                let Some(cell) = self.get_cell(x, y) else {
                    continue;
                };
                if let Some(dst) = buf.cell_mut((clipped.x + x, clipped.y + y)) {
                    dst.set_symbol(&cell.ch);
                    let base_fg = cell.fg.unwrap_or(fallback_fg);
                    dst.set_fg(scale_color_intensity(base_fg, cell.intensity));
                    if let Some(bg) = cell.bg {
                        dst.set_bg(bg);
                    }
                }
            }
        }
    }
}

fn normalize_cell_glyph(ch: &str) -> String {
    match ch.chars().next() {
        Some(c) => {
            let mut buf = [0u8; 4];
            c.encode_utf8(&mut buf).to_string()
        }
        None => " ".to_string(),
    }
}

fn detail_for(width: u16, height: u16) -> f64 {
    ((width as f64 * height as f64 / 2400.0).sqrt()).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
fn raster_line(
    buffer: &mut CanvasBuffer,
    mut x0: i32,
    mut y0: i32,
    x1: i32,
    y1: i32,
    ch: &str,
    fg: Option<Color>,
    bg: Option<Color>,
) {
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        buffer.put(x0, y0, ch, fg, bg, 1.0);
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

fn raster_polygon(
    buffer: &mut CanvasBuffer,
    points: &[(f64, f64)],
    fg: Option<Color>,
    bg: Option<Color>,
) {
    if points.len() < 3 || buffer.width == 0 || buffer.height == 0 {
        return;
    }
    let pts: Vec<(f64, f64)> = points
        .iter()
        .map(|(u, v)| {
            (
                u.clamp(0.0, 1.0) * (buffer.width - 1) as f64,
                v.clamp(0.0, 1.0) * (buffer.height - 1) as f64,
            )
        })
        .collect();
    let min_y = pts
        .iter()
        .map(|p| p.1.floor() as i32)
        .min()
        .unwrap_or(0)
        .max(0);
    let max_y = pts
        .iter()
        .map(|p| p.1.ceil() as i32)
        .max()
        .unwrap_or(0)
        .min(buffer.height as i32 - 1);
    for y in min_y..=max_y {
        let mut xs = Vec::new();
        for i in 0..pts.len() {
            let (x1, y1) = pts[i];
            let (x2, y2) = pts[(i + 1) % pts.len()];
            if (y1 <= y as f64 && y2 > y as f64) || (y2 <= y as f64 && y1 > y as f64) {
                xs.push(x1 + (y as f64 - y1) * (x2 - x1) / (y2 - y1));
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks_exact(2) {
            for x in pair[0].ceil() as i32..=pair[1].floor() as i32 {
                buffer.put(x, y, "█", fg, bg, 1.0);
            }
        }
    }
}

/// Isolated Lua UserData handle bound explicitly to ONE unit's `CanvasBuffer`.
/// Exposes only local dimensions, unit identity (`name`, `description`), and local clipped drawing.
#[derive(Clone)]
pub struct LuaCanvasHandle {
    buffer: Arc<Mutex<CanvasBuffer>>,
    theme: Theme,
}

impl LuaCanvasHandle {
    pub fn new(buffer: Arc<Mutex<CanvasBuffer>>, theme: Theme) -> Self {
        Self { buffer, theme }
    }
}

impl UserData for LuaCanvasHandle {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("name", |_, this| {
            Ok(this.buffer.lock().unwrap().owner_name.clone())
        });
        fields.add_field_method_get("description", |_, this| {
            Ok(this.buffer.lock().unwrap().owner_description.clone())
        });
        fields.add_field_method_get("width", |_, this| Ok(this.buffer.lock().unwrap().width));
        fields.add_field_method_get("height", |_, this| Ok(this.buffer.lock().unwrap().height));
        fields.add_field_method_get("aspect", |_, this| {
            let b = this.buffer.lock().unwrap();
            Ok(if b.height == 0 {
                1.0
            } else {
                b.width as f64 * b.cell_aspect / b.height as f64
            })
        });
        fields.add_field_method_get("cell_aspect", |_, this| {
            Ok(this.buffer.lock().unwrap().cell_aspect)
        });
        fields.add_field_method_get("detail", |_, this| {
            let b = this.buffer.lock().unwrap();
            Ok(detail_for(b.width, b.height))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("set_cell_aspect", |_, this, aspect: f64| {
            if aspect.is_finite() && (0.2..=1.0).contains(&aspect) {
                this.buffer.lock().unwrap().cell_aspect = aspect;
            }
            Ok(())
        });
        methods.add_method("uv", |_, this, (u, v): (f64, f64)| {
            let b = this.buffer.lock().unwrap();
            Ok((
                u.clamp(0.0, 1.0) * b.width.saturating_sub(1) as f64,
                v.clamp(0.0, 1.0) * b.height.saturating_sub(1) as f64,
            ))
        });
        methods.add_method("line_uv", |_, this, (u1, v1, u2, v2, fg, bg): (f64, f64, f64, f64, Option<Value>, Option<Value>)| {
            let fg = fg.as_ref().and_then(|v| parse_lua_color(v, true)).or(Some(this.theme.text));
            let bg = bg.as_ref().and_then(|v| parse_lua_color(v, false));
            let mut b = this.buffer.lock().unwrap();
            let x1 = (u1.clamp(0.0,1.0) * b.width.saturating_sub(1) as f64).round() as i32;
            let y1 = (v1.clamp(0.0,1.0) * b.height.saturating_sub(1) as f64).round() as i32;
            let x2 = (u2.clamp(0.0,1.0) * b.width.saturating_sub(1) as f64).round() as i32;
            let y2 = (v2.clamp(0.0,1.0) * b.height.saturating_sub(1) as f64).round() as i32;
            raster_line(&mut b, x1, y1, x2, y2, "•", fg, bg);
            Ok(())
        });
        methods.add_method(
            "rect_uv",
            |_,
             this,
             (u, v, w, h, fg, bg, fill): (
                f64,
                f64,
                f64,
                f64,
                Option<Value>,
                Option<Value>,
                Option<bool>,
            )| {
                let fg = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg = bg.as_ref().and_then(|v| parse_lua_color(v, false));
                let mut b = this.buffer.lock().unwrap();
                let x0 = (u.clamp(0.0, 1.0) * b.width as f64).floor() as i32;
                let y0 = (v.clamp(0.0, 1.0) * b.height as f64).floor() as i32;
                let x1 = ((u + w).clamp(0.0, 1.0) * b.width as f64).ceil() as i32 - 1;
                let y1 = ((v + h).clamp(0.0, 1.0) * b.height as f64).ceil() as i32 - 1;
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        if fill.unwrap_or(false) || x == x0 || x == x1 || y == y0 || y == y1 {
                            b.put(
                                x,
                                y,
                                if fill.unwrap_or(false) { "█" } else { "#" },
                                fg,
                                bg,
                                1.0,
                            );
                        }
                    }
                }
                Ok(())
            },
        );
        methods.add_method(
            "circle_uv",
            |_, this, (u, v, r, fg, bg): (f64, f64, f64, Option<Value>, Option<Value>)| {
                let fg = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg = bg.as_ref().and_then(|v| parse_lua_color(v, false));
                let mut b = this.buffer.lock().unwrap();
                if b.width == 0 || b.height == 0 {
                    return Ok(());
                }
                let aspect = b.width as f64 * b.cell_aspect / b.height as f64;
                let ru = if aspect > 0.0 { r / aspect } else { r };
                let steps = ((r.max(0.0) * b.height as f64 * std::f64::consts::TAU).ceil()
                    as usize)
                    .clamp(12, 2048);
                for i in 0..steps {
                    let a = i as f64 / steps as f64 * std::f64::consts::TAU;
                    let x = ((u + ru * a.cos()) * b.width as f64).round() as i32;
                    let y = ((v + r * a.sin()) * b.height as f64).round() as i32;
                    b.put(x, y, "●", fg, bg, 1.0);
                }
                Ok(())
            },
        );
        methods.add_method("poly_uv", |_, this, (points, fg, bg, fill): (Table, Option<Value>, Option<Value>, Option<bool>)| {
            let pts: Vec<(f64,f64)> = points.sequence_values::<Table>().filter_map(Result::ok).filter_map(|p| Some((p.get(1).ok()?,p.get(2).ok()?))).collect();
            let fg=fg.as_ref().and_then(|v|parse_lua_color(v,true)).or(Some(this.theme.text)); let bg=bg.as_ref().and_then(|v|parse_lua_color(v,false)); let mut b=this.buffer.lock().unwrap();
            let (bw,bh)=(b.width,b.height);
            if fill.unwrap_or(false) { raster_polygon(&mut b,&pts,fg,bg); }
            if pts.len()>=2 { for i in 0..pts.len() {let (u1,v1)=pts[i]; let (u2,v2)=pts[(i+1)%pts.len()]; raster_line(&mut b,(u1.clamp(0.0,1.0)*bw.saturating_sub(1) as f64).round() as i32,(v1.clamp(0.0,1.0)*bh.saturating_sub(1) as f64).round() as i32,(u2.clamp(0.0,1.0)*bw.saturating_sub(1) as f64).round() as i32,(v2.clamp(0.0,1.0)*bh.saturating_sub(1) as f64).round() as i32,"#",fg,bg);} }
            Ok(())
        });
        methods.add_method(
            "tri_uv",
            |_, this, (points, fg, bg, fill): (Table, Option<Value>, Option<Value>, Option<bool>)| {
                let pts: Vec<(f64, f64)> = points
                    .sequence_values::<Table>()
                    .filter_map(Result::ok)
                    .filter_map(|p| Some((p.get(1).ok()?, p.get(2).ok()?)))
                    .collect();
                if pts.len() == 3 {
                    let fg = fg
                        .as_ref()
                        .and_then(|v| parse_lua_color(v, true))
                        .or(Some(this.theme.text));
                    let bg = bg.as_ref().and_then(|v| parse_lua_color(v, false));
                    let mut b = this.buffer.lock().unwrap();
                    let (bw, bh) = (b.width, b.height);
                    if fill.unwrap_or(false) { raster_polygon(&mut b,&pts,fg,bg); }
                    for i in 0..3 {
                        let (u1, v1) = pts[i];
                        let (u2, v2) = pts[(i + 1) % 3];
                        raster_line(
                            &mut b,
                            (u1.clamp(0.0,1.0) * bw.saturating_sub(1) as f64).round() as i32,
                            (v1.clamp(0.0,1.0) * bh.saturating_sub(1) as f64).round() as i32,
                            (u2.clamp(0.0,1.0) * bw.saturating_sub(1) as f64).round() as i32,
                            (v2.clamp(0.0,1.0) * bh.saturating_sub(1) as f64).round() as i32,
                            "#",
                            fg,
                            bg,
                        );
                    }
                }
                Ok(())
            },
        );
        methods.add_method(
            "dot_uv",
            |_, this, (u, v, fg): (f64, f64, Option<Value>)| {
                let mut b = this.buffer.lock().unwrap();
                if b.width == 0 || b.height == 0 {
                    return Ok(());
                }
                let sx = (u.clamp(0.0, 1.0) * b.width as f64 * 2.0).floor() as i32;
                let sy = (v.clamp(0.0, 1.0) * b.height as f64 * 4.0).floor() as i32;
                let x = (sx / 2).min(b.width as i32 - 1);
                let y = (sy / 4).min(b.height as i32 - 1);
                let bit = match (sx % 2, sy % 4) {
                    (0, 0) => 0,
                    (0, 1) => 1,
                    (0, 2) => 2,
                    (0, 3) => 6,
                    (1, 0) => 3,
                    (1, 1) => 4,
                    (1, 2) => 5,
                    _ => 7,
                };
                let idx = y as usize * b.width as usize + x as usize;
                let old = b.cells[idx]
                    .as_ref()
                    .map(|c| c.ch.chars().next().unwrap_or('\u{2800}') as u32)
                    .unwrap_or(0x2800);
                let glyph = char::from_u32(0x2800 | ((old.saturating_sub(0x2800)) | (1 << bit)))
                    .unwrap_or('⣿')
                    .to_string();
                let col = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                b.put(x, y, &glyph, col, None, 1.0);
                Ok(())
            },
        );
        methods.add_method(
            "shade",
            |_, this, (x, y, luminance, fg, bg): (i32, i32, f64, Option<Value>, Option<Value>)| {
                const RAMP: &str =
                    " .'`^\",:;Il!i><~+_-?][}{1)(|\\/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$";
                const SMALL: &str = " .:-=+*#%@";
                let b = this.buffer.lock().unwrap();
                let ramp = if detail_for(b.width, b.height) < 0.35 {
                    SMALL
                } else {
                    RAMP
                };
                drop(b);
                let idx = (luminance.clamp(0.0, 1.0) * (ramp.chars().count() - 1) as f64).round()
                    as usize;
                let ch = ramp.chars().nth(idx).unwrap_or(' ');
                let col = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                this.buffer.lock().unwrap().put(
                    x,
                    y,
                    &ch.to_string(),
                    col,
                    bg.as_ref().and_then(|v| parse_lua_color(v, false)),
                    1.0,
                );
                Ok(())
            },
        );
        methods.add_method(
            "sample",
            |_, this, (func, time): (Function, Option<f64>)| {
                let (w, h) = {
                    let b = this.buffer.lock().unwrap();
                    (b.width, b.height)
                };
                let mut masks = vec![0u8; w as usize * h as usize];
                let mut glyphs = vec![None::<String>; masks.len()];
                let bits = [[0u8, 1, 2, 6], [3, 4, 5, 7]];
                for y in 0..h {
                    for x in 0..w {
                        for (sx, col) in bits.iter().enumerate() {
                            for (sy, &bit) in col.iter().enumerate() {
                                let u = (x as f64 + (sx as f64 + 0.5) / 2.0) / w.max(1) as f64;
                                let v = (y as f64 + (sy as f64 + 0.5) / 4.0) / h.max(1) as f64;
                                let value = func.call::<Value>((u, v, time.unwrap_or(0.0)));
                                match value {
                                    Ok(Value::Boolean(true)) => {
                                        masks[y as usize * w as usize + x as usize] |= 1 << bit
                                    }
                                    Ok(Value::Integer(n)) if n > 0 => {
                                        masks[y as usize * w as usize + x as usize] |= 1 << bit
                                    }
                                    Ok(Value::Number(n)) if n >= 0.5 => {
                                        masks[y as usize * w as usize + x as usize] |= 1 << bit
                                    }
                                    Ok(Value::String(s)) => {
                                        glyphs[y as usize * w as usize + x as usize] =
                                            Some(s.to_string_lossy().to_string())
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                let mut b = this.buffer.lock().unwrap();
                for y in 0..h {
                    for x in 0..w {
                        let i = y as usize * w as usize + x as usize;
                        if let Some(glyph) = glyphs[i].as_deref() {
                            b.put(x as i32, y as i32, glyph, Some(this.theme.text), None, 1.0);
                        } else if masks[i] != 0 {
                            let ch = char::from_u32(0x2800 + masks[i] as u32)
                                .unwrap_or('⣿')
                                .to_string();
                            b.put(x as i32, y as i32, &ch, Some(this.theme.text), None, 1.0);
                        }
                    }
                }
                Ok(())
            },
        );
        methods.add_method(
            "clear",
            |_, this, (ch, fg, bg): (Option<String>, Option<Value>, Option<Value>)| {
                let glyph = ch.as_deref().unwrap_or(" ");
                let fg_col = fg.as_ref().and_then(|v| parse_lua_color(v, true));
                let bg_col = bg.as_ref().and_then(|v| parse_lua_color(v, false));
                this.buffer.lock().unwrap().clear(glyph, fg_col, bg_col);
                Ok(())
            },
        );

        methods.add_method(
            "put",
            |_,
             this,
             (x, y, ch, fg, bg, intensity): (
                f64,
                f64,
                String,
                Option<Value>,
                Option<Value>,
                Option<f32>,
            )| {
                let fg_col = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg_col = bg.as_ref().and_then(|v| parse_lua_color(v, true));
                let intens = intensity.unwrap_or(1.0);
                this.buffer.lock().unwrap().put(
                    x.floor() as i32,
                    y.floor() as i32,
                    &ch,
                    fg_col,
                    bg_col,
                    intens,
                );
                Ok(())
            },
        );

        methods.add_method(
            "put_z",
            |_,
             this,
             (x, y, z, ch, fg, bg, intensity): (
                f64,
                f64,
                f64,
                String,
                Option<Value>,
                Option<Value>,
                Option<f32>,
            )| {
                let fg_col = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg_col = bg.as_ref().and_then(|v| parse_lua_color(v, true));
                let intens = intensity.unwrap_or(1.0);
                this.buffer.lock().unwrap().put_z(
                    x.floor() as i32,
                    y.floor() as i32,
                    z as f32,
                    &ch,
                    fg_col,
                    bg_col,
                    intens,
                );
                Ok(())
            },
        );

        methods.add_method(
            "text",
            |_,
             this,
             (x, y, text, fg, bg, intensity): (
                f64,
                f64,
                String,
                Option<Value>,
                Option<Value>,
                Option<f32>,
            )| {
                let fg_col = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg_col = bg.as_ref().and_then(|v| parse_lua_color(v, true));
                let intens = intensity.unwrap_or(1.0);
                this.buffer.lock().unwrap().text(
                    x.floor() as i32,
                    y.floor() as i32,
                    &text,
                    fg_col,
                    bg_col,
                    intens,
                );
                Ok(())
            },
        );

        methods.add_method(
            "ascii",
            |_,
             this,
             (x, y, art, fg, bg, intensity): (
                f64,
                f64,
                Value,
                Option<Value>,
                Option<Value>,
                Option<f32>,
            )| {
                let fg_col = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg_col = bg.as_ref().and_then(|v| parse_lua_color(v, true));
                let intens = intensity.unwrap_or(1.0);
                let text = match art {
                    Value::String(s) => s.to_str().map(|x| x.to_string()).unwrap_or_default(),
                    Value::Table(tbl) => tbl
                        .sequence_values::<String>()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => String::new(),
                };
                this.buffer.lock().unwrap().ascii(
                    x.floor() as i32,
                    y.floor() as i32,
                    &text,
                    fg_col,
                    bg_col,
                    intens,
                );
                Ok(())
            },
        );

        methods.add_method(
            "cell",
            |_, this, (x, y, ch, fg, bg): (f64, f64, String, Option<Value>, Option<Value>)| {
                let fg_col = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg_col = bg.as_ref().and_then(|v| parse_lua_color(v, true));
                this.buffer.lock().unwrap().put(
                    x.floor() as i32,
                    y.floor() as i32,
                    &ch,
                    fg_col,
                    bg_col,
                    1.0,
                );
                Ok(())
            },
        );

        methods.add_method(
            "fill",
            |_,
             this,
             (x, y, w, h, ch, fg, bg): (
                i32,
                i32,
                i32,
                i32,
                String,
                Option<Value>,
                Option<Value>,
            )| {
                let fg_col = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg_col = bg.as_ref().and_then(|v| parse_lua_color(v, true));
                let mut buf = this.buffer.lock().unwrap();
                for dy in 0..h.max(0) {
                    for dx in 0..w.max(0) {
                        buf.put(x + dx, y + dy, &ch, fg_col, bg_col, 1.0);
                    }
                }
                Ok(())
            },
        );

        methods.add_method("blend", |_, _, (c1, c2, t): (Value, Value, f32)| {
            let a = parse_lua_color(&c1, false).unwrap_or(Color::White);
            let b = parse_lua_color(&c2, false).unwrap_or(Color::White);
            let out = blend_color(a, b, t.clamp(0.0, 1.0));
            Ok(color_to_hex(out))
        });

        methods.add_method("clamp", |_, _, (v, lo, hi): (f64, f64, f64)| {
            Ok(v.clamp(lo.min(hi), lo.max(hi)))
        });
        methods.add_method("lerp", |_, _, (a, b, t): (f64, f64, f64)| {
            Ok(a + (b - a) * t)
        });
        methods.add_method("hsv_to_rgb", |lua, _, (h, s, v): (f64, f64, f64)| {
            let (r, g, b) = hsv_to_rgb_u8(h, s, v);
            rgb_table(lua, r, g, b)
        });
        methods.add_method("rgb_scale", |lua, _, (col, factor): (Value, f32)| {
            let base = parse_lua_color(&col, false).unwrap_or(Color::White);
            let scaled = scale_color_intensity(base, factor);
            let (r, g, b) = color_to_rgb_u8(scaled);
            rgb_table(lua, r, g, b)
        });
        methods.add_method(
            "noise",
            |_, _, (x, y, z): (f64, Option<f64>, Option<f64>)| {
                Ok(value_noise_3d(x, y.unwrap_or(0.0), z.unwrap_or(0.0)))
            },
        );
        methods.add_method("set_light", |_, this, opts: Table| {
            let mut buf = this.buffer.lock().unwrap();
            let mut l = buf.light;
            if let Ok(dir) = opts
                .get::<Table>("dir")
                .or_else(|_| opts.get::<Table>("direction"))
            {
                let dx = dir
                    .get::<f32>("x")
                    .or_else(|_| dir.get::<f32>(1))
                    .unwrap_or(l.dir_x);
                let dy = dir
                    .get::<f32>("y")
                    .or_else(|_| dir.get::<f32>(2))
                    .unwrap_or(l.dir_y);
                let dz = dir
                    .get::<f32>("z")
                    .or_else(|_| dir.get::<f32>(3))
                    .unwrap_or(l.dir_z);
                l = LightModel::new(
                    dx,
                    dy,
                    dz,
                    l.ambient,
                    l.intensity,
                    l.color,
                    l.indirect_color,
                );
            }
            if let Ok(amb) = opts.get::<f32>("ambient") {
                l.ambient = amb.clamp(0.0, 1.0);
            }
            if let Ok(int) = opts.get::<f32>("intensity") {
                l.intensity = int.clamp(0.0, 3.0);
            }
            if let Ok(val) = opts.get::<Value>("color")
                && let Some(c) = parse_lua_color(&val, false)
            {
                l.color = SurfaceRgb::from_color(c);
            }
            if let Ok(val) = opts.get::<Value>("indirect")
                && let Some(c) = parse_lua_color(&val, false)
            {
                l.indirect_color = SurfaceRgb::from_color(c);
            }
            buf.light = l;
            Ok(())
        });
        methods.add_method("set_field", |_, this, opts: Table| {
            let mut buf = this.buffer.lock().unwrap();
            let mut f = buf.field;
            if let Ok(sp) = opts.get::<f32>("speed") {
                f.speed = sp.clamp(0.0, 10.0);
            }
            if let Ok(amp) = opts
                .get::<f32>("amplitude")
                .or_else(|_| opts.get::<f32>("strength"))
            {
                f.amplitude = amp.clamp(0.0, 0.25);
            }
            if let Ok(freq) = opts.get::<f32>("frequency") {
                f.frequency = freq.clamp(0.1, 30.0);
            }
            if let Ok(turb) = opts.get::<f32>("turbulence") {
                f.turbulence = turb.clamp(0.0, 3.0);
            }
            if let Ok(bx) = opts.get::<f32>("bias_x") {
                f.bias_x = bx.clamp(-3.0, 3.0);
            }
            if let Ok(by) = opts.get::<f32>("bias_y") {
                f.bias_y = by.clamp(-3.0, 3.0);
            }
            buf.field = f;
            Ok(())
        });
        methods.add_method("sample_field", |_, this, (u, v, t): (f32, f32, f32)| {
            let buf = this.buffer.lock().unwrap();
            Ok(buf.field.sample(u, v, t))
        });
        methods.add_method("gradient_fill", |_, this, opts: Table| {
            let mut stops = Vec::new();
            if let Ok(tbl) = opts.get::<Table>("stops") {
                for entry in tbl.sequence_values::<Table>().flatten() {
                    let t = entry
                        .get::<f32>("t")
                        .or_else(|_| entry.get::<f32>(1))
                        .unwrap_or(0.0);
                    let col_val = entry
                        .get::<Value>("color")
                        .or_else(|_| entry.get::<Value>(2))
                        .ok();
                    if let Some(c) = col_val.and_then(|v| parse_lua_color(&v, false)) {
                        stops.push(GradientStop {
                            t,
                            color: SurfaceRgb::from_color(c),
                        });
                    }
                }
            }
            let axis = opts
                .get::<String>("axis")
                .unwrap_or_else(|_| "vertical".into());
            let spec = GradientFillSpec {
                stops,
                horizontal: axis.eq_ignore_ascii_case("horizontal"),
                phase_offset: opts.get::<f32>("phase").unwrap_or(0.0),
                z: opts.get::<f32>("z").unwrap_or(0.0),
                cache_tag: opts.get::<u64>("cache_tag").unwrap_or(1),
            };
            let mut buf = this.buffer.lock().unwrap();
            render_gradient_fill(&mut buf, &spec);
            Ok(())
        });
        methods.add_method("radial_field", |_, this, opts: Table| {
            let ramp_str = opts
                .get::<String>("ramp")
                .unwrap_or_else(|_| " .:-=+*#".into());
            let spec = RadialFieldSpec {
                u: opts.get::<f32>("u").unwrap_or(0.5),
                v: opts.get::<f32>("v").unwrap_or(0.5),
                radius: opts.get::<f32>("radius").unwrap_or(0.05),
                halo_radius: opts.get::<f32>("halo_radius").unwrap_or(0.20),
                aspect: opts.get::<f32>("aspect").unwrap_or(1.9),
                inner_color: opts
                    .get::<Value>("inner_color")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(255.0, 255.0, 255.0)),
                outer_color: opts
                    .get::<Value>("outer_color")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(200.0, 200.0, 210.0)),
                halo_color: opts
                    .get::<Value>("halo_color")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(220.0, 200.0, 210.0)),
                halo_strength: opts.get::<f32>("halo_strength").unwrap_or(0.32),
                noise_scale: opts.get::<f32>("noise_scale").unwrap_or(40.0),
                z: opts.get::<f32>("z").unwrap_or(0.05),
                ramp: ramp_str.chars().collect(),
            };
            let mut buf = this.buffer.lock().unwrap();
            render_radial_field(&mut buf, &spec);
            Ok(())
        });
        methods.add_method("scatter_points", |_, this, opts: Table| {
            let mut glyphs = Vec::new();
            if let Ok(tbl) = opts.get::<Table>("glyphs") {
                for s in tbl.sequence_values::<String>().flatten() {
                    if let Some(ch) = s.chars().next() {
                        glyphs.push(ch);
                    }
                }
            }
            if glyphs.is_empty() {
                glyphs = vec![',', '.', '+', '*'];
            }
            let spec = ScatterPointsSpec {
                time: opts.get::<f32>("time").unwrap_or(0.0),
                count: opts.get::<usize>("count").unwrap_or(40).min(500),
                seed: opts.get::<u32>("seed").unwrap_or(7),
                u_min: opts.get::<f32>("u_min").unwrap_or(0.0),
                u_max: opts.get::<f32>("u_max").unwrap_or(1.0),
                v_min: opts.get::<f32>("v_min").unwrap_or(0.0),
                v_max: opts.get::<f32>("v_max").unwrap_or(1.0),
                pulse_speed: opts.get::<f32>("pulse_speed").unwrap_or(1.8),
                threshold: opts.get::<f32>("threshold").unwrap_or(0.42),
                z: opts.get::<f32>("z").unwrap_or(0.06),
                color: opts
                    .get::<Value>("color")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(250.0, 240.0, 248.0)),
                glyphs,
            };
            let mut buf = this.buffer.lock().unwrap();
            render_scatter_points(&mut buf, &spec);
            Ok(())
        });
        methods.add_method("heightfield", |_, this, opts: Table| {
            let mut peaks = Vec::new();
            if let Ok(tbl) = opts.get::<Table>("peaks") {
                for pk in tbl.sequence_values::<Table>().flatten() {
                    peaks.push(HeightfieldPeak {
                        u: pk.get::<f32>("u").unwrap_or(0.5),
                        height: pk.get::<f32>("height").unwrap_or(0.2),
                        width: pk.get::<f32>("width").unwrap_or(5.0),
                        indent: pk.get::<f32>("indent").unwrap_or(0.0),
                    });
                }
            }
            let mut harmonics = Vec::new();
            if let Ok(tbl) = opts.get::<Table>("harmonics") {
                for hm in tbl.sequence_values::<Table>().flatten() {
                    harmonics.push(HeightfieldHarmonic {
                        amp: hm.get::<f32>("amp").unwrap_or(0.03),
                        freq: hm.get::<f32>("freq").unwrap_or(6.0),
                        phase: hm.get::<f32>("phase").unwrap_or(0.0),
                    });
                }
            }
            let accent_band = opts.get::<Table>("accent_band").ok().map(|b| {
                let gstr = b.get::<String>("glyphs").unwrap_or_else(|_| ".:*".into());
                HeightfieldBand {
                    max_v: b.get::<f32>("max_v").unwrap_or(0.55),
                    u_center: b.get::<f32>("u_center").unwrap_or(0.5),
                    u_half_width: b.get::<f32>("u_half_width").unwrap_or(0.14),
                    color: b
                        .get::<Value>("color")
                        .ok()
                        .and_then(|v| parse_lua_color(&v, false))
                        .map(SurfaceRgb::from_color)
                        .unwrap_or(SurfaceRgb::new(235.0, 230.0, 240.0)),
                    glyphs: gstr.chars().collect(),
                }
            });
            let ramp_str = opts
                .get::<String>("ramp")
                .unwrap_or_else(|_| ".:;-~=+".into());
            let edge_str = opts
                .get::<String>("edge_glyphs")
                .unwrap_or_else(|_| "/\\_".into());
            let ec: Vec<char> = edge_str.chars().collect();
            let edge_glyphs = [
                ec.first().copied().unwrap_or('/'),
                ec.get(1).copied().unwrap_or('\\'),
                ec.get(2).copied().unwrap_or('_'),
            ];
            let speck_color = opts
                .get::<Value>("speck_color")
                .ok()
                .and_then(|v| parse_lua_color(&v, false))
                .map(SurfaceRgb::from_color);
            let spec = HeightfieldSpec {
                seed: opts.get::<u32>("seed").unwrap_or(1),
                base_y: opts.get::<f32>("base_y").unwrap_or(0.75),
                peaks,
                harmonics,
                accent_band,
                z: opts.get::<f32>("z").unwrap_or(0.4),
                color: opts
                    .get::<Value>("color")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(40.0, 30.0, 62.0)),
                edge_color: opts
                    .get::<Value>("edge_color")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(92.0, 64.0, 118.0)),
                density: opts.get::<f32>("density").unwrap_or(0.75),
                ramp: ramp_str.chars().collect(),
                edge_glyphs,
                speck_color,
                speck_u_min: opts.get::<f32>("speck_u_min").unwrap_or(0.0),
            };
            let mut buf = this.buffer.lock().unwrap();
            render_heightfield(&mut buf, &spec);
            Ok(())
        });
        methods.add_method("tapered_segment", |_, this, opts: Table| {
            let mut buf = this.buffer.lock().unwrap();
            let ramp_str = opts
                .get::<String>("ramp")
                .unwrap_or_else(|_| "M%#H=;:|".into());
            let spec = TaperedSegmentSpec {
                u0: opts.get::<f32>("u0").unwrap_or(0.5),
                v0: opts.get::<f32>("v0").unwrap_or(0.9),
                u1: opts.get::<f32>("u1").unwrap_or(0.5),
                v1: opts.get::<f32>("v1").unwrap_or(0.5),
                r0: opts.get::<f32>("r0").unwrap_or(0.02),
                r1: opts.get::<f32>("r1").unwrap_or(0.01),
                z: opts.get::<f32>("z").unwrap_or(2.0),
                color_dark: opts
                    .get::<Value>("color_dark")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(34.0, 20.0, 28.0)),
                color_mid: opts
                    .get::<Value>("color_mid")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(78.0, 46.0, 58.0)),
                color_lit: opts
                    .get::<Value>("color_lit")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(138.0, 92.0, 108.0)),
                bg_blend: opts.get::<f32>("bg_blend").unwrap_or(0.86),
                noise_scale: opts.get::<f32>("noise_scale").unwrap_or(0.42),
                ramp: ramp_str.chars().collect(),
                light: buf.light,
            };
            render_tapered_segment(&mut buf, &spec);
            Ok(())
        });
        methods.add_method("shaded_ellipsoid", |_, this, opts: Table| {
            let mut buf = this.buffer.lock().unwrap();
            let mut palette = [
                SurfaceRgb::new(66.0, 28.0, 68.0),
                SurfaceRgb::new(172.0, 74.0, 124.0),
                SurfaceRgb::new(236.0, 140.0, 182.0),
                SurfaceRgb::new(255.0, 230.0, 242.0),
            ];
            if let Ok(tbl) = opts.get::<Table>("palette") {
                for (i, val) in tbl.sequence_values::<Value>().flatten().take(4).enumerate() {
                    if let Some(c) = parse_lua_color(&val, false) {
                        palette[i] = SurfaceRgb::from_color(c);
                    }
                }
            }
            let ramp_str = opts
                .get::<String>("ramp")
                .unwrap_or_else(|_| ".,:;-~=+*#%@".into());
            let spec = ShadedEllipsoidSpec {
                u: opts.get::<f32>("u").unwrap_or(0.5),
                v: opts.get::<f32>("v").unwrap_or(0.5),
                rx: opts.get::<f32>("rx").unwrap_or(0.12),
                ry: opts.get::<f32>("ry").unwrap_or(0.08),
                z: opts.get::<f32>("z").unwrap_or(2.5),
                occlusion: opts.get::<f32>("occlusion").unwrap_or(0.8),
                density: opts.get::<f32>("density").unwrap_or(0.9),
                noise_seed: opts.get::<f32>("noise_seed").unwrap_or(1.0),
                noise_phase: opts.get::<f32>("noise_phase").unwrap_or(0.0),
                palette,
                ramp: ramp_str.chars().collect(),
                bg_blend: opts.get::<f32>("bg_blend").unwrap_or(0.30),
                light: buf.light,
            };
            render_shaded_ellipsoid(&mut buf, &spec);
            Ok(())
        });
        methods.add_method("wave_band", |_, this, opts: Table| {
            let mut buf = this.buffer.lock().unwrap();
            let spec = WaveBandSpec {
                time: opts.get::<f32>("time").unwrap_or(0.0),
                u_min: opts.get::<f32>("u_min").unwrap_or(0.22),
                u_max: opts.get::<f32>("u_max").unwrap_or(0.64),
                top_v: opts.get::<f32>("top_v").unwrap_or(0.75),
                bottom_v: opts.get::<f32>("bottom_v").unwrap_or(0.86),
                z: opts.get::<f32>("z").unwrap_or(0.78),
                wave_speed: opts.get::<f32>("wave_speed").unwrap_or(1.0),
                color_dark: opts
                    .get::<Value>("color_dark")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(20.0, 28.0, 58.0)),
                color_mid: opts
                    .get::<Value>("color_mid")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(42.0, 62.0, 104.0)),
                highlight: opts
                    .get::<Value>("highlight")
                    .ok()
                    .and_then(|v| parse_lua_color(&v, false))
                    .map(SurfaceRgb::from_color)
                    .unwrap_or(SurfaceRgb::new(244.0, 198.0, 220.0)),
                highlight_u: opts.get::<f32>("highlight_u").unwrap_or(0.35),
            };
            render_wave_band(&mut buf, &spec);
            Ok(())
        });
        methods.add_method(
            "braille_dot",
            |_, this, (sx, sy, fg, bg, z): (i32, i32, Option<Value>, Option<Value>, Option<f32>)| {
                let fg_c = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg_c = bg.as_ref().and_then(|v| parse_lua_color(v, false));
                this.buffer
                    .lock()
                    .unwrap()
                    .braille_dot(sx, sy, fg_c, bg_c, z.unwrap_or(0.0));
                Ok(())
            },
        );

        methods.add_method("plot", |_, this, opts: Table| {
            crate::lua::api::validate_allowed_keys(
                "canvas:plot()",
                &opts,
                &[
                    "x", "y", "w", "h", "values", "min", "max", "mode", "color", "gradient", "bg",
                    "z",
                ],
            )?;
            let x: i32 = opts.get::<Option<i32>>("x")?.unwrap_or(0);
            let y: i32 = opts.get::<Option<i32>>("y")?.unwrap_or(0);
            let w: u16 = opts.get::<Option<u16>>("w")?.unwrap_or(0);
            let h: u16 = opts.get::<Option<u16>>("h")?.unwrap_or(1);
            let min_opt = opts.get::<Option<f64>>("min")?;
            let max_opt = opts.get::<Option<f64>>("max")?;
            let mode: String = opts
                .get::<Option<String>>("mode")?
                .unwrap_or_else(|| "braille_area".into());
            let z: f32 = opts.get::<Option<f32>>("z")?.unwrap_or(0.0);
            let bg_c = opts
                .get::<Option<Value>>("bg")?
                .as_ref()
                .and_then(|v| parse_lua_color(v, false));

            let mut values = Vec::new();
            if let Ok(vtbl) = opts.get::<Table>("values") {
                for v in vtbl.sequence_values::<Value>() {
                    match v? {
                        Value::Number(n) => values.push(n),
                        Value::Integer(i) => values.push(i as f64),
                        _ => values.push(f64::NAN),
                    }
                }
            }

            let mut colors = Vec::new();
            if let Ok(gtbl) = opts.get::<Table>("gradient") {
                for cv in gtbl.sequence_values::<Value>() {
                    if let Some(c) = parse_lua_color(&cv?, true) {
                        colors.push(c);
                    }
                }
            }
            if colors.is_empty() {
                let single = opts
                    .get::<Option<Value>>("color")?
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .unwrap_or(this.theme.primary);
                colors.push(single);
            }

            this.buffer.lock().unwrap().plot_series(
                x, y, w, h, &values, min_opt, max_opt, &mode, &colors, bg_c, z,
            );
            Ok(())
        });

        methods.add_method("bar", |_, this, opts: Table| {
            crate::lua::api::validate_allowed_keys(
                "canvas:bar()",
                &opts,
                &[
                    "x",
                    "y",
                    "w",
                    "ratio",
                    "filled_char",
                    "empty_char",
                    "color",
                    "gradient",
                    "empty_color",
                    "bg",
                    "z",
                ],
            )?;
            let x: i32 = opts.get::<Option<i32>>("x")?.unwrap_or(0);
            let y: i32 = opts.get::<Option<i32>>("y")?.unwrap_or(0);
            let w: u16 = opts.get::<Option<u16>>("w")?.unwrap_or(0);
            let ratio: f64 = opts.get::<Option<f64>>("ratio")?.unwrap_or(0.0);
            let filled_ch: String = opts
                .get::<Option<String>>("filled_char")?
                .unwrap_or_else(|| "■".into());
            let empty_ch: String = opts
                .get::<Option<String>>("empty_char")?
                .unwrap_or_else(|| "─".into());
            let z: f32 = opts.get::<Option<f32>>("z")?.unwrap_or(0.0);
            let bg_c = opts
                .get::<Option<Value>>("bg")?
                .as_ref()
                .and_then(|v| parse_lua_color(v, false));
            let empty_c = opts
                .get::<Option<Value>>("empty_color")?
                .as_ref()
                .and_then(|v| parse_lua_color(v, true))
                .or(Some(this.theme.muted));

            let mut colors = Vec::new();
            if let Ok(gtbl) = opts.get::<Table>("gradient") {
                for cv in gtbl.sequence_values::<Value>() {
                    if let Some(c) = parse_lua_color(&cv?, true) {
                        colors.push(c);
                    }
                }
            }
            if colors.is_empty() {
                let single = opts
                    .get::<Option<Value>>("color")?
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .unwrap_or(this.theme.primary);
                colors.push(single);
            }

            this.buffer.lock().unwrap().draw_bar(
                x, y, w, ratio, &filled_ch, &empty_ch, &colors, empty_c, bg_c, z,
            );
            Ok(())
        });

        methods.add_method("box", |_, this, opts: Table| {
            crate::lua::api::validate_allowed_keys(
                "canvas:box()",
                &opts,
                &[
                    "x",
                    "y",
                    "w",
                    "h",
                    "style",
                    "color",
                    "bg",
                    "title",
                    "title_color",
                    "right_title",
                    "right_title_color",
                    "footer",
                    "footer_color",
                    "z",
                ],
            )?;
            let x: i32 = opts.get::<Option<i32>>("x")?.unwrap_or(0);
            let y: i32 = opts.get::<Option<i32>>("y")?.unwrap_or(0);
            let w: u16 = opts.get::<Option<u16>>("w")?.unwrap_or(0);
            let h: u16 = opts.get::<Option<u16>>("h")?.unwrap_or(0);
            let style: String = opts
                .get::<Option<String>>("style")?
                .unwrap_or_else(|| "rounded".into());
            let color = opts
                .get::<Option<Value>>("color")?
                .as_ref()
                .and_then(|v| parse_lua_color(v, true))
                .or(Some(this.theme.border));
            let bg = opts
                .get::<Option<Value>>("bg")?
                .as_ref()
                .and_then(|v| parse_lua_color(v, false));
            let title: Option<String> = opts.get::<Option<String>>("title")?;
            let title_color = opts
                .get::<Option<Value>>("title_color")?
                .as_ref()
                .and_then(|v| parse_lua_color(v, true));
            let right_title: Option<String> = opts.get::<Option<String>>("right_title")?;
            let right_title_color = opts
                .get::<Option<Value>>("right_title_color")?
                .as_ref()
                .and_then(|v| parse_lua_color(v, true));
            let footer: Option<String> = opts.get::<Option<String>>("footer")?;
            let footer_color = opts
                .get::<Option<Value>>("footer_color")?
                .as_ref()
                .and_then(|v| parse_lua_color(v, true));
            let z: f32 = opts.get::<Option<f32>>("z")?.unwrap_or(0.0);

            this.buffer.lock().unwrap().draw_box(
                x,
                y,
                w,
                h,
                &style,
                color,
                bg,
                title.as_deref(),
                title_color,
                right_title.as_deref(),
                right_title_color,
                footer.as_deref(),
                footer_color,
                z,
            );
            Ok(())
        });

        methods.add_method("region", |_, this, opts: Table| {
            crate::lua::api::validate_allowed_keys(
                "canvas:region()",
                &opts,
                &["id", "x", "y", "w", "h", "scrollable", "data"],
            )?;
            let id: String = opts.get("id")?;
            let x: i32 = opts.get("x")?;
            let y: i32 = opts.get("y")?;
            let w: u16 = opts.get::<Option<u16>>("w")?.unwrap_or(0);
            let h: u16 = opts.get::<Option<u16>>("h")?.unwrap_or(1);
            let scrollable: bool = opts.get::<Option<bool>>("scrollable")?.unwrap_or(false);
            let data = match opts.get::<Value>("data")? {
                Value::Nil => None,
                v => serde_json::to_value(v).ok(),
            };
            this.buffer
                .lock()
                .unwrap()
                .register_region(InteractiveRegion {
                    id,
                    x,
                    y,
                    w,
                    h,
                    scrollable,
                    data,
                });
            Ok(())
        });

        methods.add_method(
            "text_region",
            |_,
             this,
             (id, x, y, text, fg, bg, opts): (
                String,
                i32,
                i32,
                String,
                Option<Value>,
                Option<Value>,
                Option<Table>,
            )| {
                let fg_c = fg
                    .as_ref()
                    .and_then(|v| parse_lua_color(v, true))
                    .or(Some(this.theme.text));
                let bg_c = bg.as_ref().and_then(|v| parse_lua_color(v, false));
                let display_w = UnicodeWidthStr::width(text.as_str()).min(u16::MAX as usize) as u16;
                let mut scrollable = false;
                let mut data = None;
                if let Some(o) = opts {
                    crate::lua::api::validate_allowed_keys(
                        "canvas:text_region()",
                        &o,
                        &["scrollable", "data", "w", "h"],
                    )?;
                    scrollable = o.get::<Option<bool>>("scrollable")?.unwrap_or(false);
                    data = match o.get::<Value>("data")? {
                        Value::Nil => None,
                        v => serde_json::to_value(v).ok(),
                    };
                }
                let mut buf = this.buffer.lock().unwrap();
                buf.text(x, y, &text, fg_c, bg_c, 1.0);
                buf.register_region(InteractiveRegion {
                    id,
                    x,
                    y,
                    w: display_w,
                    h: 1,
                    scrollable,
                    data,
                });
                Ok(())
            },
        );

        methods.add_method("particle_field", |_, this, opts: Table| {
            let mut buf = this.buffer.lock().unwrap();
            let mut palette = Vec::new();
            if let Ok(tbl) = opts.get::<Table>("palette") {
                for val in tbl.sequence_values::<Value>().flatten() {
                    if let Some(c) = parse_lua_color(&val, false) {
                        palette.push(SurfaceRgb::from_color(c));
                    }
                }
            }
            if palette.is_empty() {
                palette = vec![SurfaceRgb::new(255.0, 255.0, 255.0)];
            }
            let mut glyphs = Vec::new();
            if let Ok(tbl) = opts.get::<Table>("glyphs") {
                for s in tbl.sequence_values::<String>().flatten() {
                    if let Some(ch) = s.chars().next() {
                        glyphs.push(ch);
                    }
                }
            }
            if glyphs.is_empty() {
                glyphs = vec!['.', ',', '\'', '*', '+', '~'];
            }
            let mut far_glyphs = Vec::new();
            if let Ok(tbl) = opts.get::<Table>("far_glyphs") {
                for s in tbl.sequence_values::<String>().flatten() {
                    if let Some(ch) = s.chars().next() {
                        far_glyphs.push(ch);
                    }
                }
            }
            if far_glyphs.is_empty() {
                far_glyphs = vec!['.', ','];
            }
            let spec = ParticleFieldSpec {
                time: opts.get::<f32>("time").unwrap_or(0.0),
                count: opts.get::<usize>("count").unwrap_or(64).min(500),
                seed: opts.get::<u32>("seed").unwrap_or(42),
                vx: opts.get::<f32>("vx").unwrap_or(-0.06),
                vy: opts.get::<f32>("vy").unwrap_or(0.05),
                osc_ax: opts.get::<f32>("osc_ax").unwrap_or(0.018),
                osc_ay: opts.get::<f32>("osc_ay").unwrap_or(0.008),
                osc_fx: opts.get::<f32>("osc_fx").unwrap_or(1.4),
                osc_fy: opts.get::<f32>("osc_fy").unwrap_or(2.1),
                z_min: opts.get::<f32>("z_min").unwrap_or(0.5),
                z_max: opts.get::<f32>("z_max").unwrap_or(4.5),
                palette,
                glyphs,
                far_glyphs,
            };
            render_particle_field(&mut buf, &spec);
            Ok(())
        });

        // Render Core v2 presentation and inspection methods on `canvas`
        methods.add_method("cells", |_, this, (w, h): (Option<u16>, Option<u16>)| {
            let b = this.buffer.lock().unwrap();
            let cw = w.unwrap_or(b.width);
            let ch = h.unwrap_or(b.height);
            Ok(crate::lua::render_surface::LuaCellLayer(Arc::new(
                Mutex::new(crate::render::CellLayer::new(cw, ch)),
            )))
        });
        methods.add_method(
            "present",
            |lua, this, (source, opts): (Value, Option<Table>)| {
                crate::lua::render_surface::present_to_canvas(lua, &this.buffer, source, opts)
            },
        );
        methods.add_method("metrics", |lua, this, ()| {
            let m = this.buffer.lock().unwrap().render_metrics.clone();
            crate::lua::render_surface::metrics_to_table(lua, &m)
        });
    }
}

impl LuaCanvasHandle {
    /// Returns a cloned Arc handle to the underlying `CanvasBuffer` for v2 surface/encoder dispatch.
    pub fn buffer_arc(&self) -> Arc<Mutex<CanvasBuffer>> {
        Arc::clone(&self.buffer)
    }
}

impl mlua::FromLua for LuaCanvasHandle {
    fn from_lua(value: Value, _: &Lua) -> mlua::Result<Self> {
        match value {
            Value::UserData(ud) => Ok(ud.borrow::<Self>()?.clone()),
            _ => Err(mlua::Error::FromLuaConversionError {
                from: value.type_name(),
                to: "LuaCanvasHandle".to_string(),
                message: Some("expected Canvas handle".to_string()),
            }),
        }
    }
}

/// Registers math and color utilities into a Lua table (`egotop.math` and `ctx.math`).
pub fn create_math_table(lua: &Lua) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    tbl.set("sin", lua.create_function(|_, x: f64| Ok(x.sin()))?)?;
    tbl.set("cos", lua.create_function(|_, x: f64| Ok(x.cos()))?)?;
    tbl.set(
        "clamp",
        lua.create_function(|_, (v, lo, hi): (f64, f64, f64)| Ok(v.clamp(lo.min(hi), lo.max(hi))))?,
    )?;
    tbl.set(
        "lerp",
        lua.create_function(|_, (a, b, t): (f64, f64, f64)| Ok(a + (b - a) * t))?,
    )?;
    tbl.set(
        "smoothstep",
        lua.create_function(|_, (edge0, edge1, x): (f64, f64, f64)| {
            let denom = (edge1 - edge0).abs().max(1e-9);
            let t = ((x - edge0) / denom).clamp(0.0, 1.0);
            Ok(t * t * (3.0 - 2.0 * t))
        })?,
    )?;
    tbl.set(
        "hsv_to_rgb",
        lua.create_function(|lua, (h, s, v): (f64, f64, f64)| {
            let (r, g, b) = hsv_to_rgb_u8(h, s, v);
            rgb_table(lua, r, g, b)
        })?,
    )?;
    tbl.set(
        "rgb_scale",
        lua.create_function(|lua, (col, factor): (Value, f32)| {
            let base = parse_lua_color(&col, false).unwrap_or(Color::White);
            let scaled = scale_color_intensity(base, factor);
            let (r, g, b) = color_to_rgb_u8(scaled);
            rgb_table(lua, r, g, b)
        })?,
    )?;
    tbl.set(
        "rgb_lerp",
        lua.create_function(|lua, (c1, c2, t): (Value, Value, f32)| {
            let a = parse_lua_color(&c1, false).unwrap_or(Color::White);
            let b = parse_lua_color(&c2, false).unwrap_or(Color::White);
            let (r, g, b_ch) = color_to_rgb_u8(blend_color(a, b, t.clamp(0.0, 1.0)));
            rgb_table(lua, r, g, b_ch)
        })?,
    )?;
    tbl.set(
        "rgb_hex",
        lua.create_function(|_, col: Value| {
            let c = parse_lua_color(&col, false).unwrap_or(Color::White);
            Ok(color_to_hex(c))
        })?,
    )?;
    tbl.set(
        "noise",
        lua.create_function(|_, (x, y, z): (f64, Option<f64>, Option<f64>)| {
            Ok(value_noise_3d(x, y.unwrap_or(0.0), z.unwrap_or(0.0)))
        })?,
    )?;
    tbl.set(
        "hash",
        lua.create_function(|_, (x, y, seed): (i64, i64, Option<i64>)| {
            Ok(hash_01(x, y, seed.unwrap_or(0)))
        })?,
    )?;
    crate::lua::render_api::extend_math_table(lua, &tbl)?;
    Ok(tbl)
}

pub fn attach_math_helpers(lua: &Lua, target: &Table) -> mlua::Result<()> {
    let math_tbl = create_math_table(lua)?;
    for pair in math_tbl.clone().pairs::<String, Value>() {
        let (k, v) = pair?;
        if let Value::Function(f) = v
            && !target.contains_key(k.as_str())?
        {
            target.set(k, f)?;
        }
    }
    target.set("math", math_tbl)?;
    Ok(())
}

pub fn build_theme_lua_table(lua: &Lua, theme: &Theme) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("background", color_to_hex(theme.background))?;
    t.set("panel_background", color_to_hex(theme.panel_background))?;
    t.set("primary", color_to_hex(theme.primary))?;
    t.set("secondary", color_to_hex(theme.secondary))?;
    t.set("accent", color_to_hex(theme.accent))?;
    t.set("text", color_to_hex(theme.text))?;
    t.set("muted", color_to_hex(theme.muted))?;
    t.set("border", color_to_hex(theme.border))?;
    t.set("danger", color_to_hex(theme.danger))?;
    Ok(t)
}

pub fn parse_lua_color(val: &Value, none_if_transparent: bool) -> Option<Color> {
    match val {
        Value::Nil => None,
        Value::String(s) => {
            let txt = s.to_str().ok()?.trim().to_string();
            if txt.is_empty()
                || txt.eq_ignore_ascii_case("none")
                || txt.eq_ignore_ascii_case("transparent")
                || txt.eq_ignore_ascii_case("reset")
            {
                if none_if_transparent {
                    None
                } else {
                    Some(Color::Reset)
                }
            } else {
                Some(parse_color(&txt, Color::White))
            }
        }
        Value::Table(tbl) => {
            let r = tbl.get::<f64>("r").or_else(|_| tbl.get::<f64>(1)).ok()?;
            let g = tbl.get::<f64>("g").or_else(|_| tbl.get::<f64>(2)).ok()?;
            let b = tbl.get::<f64>("b").or_else(|_| tbl.get::<f64>(3)).ok()?;
            Some(Color::Rgb(
                r.round().clamp(0.0, 255.0) as u8,
                g.round().clamp(0.0, 255.0) as u8,
                b.round().clamp(0.0, 255.0) as u8,
            ))
        }
        _ => None,
    }
}

pub fn scale_color_intensity(color: Color, intensity: f32) -> Color {
    if (intensity - 1.0).abs() < f32::EPSILON {
        return color;
    }
    let k = intensity.clamp(0.0, 2.0);
    let (r, g, b) = color_to_rgb_u8(color);
    Color::Rgb(
        ((r as f32) * k).round().clamp(0.0, 255.0) as u8,
        ((g as f32) * k).round().clamp(0.0, 255.0) as u8,
        ((b as f32) * k).round().clamp(0.0, 255.0) as u8,
    )
}

pub fn hsv_to_rgb_u8(h: f64, s: f64, v: f64) -> (u8, u8, u8) {
    let h = h.rem_euclid(1.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match (i as i64) % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    (
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

fn rgb_table(lua: &Lua, r: u8, g: u8, b: u8) -> mlua::Result<Table> {
    let tbl = lua.create_table()?;
    tbl.set("r", r)?;
    tbl.set("g", g)?;
    tbl.set("b", b)?;
    tbl.set(1, r)?;
    tbl.set(2, g)?;
    tbl.set(3, b)?;
    Ok(tbl)
}

pub fn color_to_rgb_u8(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Black => (0, 0, 0),
        Color::Red => (205, 49, 49),
        Color::Green => (13, 188, 121),
        Color::Yellow => (229, 229, 16),
        Color::Blue => (36, 114, 200),
        Color::Magenta => (188, 63, 188),
        Color::Cyan => (17, 168, 205),
        Color::Gray => (160, 160, 160),
        Color::DarkGray => (102, 102, 102),
        Color::LightRed => (241, 76, 76),
        Color::LightGreen => (35, 209, 139),
        Color::LightYellow => (245, 245, 67),
        Color::LightBlue => (59, 142, 234),
        Color::LightMagenta => (214, 112, 214),
        Color::LightCyan => (41, 184, 219),
        Color::White => (240, 240, 240),
        _ => (200, 200, 200),
    }
}

pub fn color_to_hex(c: Color) -> String {
    match c {
        Color::Reset => "transparent".to_string(),
        other => {
            let (r, g, b) = color_to_rgb_u8(other);
            format!("#{r:02X}{g:02X}{b:02X}")
        }
    }
}

fn hash_01(x: i64, y: i64, seed: i64) -> f64 {
    let mut n = (x as u64).wrapping_mul(374_761_393)
        ^ (y as u64).wrapping_mul(668_265_263)
        ^ (seed as u64).wrapping_mul(1_442_695_041);
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    n ^= n >> 16;
    (n & 0x00FF_FFFF) as f64 / 16_777_216.0
}

/// Smooth trilinear value noise in `[0.0, 1.0]`.
pub fn value_noise_3d(x: f64, y: f64, z: f64) -> f64 {
    let xi = x.floor() as i64;
    let yi = y.floor() as i64;
    let zi = z.floor() as i64;
    let xf = x - x.floor();
    let yf = y - y.floor();
    let zf = z - z.floor();

    let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
    let u = smooth(xf);
    let v = smooth(yf);
    let w = smooth(zf);

    let corner = |dx: i64, dy: i64, dz: i64| -> f64 {
        let seed = (zi + dz).wrapping_mul(2_654_435_761);
        hash_01(xi + dx, yi + dy, seed)
    };

    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;

    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), u);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), u);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), u);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), u);

    let y0 = lerp(x00, x10, v);
    let y1 = lerp(x01, x11, v);

    lerp(y0, y1, w)
}

#[cfg(test)]
mod responsive_canvas_tests {
    use super::*;

    #[test]
    fn normalized_geometry_subpixels_shading_and_sampling_rasterize_in_bounds() {
        let lua = Lua::new();
        let buffer = Arc::new(Mutex::new(CanvasBuffer::new(20, 10)));
        let theme = Theme::from_config(&crate::config::ThemeConfig::default());
        lua.globals()
            .set("canvas", LuaCanvasHandle::new(buffer.clone(), theme))
            .unwrap();
        lua.load(r##"
            assert(canvas.width == 20 and canvas.height == 10)
            assert(math.abs(canvas.aspect - 1.0) < 0.001)
            assert(canvas.detail > 0 and canvas.detail < 1)
            canvas:set_cell_aspect(0.4)
            assert(math.abs(canvas.aspect - 0.8) < 0.001)
            canvas:line_uv(0, 0, 1, 1, "#FFFFFF")
            canvas:dot_uv(0.5, 0.5, "#FF0000")
            canvas:shade(2, 2, 0.8, "#00FF00")
            canvas:sample(function(u, v, t) return (u > 0.45 and u < 0.55 and v > 0.45 and v < 0.55) and "X" or " " end, 1.25)
        "##).exec().unwrap();
        let guard = buffer.lock().unwrap();
        assert!(guard.get_cell(0, 0).is_some());
        assert!(guard.get_cell(10, 5).is_some());
        assert!(guard.cells.iter().flatten().count() <= 200);
    }

    #[test]
    fn explicit_canvas_script_types_resolve_without_cross_slot_leaks() {
        assert!(
            crate::lua::list_scripts_for_slot(crate::animation::AnimSlotKind::Background)
                .iter()
                .any(|name| name == "matrix")
        );
        assert!(
            !crate::lua::list_scripts_for_slot(crate::animation::AnimSlotKind::Background)
                .iter()
                .any(|name| name == "crt_power_on")
        );
        assert!(
            crate::lua::validate_script_for_slot(
                "matrix",
                crate::animation::AnimSlotKind::Background
            )
            .is_ok()
        );
        assert!(
            crate::lua::validate_script_for_slot(
                "crt_power_on",
                crate::animation::AnimSlotKind::Background
            )
            .is_err()
        );
    }

    #[test]
    fn canvas_scripts_resize_from_small_to_large_without_runtime_errors() {
        let theme = Theme::from_config(&crate::config::ThemeConfig::default());
        let mut scene = crate::lua::LuaCanvasInstance::from_script_name_named(
            "logo",
            "Test canvas",
            "matrix",
            8,
            5,
            24,
            1.0,
            1.0,
            theme.clone(),
        );
        scene.update(1.0 / 24.0, 1.0);
        assert!(
            scene.last_error().is_none(),
            "small render: {:?}",
            scene.last_error()
        );
        let mut small = Buffer::empty(Rect::new(0, 0, 8, 5));
        scene.render(&mut small, Rect::new(0, 0, 8, 5), &theme);
        assert!(small.content.iter().any(|cell| cell.symbol() != " "));
        scene.resize(100, 40);
        scene.update(1.0 / 24.0, 1.0);
        assert!(
            scene.last_error().is_none(),
            "large render: {:?}",
            scene.last_error()
        );
        let mut buffer = Buffer::empty(Rect::new(0, 0, 100, 40));
        scene.render(&mut buffer, Rect::new(0, 0, 100, 40), &theme);
        assert!(buffer.content.iter().any(|cell| cell.symbol() != " "));

        let mut stars = crate::lua::LuaCanvasInstance::from_script_name_named(
            "system",
            "Starfield canvas",
            "starfield",
            8,
            5,
            24,
            1.0,
            1.0,
            theme.clone(),
        );
        stars.update(1.0 / 24.0, 1.0);
        assert!(
            stars.last_error().is_none(),
            "small stars: {:?}",
            stars.last_error()
        );
        stars.resize(100, 40);
        stars.update(1.0 / 24.0, 1.0);
        assert!(
            stars.last_error().is_none(),
            "resized stars: {:?}",
            stars.last_error()
        );
    }
}
