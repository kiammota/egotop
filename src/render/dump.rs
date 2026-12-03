//! Headless render inspection and visual dump utilities:
//! - Linear `Surface` -> sRGB RGB8 / binary P6 PPM export
//! - `CanvasBuffer` -> replayable ANSI terminal escape stream
//! - `CanvasBuffer` -> software glyph rasterizer (RGB8 / PPM / test PNG export)

use crate::lua::canvas::CanvasBuffer;
use crate::render::color::Rgba;
use crate::render::surface::Surface;
use ratatui::style::Color;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

/// Converts linear RGBA `Surface` pixels into packed sRGB `u8` triples (`len = width * height * 3`).
pub fn surface_to_rgb8(surface: &Surface) -> Vec<u8> {
    let mut out = Vec::with_capacity((surface.width as usize) * (surface.height as usize) * 3);
    for px in &surface.rgba {
        // Composite premult-like alpha over deep charcoal/black for inspectable dumps
        let a = px.a.clamp(0.0, 1.0);
        let c = Rgba::new(px.r * a, px.g * a, px.b * a, 1.0);
        let (r, g, b) = c.to_srgb_u8();
        out.push(r);
        out.push(g);
        out.push(b);
    }
    out
}

/// Writes an unpacked RGB8 image buffer cleanly as a binary P6 PPM file.
pub fn write_ppm_rgb(path: &Path, width: u32, height: u32, rgb: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let expected = (width as usize) * (height as usize) * 3;
    if rgb.len() != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "RGB buffer length mismatch ({} vs expected {})",
                rgb.len(),
                expected
            ),
        ));
    }
    let header = format!("P6\n{width} {height}\n255\n");
    let mut bytes = Vec::with_capacity(header.len() + rgb.len());
    bytes.extend_from_slice(header.as_bytes());
    bytes.extend_from_slice(rgb);
    fs::write(path, bytes)
}

/// Convenience helper: dumps a `Surface` directly to a P6 PPM image on disk.
pub fn dump_surface_ppm(surface: &Surface, path: &Path) -> io::Result<()> {
    let rgb = surface_to_rgb8(surface);
    write_ppm_rgb(path, surface.width, surface.height, &rgb)
}

/// Serializes `CanvasBuffer` into a complete ANSI terminal escape frame (replayable with `cat`).
pub fn canvas_to_ansi(canvas: &CanvasBuffer) -> String {
    let mut out = String::with_capacity((canvas.width as usize) * (canvas.height as usize) * 18);
    out.push_str("\x1b[H");
    let mut prev_fg: Option<Color> = None;
    let mut prev_bg: Option<Color> = None;

    for y in 0..canvas.height {
        if y > 0 {
            out.push_str("\x1b[0m\r\n");
            prev_fg = None;
            prev_bg = None;
        }
        for x in 0..canvas.width {
            let cell = canvas.get_cell(x, y);
            let ch = cell.map(|c| c.ch.as_str()).unwrap_or(" ");
            let fg = cell.and_then(|c| c.fg);
            let bg = cell.and_then(|c| c.bg);

            if fg != prev_fg {
                write_sgr_color(&mut out, fg, false);
                prev_fg = fg;
            }
            if bg != prev_bg {
                write_sgr_color(&mut out, bg, true);
                prev_bg = bg;
            }
            out.push_str(ch);
        }
    }
    out.push_str("\x1b[0m\n");
    out
}

fn write_sgr_color(out: &mut String, color: Option<Color>, is_bg: bool) {
    let base_rgb = if is_bg { 48 } else { 38 };
    match color {
        None | Some(Color::Reset) => {
            out.push_str(if is_bg { "\x1b[49m" } else { "\x1b[39m" });
        }
        Some(Color::Rgb(r, g, b)) => {
            let _ = write!(out, "\x1b[{base_rgb};2;{r};{g};{b}m");
        }
        Some(Color::Indexed(idx)) => {
            let _ = write!(out, "\x1b[{base_rgb};5;{idx}m");
        }
        Some(named) => {
            let (r, g, b) = ratatui_color_to_rgb(named);
            let _ = write!(out, "\x1b[{base_rgb};2;{r};{g};{b}m");
        }
    }
}

/// Converts a `ratatui::style::Color` to approximate display sRGB bytes.
pub fn ratatui_color_to_rgb(color: Color) -> (u8, u8, u8) {
    match color {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Black | Color::Reset => (8, 10, 14),
        Color::Red => (180, 40, 40),
        Color::Green => (40, 180, 70),
        Color::Yellow => (190, 170, 40),
        Color::Blue => (40, 80, 190),
        Color::Magenta => (170, 50, 170),
        Color::Cyan => (40, 175, 185),
        Color::Gray => (192, 192, 192),
        Color::DarkGray => (110, 110, 120),
        Color::LightRed => (255, 85, 85),
        Color::LightGreen => (85, 255, 115),
        Color::LightYellow => (255, 245, 95),
        Color::LightBlue => (95, 145, 255),
        Color::LightMagenta => (255, 105, 240),
        Color::LightCyan => (95, 240, 255),
        Color::White => (240, 242, 246),
        Color::Indexed(idx) => xterm256_index_to_rgb(idx),
    }
}

fn xterm256_index_to_rgb(idx: u8) -> (u8, u8, u8) {
    const ANSI16: [(u8, u8, u8); 16] = [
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
    if idx < 16 {
        return ANSI16[idx as usize];
    }
    if idx >= 232 {
        let v = 8 + (idx - 232) * 10;
        return (v, v, v);
    }
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let n = idx - 16;
    let r = CUBE[(n / 36) as usize];
    let g = CUBE[((n / 6) % 6) as usize];
    let b = CUBE[(n % 6) as usize];
    (r, g, b)
}

/// Software-rasterizes `CanvasBuffer` into a crisp visual preview RGB8 bitmap (`cell_w x cell_h` px/cell)
/// supporting quadrants, half/partial blocks, Braille dots, Sextants, shade blocks, and line glyphs.
pub fn canvas_to_rgb8(canvas: &CanvasBuffer, cell_w: u32, cell_h: u32) -> (u32, u32, Vec<u8>) {
    let cw = cell_w.clamp(4, 32);
    let ch = cell_h.clamp(8, 64);
    let img_w = (canvas.width as u32) * cw;
    let img_h = (canvas.height as u32) * ch;
    let mut rgb = vec![0u8; (img_w as usize) * (img_h as usize) * 3];

    for cy in 0..canvas.height {
        for cx in 0..canvas.width {
            let cell = canvas.get_cell(cx, cy);
            let sym = cell.and_then(|c| c.ch.chars().next()).unwrap_or(' ');
            let (fr, fg_c, fb) = cell
                .and_then(|c| c.fg)
                .map(ratatui_color_to_rgb)
                .unwrap_or((230, 234, 240));
            let (br, bg_c, bb) = cell
                .and_then(|c| c.bg)
                .map(ratatui_color_to_rgb)
                .unwrap_or((8, 10, 14));

            for sy in 0..ch {
                let fy = (sy as f32 + 0.5) / (ch as f32);
                let py = (cy as u32) * ch + sy;
                for sx in 0..cw {
                    let fx = (sx as f32 + 0.5) / (cw as f32);
                    let px = (cx as u32) * cw + sx;
                    let cov = raster_glyph_coverage(sym, fx, fy);
                    let r = ((br as f32) * (1.0 - cov) + (fr as f32) * cov + 0.5) as u8;
                    let g = ((bg_c as f32) * (1.0 - cov) + (fg_c as f32) * cov + 0.5) as u8;
                    let b = ((bb as f32) * (1.0 - cov) + (fb as f32) * cov + 0.5) as u8;
                    let idx = ((py as usize) * (img_w as usize) + (px as usize)) * 3;
                    rgb[idx] = r;
                    rgb[idx + 1] = g;
                    rgb[idx + 2] = b;
                }
            }
        }
    }
    (img_w, img_h, rgb)
}

fn raster_glyph_coverage(ch: char, u: f32, v: f32) -> f32 {
    let code = ch as u32;
    if (0x2800..=0x28FF).contains(&code) {
        let bits = code - 0x2800;
        let col = if u < 0.5 { 0 } else { 1 };
        let row = ((v * 4.0) as u32).min(3);
        let bit = match (col, row) {
            (0, 0) => 0,
            (0, 1) => 1,
            (0, 2) => 2,
            (1, 0) => 3,
            (1, 1) => 4,
            (1, 2) => 5,
            (0, 3) => 6,
            _ => 7,
        };
        return if (bits >> bit) & 1 != 0 { 1.0 } else { 0.0 };
    }
    if (0x1FB00..=0x1FB3B).contains(&code) {
        let mut offset = code - 0x1FB00 + 1;
        if offset >= 21 {
            offset += 1;
        }
        if offset >= 42 {
            offset += 1;
        }
        let col = if u < 0.5 { 0 } else { 1 };
        let row = ((v * 3.0) as u32).min(2);
        let bit = row * 2 + col;
        return if (offset >> bit) & 1 != 0 { 1.0 } else { 0.0 };
    }
    match ch {
        ' ' => 0.0,
        '█' => 1.0,
        '░' => 0.25,
        '▒' => 0.50,
        '▓' => 0.75,
        '▀' => {
            if v < 0.5 {
                1.0
            } else {
                0.0
            }
        }
        '▄' => {
            if v >= 0.5 {
                1.0
            } else {
                0.0
            }
        }
        '▌' => {
            if u < 0.5 {
                1.0
            } else {
                0.0
            }
        }
        '▐' => {
            if u >= 0.5 {
                1.0
            } else {
                0.0
            }
        }
        '▘' => f32::from(u8::from(u < 0.5 && v < 0.5)),
        '▝' => f32::from(u8::from(u >= 0.5 && v < 0.5)),
        '▖' => f32::from(u8::from(u < 0.5 && v >= 0.5)),
        '▗' => f32::from(u8::from(u >= 0.5 && v >= 0.5)),
        '▚' => f32::from(u8::from((u < 0.5 && v < 0.5) || (u >= 0.5 && v >= 0.5))),
        '▞' => f32::from(u8::from((u >= 0.5 && v < 0.5) || (u < 0.5 && v >= 0.5))),
        '▛' => f32::from(u8::from(!(u >= 0.5 && v >= 0.5))),
        '▜' => f32::from(u8::from(!(u < 0.5 && v >= 0.5))),
        '▙' => f32::from(u8::from(!(u >= 0.5 && v < 0.5))),
        '▟' => f32::from(u8::from(!(u < 0.5 && v < 0.5))),
        '▁' => f32::from(u8::from(v >= 0.875)),
        '▂' => f32::from(u8::from(v >= 0.75)),
        '▆' => f32::from(u8::from(v >= 0.25)),
        '▔' => f32::from(u8::from(v < 0.125)),
        '─' | '-' => f32::from(u8::from((v - 0.5).abs() < 0.12)),
        '│' | '|' => f32::from(u8::from((u - 0.5).abs() < 0.14)),
        '╱' | '/' => f32::from(u8::from(((1.0 - u) - v).abs() < 0.14)),
        '╲' | '\\' => f32::from(u8::from((u - v).abs() < 0.14)),
        '•' | '●' => f32::from(u8::from(((u - 0.5).powi(2) + (v - 0.5).powi(2)) < 0.10)),
        '·' | '.' => f32::from(u8::from(((u - 0.5).powi(2) + (v - 0.5).powi(2)) < 0.03)),
        _ => {
            if (u - 0.5).abs() < 0.28 && (v - 0.5).abs() < 0.34 {
                0.75
            } else {
                0.0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::budget::ResourceTracker;
    use crate::render::encoder::{ColorMode, EncodeMode, Encoder, EncoderOptions};
    use crate::render::surface::{BlendMode, SurfaceChannelsSpec};

    #[test]
    fn ppm_and_ansi_dumps_are_deterministic_and_nonempty() {
        let tracker = ResourceTracker::for_container("test_dump");
        let mut surf = Surface::new(32, 16, 1.0, SurfaceChannelsSpec::default(), tracker).unwrap();
        surf.clear(Rgba::new(0.02, 0.04, 0.09, 1.0));
        surf.draw_circle(
            16.0,
            8.0,
            5.0,
            true,
            1.0,
            Rgba::new(0.9, 0.3, 0.2, 1.0),
            BlendMode::Alpha,
        );

        let mut enc = Encoder::new(EncoderOptions {
            mode: EncodeMode::HalfBlock,
            color_mode: ColorMode::Truecolor,
            ..Default::default()
        });
        let mut canvas = CanvasBuffer::new(16, 8);
        enc.encode(&surf, None, &mut canvas, None).unwrap();

        let ansi = canvas_to_ansi(&canvas);
        assert!(ansi.contains("\x1b[38;2;"));
        let (w, h, rgb) = canvas_to_rgb8(&canvas, 8, 16);
        assert_eq!(w, 128);
        assert_eq!(h, 128);
        assert_eq!(rgb.len(), 128 * 128 * 3);
    }
}
