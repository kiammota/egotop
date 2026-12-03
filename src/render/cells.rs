//! Direct z-buffered terminal cell overlay layer (`CellLayer`) and contour/density glyph helpers.
//! Enables crisp vector line-art, contours, foliage veins, and point glyphs composed with `Surface`.

use crate::render::color::Rgba;
use crate::render::math::{atan2, clamp, floor, mix, sqrt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CellBlend {
    #[default]
    Alpha,
    Overwrite,
    Add,
}

impl CellBlend {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "alpha" | "normal" => Ok(Self::Alpha),
            "overwrite" | "replace" => Ok(Self::Overwrite),
            "add" | "additive" => Ok(Self::Add),
            other => Err(format!(
                "Invalid cell blend mode '{other}' (expected 'alpha', 'overwrite', or 'add')"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GlyphSet {
    #[default]
    Box,
    Ascii,
    Fine,
}

impl GlyphSet {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "box" | "unicode" | "default" => Ok(Self::Box),
            "ascii" => Ok(Self::Ascii),
            "fine" => Ok(Self::Fine),
            other => Err(format!(
                "Invalid glyph set '{other}' (expected 'box', 'ascii', or 'fine')"
            )),
        }
    }
}

/// Selects an oriented stroke glyph matching tangent angle `theta` (radians in screen coordinates).
pub fn glyph_for_angle(theta: f32, set: GlyphSet) -> char {
    let a = theta.rem_euclid(core::f32::consts::PI);
    // 4 canonical sectors centered at 0 (horiz), pi/4 (\ in top-left screen coords), pi/2 (vert), 3pi/4 (/)
    let sector = ((a / core::f32::consts::FRAC_PI_4) + 0.5).floor() as i32 % 4;
    match (set, sector) {
        (GlyphSet::Ascii, 0) => '-',
        (GlyphSet::Ascii, 1) => '\\',
        (GlyphSet::Ascii, 2) => '|',
        (GlyphSet::Ascii, _) => '/',

        (GlyphSet::Box, 0) => '─',
        (GlyphSet::Box, 1) => '╲',
        (GlyphSet::Box, 2) => '│',
        (GlyphSet::Box, _) => '╱',

        (GlyphSet::Fine, _) => {
            // 8-bin resolution distinguishing shallow diagonals from steep diagonals
            let bin = ((a / (core::f32::consts::PI / 8.0)) + 0.5).floor() as i32 % 8;
            match bin {
                0 => '─',
                1 => '╼',
                2 => '╲',
                3 => '│',
                4 => '│',
                5 => '│',
                6 => '╱',
                _ => '─',
            }
        }
    }
}

/// Maps density luminance `v in [0, 1]` to a character in `ramp` (or default shading ramp).
pub fn glyph_for_density(val: f32, ramp: Option<&str>) -> char {
    const DEFAULT_RAMP: &str = " .:-=+*#%@";
    let r = ramp.filter(|s| !s.is_empty()).unwrap_or(DEFAULT_RAMP);
    let chars: Vec<char> = r.chars().collect();
    let idx = (clamp(val, 0.0, 1.0) * ((chars.len() - 1) as f32) + 0.5) as usize;
    chars[idx.min(chars.len() - 1)]
}

#[derive(Debug, Clone, Copy)]
pub struct CellEntry {
    pub occupied: bool,
    pub ch: char,
    pub fg: Option<Rgba>,
    pub bg: Option<Rgba>,
    pub z: f32,
    pub alpha: f32,
    pub punch_surface: bool,
}

impl Default for CellEntry {
    fn default() -> Self {
        Self {
            occupied: false,
            ch: ' ',
            fg: None,
            bg: None,
            z: f32::NEG_INFINITY,
            alpha: 0.0,
            punch_surface: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CellLayer {
    pub width: u16,
    pub height: u16,
    pub cells: Vec<CellEntry>,
}

impl CellLayer {
    pub fn new(width: u16, height: u16) -> Self {
        let len = (width as usize).saturating_mul(height as usize);
        Self {
            width,
            height,
            cells: vec![CellEntry::default(); len],
        }
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        if self.width == width && self.height == height {
            return;
        }
        self.width = width;
        self.height = height;
        self.cells.resize(
            (width as usize).saturating_mul(height as usize),
            CellEntry::default(),
        );
        self.clear();
    }

    pub fn clear(&mut self) {
        self.cells.fill(CellEntry::default());
    }

    #[allow(clippy::too_many_arguments)]
    pub fn put(
        &mut self,
        x: f32,
        y: f32,
        ch: char,
        fg: Option<Rgba>,
        bg: Option<Rgba>,
        z: f32,
        alpha: f32,
        blend: CellBlend,
        punch_surface: bool,
    ) {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() {
            return;
        }
        let cx = floor(x) as i32;
        let cy = floor(y) as i32;
        if cx < 0 || cy < 0 || cx >= self.width as i32 || cy >= self.height as i32 {
            return;
        }
        let idx = (cy as usize) * (self.width as usize) + (cx as usize);
        let a = clamp(alpha, 0.0, 1.0);
        if a <= 1e-4 && blend != CellBlend::Overwrite {
            return;
        }

        let slot = &mut self.cells[idx];
        if z < slot.z && blend != CellBlend::Add {
            return;
        }

        let next_fg = match (slot.fg, fg, blend) {
            (Some(old), Some(new), CellBlend::Add) => Some(Rgba::new(
                old.r + new.r * a,
                old.g + new.g * a,
                old.b + new.b * a,
                1.0,
            )),
            (Some(old), Some(new), CellBlend::Alpha) if slot.occupied && a < 0.999 => {
                Some(Rgba::new(
                    mix(old.r, new.r, a),
                    mix(old.g, new.g, a),
                    mix(old.b, new.b, a),
                    a.max(old.a),
                ))
            }
            (_, Some(new), CellBlend::Add) => Some(Rgba::new(new.r * a, new.g * a, new.b * a, a)),
            (_, Some(new), _) => Some(new),
            (old, None, _) => old,
        };

        let next_bg = match (slot.bg, bg, blend) {
            (Some(old), Some(new), CellBlend::Add) => Some(Rgba::new(
                old.r + new.r * a,
                old.g + new.g * a,
                old.b + new.b * a,
                1.0,
            )),
            (_, Some(new), _) => Some(new),
            (old, None, _) => old,
        };

        if blend != CellBlend::Add || !slot.occupied {
            slot.ch = ch;
            slot.z = z;
        } else if ch != ' ' {
            slot.ch = ch;
            slot.z = slot.z.max(z);
        }
        slot.occupied = true;
        slot.fg = next_fg;
        slot.bg = next_bg;
        slot.alpha = a;
        slot.punch_surface = slot.punch_surface || punch_surface;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn line(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        fg: Option<Rgba>,
        bg: Option<Rgba>,
        z: f32,
        alpha: f32,
        blend: CellBlend,
        glyph_set: GlyphSet,
        cell_aspect: f32,
        punch_surface: bool,
    ) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let steps = dx.abs().max(dy.abs()).ceil().clamp(1.0, 2048.0) as usize;
        // Correct vertical step for cell aspect (typical terminal glyph ~1:2 tall)
        let theta = atan2(dy / cell_aspect.clamp(0.2, 1.0), dx);
        let ch = glyph_for_angle(theta, glyph_set);
        for i in 0..=steps {
            let t = (i as f32) / (steps as f32);
            self.put(
                mix(x0, x1, t),
                mix(y0, y1, t),
                ch,
                fg,
                bg,
                z,
                alpha,
                blend,
                punch_surface,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn splat(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        ramp: Option<&str>,
        fg: Rgba,
        z: f32,
        alpha: f32,
        blend: CellBlend,
    ) {
        let r = radius.clamp(0.5, 16.0);
        let x0 = floor(cx - r) as i32;
        let x1 = (cx + r).ceil() as i32;
        let y0 = floor(cy - r) as i32;
        let y1 = (cy + r).ceil() as i32;
        for py in y0..=y1 {
            for px in x0..=x1 {
                let dx = (px as f32 + 0.5) - cx;
                let dy = ((py as f32 + 0.5) - cy) * 2.0; // aspect adjust
                let d = sqrt(dx * dx + dy * dy);
                if d <= r {
                    let w = (1.0 - d / r).powi(2);
                    if w > 0.05 {
                        let ch = glyph_for_density(w, ramp);
                        if ch != ' ' {
                            self.put(
                                px as f32,
                                py as f32,
                                ch,
                                Some(fg),
                                None,
                                z,
                                alpha * w,
                                blend,
                                false,
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_for_angle_distinguishes_cardinals_and_diagonals() {
        assert_eq!(glyph_for_angle(0.0, GlyphSet::Box), '─');
        assert_eq!(
            glyph_for_angle(core::f32::consts::FRAC_PI_2, GlyphSet::Box),
            '│'
        );
        assert_eq!(
            glyph_for_angle(core::f32::consts::FRAC_PI_4, GlyphSet::Box),
            '╲'
        );
        assert_eq!(
            glyph_for_angle(3.0 * core::f32::consts::FRAC_PI_4, GlyphSet::Box),
            '╱'
        );
    }

    #[test]
    fn cell_layer_respects_z_order_and_punch_surface() {
        let mut layer = CellLayer::new(10, 5);
        layer.put(
            2.2,
            1.8,
            'A',
            Some(Rgba::WHITE),
            None,
            2.0,
            1.0,
            CellBlend::Alpha,
            true,
        );
        layer.put(
            2.2,
            1.8,
            'B',
            Some(Rgba::BLACK),
            None,
            1.0,
            1.0,
            CellBlend::Alpha,
            false,
        );
        let idx = 12;
        assert_eq!(layer.cells[idx].ch, 'A');
        assert!(layer.cells[idx].punch_surface);
    }
}
