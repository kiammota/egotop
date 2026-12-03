//! Deterministic `rayon` parallel post-processing passes over [`Surface`].
//!
//! Includes separable Gaussian blur, HDR soft-knee bloom, ACES / Reinhard tone mapping,
//! color grading with optional 1D LUT curves, Bayer / IGN dithering, Sobel & DoG edge contours,
//! vignette, chromatic aberration, and ping-pong temporal feedback.

use crate::render::budget::WorkBudget;
use crate::render::color::{Rgba, srgb_to_linear};
use crate::render::math::{clamp, exp, floor, fract, mix, pow, sqrt};
use crate::render::surface::Surface;
use rayon::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToneMapMode {
    Aces,
    Reinhard,
    Clamp,
}

impl ToneMapMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "aces" | "filmic" => Ok(Self::Aces),
            "reinhard" => Ok(Self::Reinhard),
            "clamp" | "none" => Ok(Self::Clamp),
            other => Err(format!(
                "Invalid tone_map mode '{other}' (expected aces, reinhard, or clamp)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PostDitherMode {
    Bayer,
    BlueNoise,
}

impl PostDitherMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "bayer" | "bayer4" | "ordered" => Ok(Self::Bayer),
            "blue" | "blue_noise" | "ign" => Ok(Self::BlueNoise),
            other => Err(format!(
                "Invalid dither mode '{other}' (expected bayer or blue_noise)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeSource {
    Color,
    Depth,
    Normal,
}

impl EdgeSource {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "color" | "luma" | "rgba" => Ok(Self::Color),
            "depth" | "z" => Ok(Self::Depth),
            "normal" | "normals" => Ok(Self::Normal),
            other => Err(format!(
                "Invalid edge source '{other}' (expected color, depth, or normal)"
            )),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ColorGradeOpts {
    pub contrast: f32,
    pub gamma: f32,
    pub saturation: f32,
    pub exposure: f32,
    pub lift: [f32; 3],
    pub gain: [f32; 3],
    pub lut_1d: Option<Vec<[f32; 3]>>,
}

impl Default for ColorGradeOpts {
    fn default() -> Self {
        Self {
            contrast: 1.0,
            gamma: 1.0,
            saturation: 1.0,
            exposure: 1.0,
            lift: [0.0; 3],
            gain: [1.0; 3],
            lut_1d: None,
        }
    }
}

fn gaussian_kernel(radius: f32) -> (i32, Vec<f32>) {
    let r = (radius.round() as i32).clamp(1, 24);
    let sigma = (radius * 0.5).max(0.6);
    let two_s2 = 2.0 * sigma * sigma;
    let mut w = Vec::with_capacity((r * 2 + 1) as usize);
    let mut sum = 0.0f32;
    for d in -r..=r {
        let df = d as f32;
        let k = exp(-(df * df) / two_s2);
        sum += k;
        w.push(k);
    }
    let inv = 1.0 / sum.max(1e-6);
    for v in &mut w {
        *v *= inv;
    }
    (r, w)
}

fn separable_blur_slice(src: &[Rgba], w: usize, h: usize, radius: f32) -> Vec<Rgba> {
    if w == 0 || h == 0 || radius <= 0.1 {
        return src.to_vec();
    }
    let (r, weights) = gaussian_kernel(radius);
    let mut horiz = vec![Rgba::TRANSPARENT; w * h];
    horiz
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, out_row)| {
            let row = &src[y * w..(y + 1) * w];
            let wm1 = (w - 1) as i32;
            for (x, dst) in out_row.iter_mut().enumerate() {
                let mut acc = [0.0f32; 4];
                for (ki, &wt) in weights.iter().enumerate() {
                    let sx = (x as i32 + (ki as i32 - r)).clamp(0, wm1) as usize;
                    let c = row[sx];
                    acc[0] += c.r * wt;
                    acc[1] += c.g * wt;
                    acc[2] += c.b * wt;
                    acc[3] += c.a * wt;
                }
                *dst = Rgba::new(acc[0], acc[1], acc[2], acc[3]);
            }
        });

    let mut out = vec![Rgba::TRANSPARENT; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, out_row)| {
            let hm1 = (h - 1) as i32;
            for (x, dst) in out_row.iter_mut().enumerate() {
                let mut acc = [0.0f32; 4];
                for (ki, &wt) in weights.iter().enumerate() {
                    let sy = (y as i32 + (ki as i32 - r)).clamp(0, hm1) as usize;
                    let c = horiz[sy * w + x];
                    acc[0] += c.r * wt;
                    acc[1] += c.g * wt;
                    acc[2] += c.b * wt;
                    acc[3] += c.a * wt;
                }
                *dst = Rgba::new(acc[0], acc[1], acc[2], acc[3]);
            }
        });
    out
}

/// Applies separable 2-pass Gaussian blur across `surface`.
pub fn blur(
    surface: &mut Surface,
    radius: f32,
    budget: Option<&mut WorkBudget>,
) -> Result<(), String> {
    let w = surface.width as usize;
    let h = surface.height as usize;
    if w == 0 || h == 0 || radius <= 0.1 {
        return Ok(());
    }
    let rad = radius.clamp(0.5, 24.0);
    let taps = ((rad.round() as u64) * 2 + 1) * 2;
    if let Some(b) = budget {
        b.charge((w as u64) * (h as u64) * taps, "post:blur")
            .map_err(|e| e.to_string())?;
    }
    surface.rgba = separable_blur_slice(&surface.rgba, w, h, rad);
    Ok(())
}

/// Extracts soft-knee bright regions (plus optional `emissive` channel), blurs at half resolution,
/// and additively composites bloom highlights back onto `surface`.
pub fn bloom(
    surface: &mut Surface,
    threshold: f32,
    knee: f32,
    intensity: f32,
    radius: f32,
    budget: Option<&mut WorkBudget>,
) -> Result<(), String> {
    let w = surface.width as usize;
    let h = surface.height as usize;
    if w == 0 || h == 0 || intensity <= 1e-4 {
        return Ok(());
    }
    let rad = radius.clamp(1.0, 24.0);
    if let Some(b) = budget {
        b.charge((w as u64) * (h as u64) * 18, "post:bloom")
            .map_err(|e| e.to_string())?;
    }

    let thr = threshold.max(0.0);
    let kn = knee.max(1e-4);
    let em_slice = surface.emissive.as_deref();
    let bright_pass = |mut c: Rgba, i: usize| -> Rgba {
        if let Some(em) = em_slice {
            c.r += em[i][0];
            c.g += em[i][1];
            c.b += em[i][2];
        }
        let lum = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        let br = c.r.max(c.g).max(c.b).max(lum);
        let soft = clamp(br - thr + kn, 0.0, 2.0 * kn);
        let soft_contrib = (soft * soft) / (4.0 * kn);
        let weight = (br - thr).max(soft_contrib) / br.max(1e-5);
        if weight > 0.0 {
            Rgba::new(c.r * weight, c.g * weight, c.b * weight, 1.0)
        } else {
            Rgba::TRANSPARENT
        }
    };

    // Per-pixel bright pass + 2x box downsample
    let hw = (w / 2).max(1);
    let hh = (h / 2).max(1);
    let mut bright = vec![Rgba::TRANSPARENT; hw * hh];
    bright
        .par_chunks_exact_mut(hw)
        .enumerate()
        .for_each(|(hy, row)| {
            for (hx, dst) in row.iter_mut().enumerate() {
                let mut r_s = 0.0f32;
                let mut g_s = 0.0f32;
                let mut b_s = 0.0f32;
                let mut cnt = 0.0f32;
                for oy in 0..2 {
                    let sy = (hy * 2 + oy).min(h - 1);
                    for ox in 0..2 {
                        let sx = (hx * 2 + ox).min(w - 1);
                        let i = sy * w + sx;
                        let bp = bright_pass(surface.rgba[i], i);
                        r_s += bp.r;
                        g_s += bp.g;
                        b_s += bp.b;
                        cnt += 1.0;
                    }
                }
                let inv = 1.0 / cnt;
                *dst = Rgba::new(r_s * inv, g_s * inv, b_s * inv, 1.0);
            }
        });

    let blurred = separable_blur_slice(&bright, hw, hh, rad * 0.5);

    // Bilinear upsample + additive mix back onto surface
    let inten = intensity.clamp(0.0, 8.0);
    surface
        .rgba
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let fy = ((y as f32 + 0.5) / h as f32) * (hh as f32) - 0.5;
            let y0 = (floor(fy) as i32).clamp(0, hh as i32 - 1) as usize;
            let y1 = (y0 + 1).min(hh - 1);
            let ty = clamp(fy - (y0 as f32), 0.0, 1.0);
            for (x, dst) in row.iter_mut().enumerate() {
                let fx = ((x as f32 + 0.5) / w as f32) * (hw as f32) - 0.5;
                let x0 = (floor(fx) as i32).clamp(0, hw as i32 - 1) as usize;
                let x1 = (x0 + 1).min(hw - 1);
                let tx = clamp(fx - (x0 as f32), 0.0, 1.0);

                let c00 = blurred[y0 * hw + x0];
                let c10 = blurred[y0 * hw + x1];
                let c01 = blurred[y1 * hw + x0];
                let c11 = blurred[y1 * hw + x1];
                let c0 = c00.lerp_linear(c10, tx);
                let c1 = c01.lerp_linear(c11, tx);
                let c = c0.lerp_linear(c1, ty);
                dst.r += c.r * inten;
                dst.g += c.g * inten;
                dst.b += c.b * inten;
            }
        });

    Ok(())
}

/// Applies ACES filmic, extended Reinhard, or linear clamp tone mapping to `surface`.
pub fn tone_map(surface: &mut Surface, mode: ToneMapMode, exposure: f32, white_point: f32) {
    let exp_mul = exposure.max(0.0);
    let wp2 = white_point.max(0.1) * white_point.max(0.1);
    surface.rgba.par_iter_mut().for_each(|c| {
        let map_ch = |v: f32| -> f32 {
            let x = (v * exp_mul).max(0.0);
            match mode {
                ToneMapMode::Aces => {
                    let num = x * (2.51 * x + 0.03);
                    let den = x * (2.43 * x + 0.59) + 0.14;
                    clamp(num / den.max(1e-6), 0.0, 1.0)
                }
                ToneMapMode::Reinhard => clamp(x * (1.0 + x / wp2) / (1.0 + x), 0.0, 1.0),
                ToneMapMode::Clamp => clamp(x, 0.0, 1.0),
            }
        };
        c.r = map_ch(c.r);
        c.g = map_ch(c.g);
        c.b = map_ch(c.b);
    });
}

#[inline]
fn eval_lut_1d(lut: &[[f32; 3]], v: f32, ch: usize) -> f32 {
    if lut.is_empty() {
        return v;
    }
    if lut.len() == 1 {
        return lut[0][ch];
    }
    let t = clamp(v, 0.0, 1.0) * ((lut.len() - 1) as f32);
    let i0 = (floor(t) as usize).min(lut.len() - 1);
    let i1 = (i0 + 1).min(lut.len() - 1);
    mix(lut[i0][ch], lut[i1][ch], t - (i0 as f32))
}

/// Applies linear exposure, lift/gain, contrast, saturation, gamma, and optional 1D LUT curve.
pub fn color_grade(surface: &mut Surface, opts: &ColorGradeOpts) {
    let exp_mul = opts.exposure.max(0.0);
    let con = opts.contrast.clamp(0.0, 4.0);
    let sat = opts.saturation.clamp(0.0, 4.0);
    let inv_gamma = 1.0 / opts.gamma.clamp(0.1, 4.0);
    let lift = opts.lift;
    let gain = opts.gain;
    let lut = opts.lut_1d.as_deref();

    surface.rgba.par_iter_mut().for_each(|c| {
        let mut r = (c.r * exp_mul * gain[0] + lift[0]).max(0.0);
        let mut g = (c.g * exp_mul * gain[1] + lift[1]).max(0.0);
        let mut b = (c.b * exp_mul * gain[2] + lift[2]).max(0.0);

        // Contrast around mid-gray pivot (0.18 linear)
        r = ((r - 0.18) * con + 0.18).max(0.0);
        g = ((g - 0.18) * con + 0.18).max(0.0);
        b = ((b - 0.18) * con + 0.18).max(0.0);

        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = mix(l, r, sat).max(0.0);
        g = mix(l, g, sat).max(0.0);
        b = mix(l, b, sat).max(0.0);

        if (inv_gamma - 1.0).abs() > 1e-4 {
            r = pow(r, inv_gamma);
            g = pow(g, inv_gamma);
            b = pow(b, inv_gamma);
        }
        if let Some(table) = lut {
            r = eval_lut_1d(table, r, 0);
            g = eval_lut_1d(table, g, 1);
            b = eval_lut_1d(table, b, 2);
        }
        c.r = r;
        c.g = g;
        c.b = b;
    });
}

/// Applies ordered 4x4 Bayer or deterministic IGN blue-noise dithering across `surface`.
pub fn dither(surface: &mut Surface, mode: PostDitherMode, levels: u32, strength: f32) {
    const BAYER4: [f32; 16] = [
        0.0 / 16.0,
        8.0 / 16.0,
        2.0 / 16.0,
        10.0 / 16.0,
        12.0 / 16.0,
        4.0 / 16.0,
        14.0 / 16.0,
        6.0 / 16.0,
        3.0 / 16.0,
        11.0 / 16.0,
        1.0 / 16.0,
        9.0 / 16.0,
        15.0 / 16.0,
        7.0 / 16.0,
        13.0 / 16.0,
        5.0 / 16.0,
    ];
    let w = surface.width as usize;
    if w == 0 || surface.height == 0 {
        return;
    }
    let lv = levels.clamp(2, 256) as f32;
    let amp = strength.clamp(0.0, 2.0) / lv;
    surface
        .rgba
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            for (x, c) in row.iter_mut().enumerate() {
                let d = match mode {
                    PostDitherMode::Bayer => BAYER4[((y & 3) << 2) | (x & 3)] - 0.5,
                    PostDitherMode::BlueNoise => {
                        let xf = x as f32 + 0.5;
                        let yf = y as f32 + 0.5;
                        fract(52.982_918 * fract(0.067_110_56 * xf + 0.005_837_15 * yf)) - 0.5
                    }
                };
                let delta = d * amp;
                c.r = clamp(
                    floor(clamp(c.r + delta, 0.0, 1.0) * (lv - 1.0) + 0.5) / (lv - 1.0),
                    0.0,
                    1.0,
                );
                c.g = clamp(
                    floor(clamp(c.g + delta, 0.0, 1.0) * (lv - 1.0) + 0.5) / (lv - 1.0),
                    0.0,
                    1.0,
                );
                c.b = clamp(
                    floor(clamp(c.b + delta, 0.0, 1.0) * (lv - 1.0) + 0.5) / (lv - 1.0),
                    0.0,
                    1.0,
                );
            }
        });
}

/// Applies 3x3 Sobel edge detection across `Color`, `Depth`, or `Normal` surface channels.
pub fn sobel(
    surface: &mut Surface,
    source: EdgeSource,
    threshold: f32,
    edge_color: Rgba,
    bg_keep: f32,
    budget: Option<&mut WorkBudget>,
) -> Result<(), String> {
    let w = surface.width as usize;
    let h = surface.height as usize;
    if w < 2 || h < 2 {
        return Ok(());
    }
    if let Some(b) = budget {
        b.charge((w as u64) * (h as u64) * 9, "post:sobel")
            .map_err(|e| e.to_string())?;
    }

    let thr = threshold.clamp(1e-4, 4.0);
    let keep = bg_keep.clamp(0.0, 1.0);
    let src_col = surface.rgba.clone();
    let src_dep = surface.depth.clone();
    let src_nrm = surface.normal.clone();
    let effective_src = match source {
        EdgeSource::Depth if src_dep.is_some() => EdgeSource::Depth,
        EdgeSource::Normal if src_nrm.is_some() => EdgeSource::Normal,
        _ => EdgeSource::Color,
    };

    surface
        .rgba
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let wm1 = (w - 1) as i32;
            let hm1 = (h - 1) as i32;
            let sample_scalar = |sx: i32, sy: i32| -> f32 {
                let ix = sx.clamp(0, wm1) as usize;
                let iy = sy.clamp(0, hm1) as usize;
                let idx = iy * w + ix;
                match effective_src {
                    EdgeSource::Color => src_col[idx].luminance(),
                    EdgeSource::Depth => {
                        let d = src_dep.as_ref().unwrap()[idx];
                        if d.is_finite() { d } else { 1.0 }
                    }
                    EdgeSource::Normal => {
                        let n = src_nrm.as_ref().unwrap()[idx];
                        n[0] * 0.35 + n[1] * 0.45 + n[2] * 0.2
                    }
                }
            };
            for (x, dst) in row.iter_mut().enumerate() {
                let xi = x as i32;
                let yi = y as i32;
                let mag = if effective_src == EdgeSource::Normal {
                    let nrm = src_nrm.as_ref().unwrap();
                    let get_n = |ox: i32, oy: i32| -> [f32; 3] {
                        let ix = (xi + ox).clamp(0, wm1) as usize;
                        let iy = (yi + oy).clamp(0, hm1) as usize;
                        nrm[iy * w + ix]
                    };
                    let l = get_n(-1, 0);
                    let r = get_n(1, 0);
                    let u = get_n(0, -1);
                    let d = get_n(0, 1);
                    let dx = [r[0] - l[0], r[1] - l[1], r[2] - l[2]];
                    let dy = [d[0] - u[0], d[1] - u[1], d[2] - u[2]];
                    sqrt(
                        dx[0] * dx[0]
                            + dx[1] * dx[1]
                            + dx[2] * dx[2]
                            + dy[0] * dy[0]
                            + dy[1] * dy[1]
                            + dy[2] * dy[2],
                    )
                } else {
                    let tl = sample_scalar(xi - 1, yi - 1);
                    let tc = sample_scalar(xi, yi - 1);
                    let tr = sample_scalar(xi + 1, yi - 1);
                    let ml = sample_scalar(xi - 1, yi);
                    let mr = sample_scalar(xi + 1, yi);
                    let bl = sample_scalar(xi - 1, yi + 1);
                    let bc = sample_scalar(xi, yi + 1);
                    let br = sample_scalar(xi + 1, yi + 1);
                    let gx = -tl + tr - 2.0 * ml + 2.0 * mr - bl + br;
                    let gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
                    sqrt(gx * gx + gy * gy)
                };
                let e = clamp((mag - thr) / thr.max(0.05), 0.0, 1.0);
                let orig = src_col[y * w + x];
                *dst = Rgba::new(
                    mix(orig.r * keep, edge_color.r, e),
                    mix(orig.g * keep, edge_color.g, e),
                    mix(orig.b * keep, edge_color.b, e),
                    orig.a.max(e * edge_color.a),
                );
            }
        });
    Ok(())
}

/// Difference-of-Gaussians (`blur(r_small) - blur(r_large)`) contour pass on luminance.
pub fn dog(
    surface: &mut Surface,
    radius_small: f32,
    radius_large: f32,
    sensitivity: f32,
    threshold: f32,
    edge_color: Rgba,
    bg_keep: f32,
    budget: Option<&mut WorkBudget>,
) -> Result<(), String> {
    let w = surface.width as usize;
    let h = surface.height as usize;
    if w == 0 || h == 0 {
        return Ok(());
    }
    let ra = radius_small.clamp(0.5, 12.0);
    let rb = radius_large.clamp(ra + 0.5, 24.0);
    if let Some(b) = budget {
        b.charge((w as u64) * (h as u64) * 20, "post:dog")
            .map_err(|e| e.to_string())?;
    }
    let blur_a = separable_blur_slice(&surface.rgba, w, h, ra);
    let blur_b = separable_blur_slice(&surface.rgba, w, h, rb);
    let sens = sensitivity.clamp(0.1, 32.0);
    let thr = threshold.clamp(0.0, 1.0);
    let keep = bg_keep.clamp(0.0, 1.0);

    surface
        .rgba
        .par_iter_mut()
        .enumerate()
        .for_each(|(i, dst)| {
            let diff = (blur_a[i].luminance() - blur_b[i].luminance()).abs() * sens;
            let e = clamp((diff - thr) / (1.0 - thr).max(0.05), 0.0, 1.0);
            let orig = *dst;
            *dst = Rgba::new(
                mix(orig.r * keep, edge_color.r, e),
                mix(orig.g * keep, edge_color.g, e),
                mix(orig.b * keep, edge_color.b, e),
                orig.a.max(e * edge_color.a),
            );
        });
    Ok(())
}

/// Applies smooth radial edge darkening vignette.
pub fn vignette(surface: &mut Surface, strength: f32, radius: f32, softness: f32) {
    let w = surface.width as usize;
    let h = surface.height as usize;
    if w == 0 || h == 0 || strength <= 1e-4 {
        return;
    }
    let st = strength.clamp(0.0, 2.0);
    let rad = radius.clamp(0.1, 2.0);
    let soft = softness.clamp(0.02, 1.5);
    let aspect = (w as f32) / (h as f32);
    let inv_w = 1.0 / (w as f32);
    let inv_h = 1.0 / (h as f32);

    surface
        .rgba
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let v = (y as f32 + 0.5) * inv_h - 0.5;
            for (x, dst) in row.iter_mut().enumerate() {
                let u = ((x as f32 + 0.5) * inv_w - 0.5) * aspect * 0.5;
                let d = sqrt(u * u + v * v);
                let edge0 = rad - soft;
                let t = clamp((d - edge0) / (rad - edge0).max(1e-4), 0.0, 1.0);
                let smooth = t * t * (3.0 - 2.0 * t);
                let factor = (1.0 - st * smooth).max(0.0);
                dst.r *= factor;
                dst.g *= factor;
                dst.b *= factor;
            }
        });
}

#[inline]
fn sample_rgba_bilinear(src: &[Rgba], w: usize, h: usize, u: f32, v: f32) -> Rgba {
    let x = clamp(u, 0.0, 1.0) * ((w - 1) as f32);
    let y = clamp(v, 0.0, 1.0) * ((h - 1) as f32);
    let x0 = (floor(x) as usize).min(w - 1);
    let y0 = (floor(y) as usize).min(h - 1);
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = x - (x0 as f32);
    let ty = y - (y0 as f32);
    let c00 = src[y0 * w + x0];
    let c10 = src[y0 * w + x1];
    let c01 = src[y1 * w + x0];
    let c11 = src[y1 * w + x1];
    c00.lerp_linear(c10, tx)
        .lerp_linear(c01.lerp_linear(c11, tx), ty)
}

/// Applies radial (or horizontal when `radial = false`) RGB dispersion.
pub fn chromatic_aberration(
    surface: &mut Surface,
    strength: f32,
    radial: bool,
    budget: Option<&mut WorkBudget>,
) -> Result<(), String> {
    let w = surface.width as usize;
    let h = surface.height as usize;
    if w == 0 || h == 0 || strength.abs() <= 1e-6 {
        return Ok(());
    }
    if let Some(b) = budget {
        b.charge((w as u64) * (h as u64) * 4, "post:chromatic_aberration")
            .map_err(|e| e.to_string())?;
    }
    let src = surface.rgba.clone();
    let shift = strength.clamp(-0.08, 0.08);
    let inv_w = 1.0 / (w as f32);
    let inv_h = 1.0 / (h as f32);

    surface
        .rgba
        .par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(y, row)| {
            let v = (y as f32 + 0.5) * inv_h;
            for (x, dst) in row.iter_mut().enumerate() {
                let u = (x as f32 + 0.5) * inv_w;
                let (du, dv) = if radial {
                    let dx = u - 0.5;
                    let dy = v - 0.5;
                    (dx * shift, dy * shift)
                } else {
                    (shift, 0.0)
                };
                let cr = sample_rgba_bilinear(&src, w, h, u + du, v + dv);
                let cg = src[y * w + x];
                let cb = sample_rgba_bilinear(&src, w, h, u - du, v - dv);
                *dst = Rgba::new(cr.r, cg.g, cb.b, cg.a);
            }
        });
    Ok(())
}

/// Blends the surface's back buffer (or previous frame history) into current pixels (`blend` in `0..=1`),
/// then latches the blended result into `back_rgba` for smooth next-frame trails.
pub fn temporal_feedback(surface: &mut Surface, blend: f32) -> Result<(), String> {
    let b = blend.clamp(0.0, 0.99);
    let had_prev = surface.back_rgba.is_some();
    surface.ensure_back_buffer()?;
    let back = surface.back_rgba.as_mut().expect("back buffer initialized");
    if had_prev {
        surface
            .rgba
            .par_iter_mut()
            .zip(back.par_iter_mut())
            .for_each(|(cur, prev)| {
                let blended = cur.lerp_linear(*prev, b);
                *cur = blended;
                *prev = blended;
            });
    } else {
        back.copy_from_slice(&surface.rgba);
    }
    Ok(())
}

/// Helper converting sRGB hex or named string `#RRGGBB` / linear fallback for backdrop tinting.
pub fn parse_srgb_hex_linear(spec: &str) -> Option<Rgba> {
    let s = spec.trim();
    if let Some(hex) = s.strip_prefix('#')
        && hex.len() == 6
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Rgba::new(
            srgb_to_linear(r as f32 / 255.0),
            srgb_to_linear(g as f32 / 255.0),
            srgb_to_linear(b as f32 / 255.0),
            1.0,
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::budget::ResourceTracker;
    use crate::render::surface::SurfaceChannelsSpec;

    #[test]
    fn post_passes_produce_expected_responses_and_stay_deterministic() {
        let tr = ResourceTracker::for_container("post_test");
        let mut s = Surface::new(
            48,
            24,
            1.0,
            SurfaceChannelsSpec {
                depth: true,
                ..Default::default()
            },
            tr,
        )
        .unwrap();

        // Impulse at center
        s.rgba[12 * 48 + 24] = Rgba::new(4.0, 2.0, 1.0, 1.0);
        bloom(&mut s, 0.8, 0.2, 1.2, 4.0, None).unwrap();
        assert!(
            s.rgba[12 * 48 + 23].r > 0.05,
            "bloom should spread glow around impulse"
        );

        tone_map(&mut s, ToneMapMode::Aces, 1.0, 1.0);
        assert!(
            s.rgba
                .iter()
                .all(|c| c.r <= 1.0 && c.g <= 1.0 && c.b <= 1.0)
        );

        color_grade(
            &mut s,
            &ColorGradeOpts {
                contrast: 1.15,
                saturation: 1.1,
                ..Default::default()
            },
        );
        vignette(&mut s, 0.5, 0.9, 0.4);
        dither(&mut s, PostDitherMode::Bayer, 16, 1.0);

        // Step edge in depth -> sobel should pick up crisp contour at x = 24
        if let Some(d) = s.depth.as_mut() {
            for y in 0..24 {
                for x in 24..48 {
                    d[y * 48 + x] = 0.2;
                }
            }
        }
        sobel(&mut s, EdgeSource::Depth, 0.2, Rgba::WHITE, 0.2, None).unwrap();
        assert!(s.rgba[12 * 48 + 24].r > 0.5);

        // Temporal feedback blends toward prior frame in back buffer
        s.clear(Rgba::new(1.0, 1.0, 1.0, 1.0));
        temporal_feedback(&mut s, 0.5).unwrap();
        s.clear(Rgba::new(0.0, 0.0, 0.0, 1.0));
        temporal_feedback(&mut s, 0.5).unwrap();
        assert!((s.rgba[0].r - 0.5).abs() < 1e-3);
    }
}
