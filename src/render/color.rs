//! Deterministic color space conversions (Linear RGBA, sRGB, OKLab, OKLCH, HSV)
//! and multi-stop OKLab color ramps using `libm`.

use crate::render::math::{atan2, cbrt, clamp, cos, floor, mix, pow, sin, sqrt};

/// Linear RGBA pixel color (`r, g, b` may exceed `1.0` for HDR before tone mapping).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };

    #[inline]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    #[inline]
    pub fn from_srgb_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::new(
            srgb_to_linear(r as f32 / 255.0),
            srgb_to_linear(g as f32 / 255.0),
            srgb_to_linear(b as f32 / 255.0),
            a as f32 / 255.0,
        )
    }

    #[inline]
    pub fn to_srgb_u8(self) -> (u8, u8, u8) {
        let r = (linear_to_srgb(self.r.clamp(0.0, 1.0)) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        let g = (linear_to_srgb(self.g.clamp(0.0, 1.0)) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        let b = (linear_to_srgb(self.b.clamp(0.0, 1.0)) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        (r, g, b)
    }

    pub fn from_hex(raw: &str) -> Option<Self> {
        let s = raw.trim().strip_prefix('#')?;
        match s.len() {
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::from_srgb_u8(r, g, b, 255))
            }
            8 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                let a = u8::from_str_radix(&s[6..8], 16).ok()?;
                Some(Self::from_srgb_u8(r, g, b, a))
            }
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        let (r, g, b) = self.to_srgb_u8();
        format!("#{r:02X}{g:02X}{b:02X}")
    }

    #[inline]
    pub fn luminance(self) -> f32 {
        (0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b).max(0.0)
    }

    #[inline]
    pub fn contrast_ratio(self, other: Self) -> f32 {
        let l1 = self.luminance();
        let l2 = other.luminance();
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[inline]
    pub fn lerp_linear(self, other: Self, t: f32) -> Self {
        let u = clamp(t, 0.0, 1.0);
        Self::new(
            mix(self.r, other.r, u),
            mix(self.g, other.g, u),
            mix(self.b, other.b, u),
            mix(self.a, other.a, u),
        )
    }

    #[inline]
    pub fn mix_oklab(self, other: Self, t: f32) -> Self {
        let u = clamp(t, 0.0, 1.0);
        let a = Oklab::from_linear(self);
        let b = Oklab::from_linear(other);
        a.lerp(b, u).to_linear()
    }
}

#[inline]
pub fn srgb_to_linear(c: f32) -> f32 {
    if !c.is_finite() {
        return 0.0;
    }
    if c <= 0.04045 {
        c / 12.92
    } else {
        pow((c + 0.055) / 1.055, 2.4)
    }
}

#[inline]
pub fn linear_to_srgb(c: f32) -> f32 {
    if !c.is_finite() || c <= 0.0 {
        return 0.0;
    }
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * pow(c, 1.0 / 2.4) - 0.055
    }
}

/// Perceptual OKLab color space with preserved linear alpha.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Oklab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
    pub alpha: f32,
}

impl Oklab {
    #[inline]
    pub const fn new(l: f32, a: f32, b: f32, alpha: f32) -> Self {
        Self { l, a, b, alpha }
    }

    #[inline]
    pub fn from_linear(c: Rgba) -> Self {
        let r = c.r.max(0.0);
        let g = c.g.max(0.0);
        let b = c.b.max(0.0);
        let l = 0.41222146 * r + 0.53633255 * g + 0.051445995 * b;
        let m = 0.2119035 * r + 0.6806995 * g + 0.10739696 * b;
        let s = 0.08830246 * r + 0.28171885 * g + 0.6299787 * b;
        let l_ = cbrt(l);
        let m_ = cbrt(m);
        let s_ = cbrt(s);
        Self {
            l: 0.21045426 * l_ + 0.7936178 * m_ - 0.004072047 * s_,
            a: 1.9779985 * l_ - 2.4285922 * m_ + 0.4505937 * s_,
            b: 0.025904037 * l_ + 0.78277177 * m_ - 0.80867577 * s_,
            alpha: c.a,
        }
    }

    #[inline]
    pub fn to_linear(self) -> Rgba {
        let l_ = self.l + 0.39633778 * self.a + 0.21580376 * self.b;
        let m_ = self.l - 0.105561346 * self.a - 0.06385417 * self.b;
        let s_ = self.l - 0.08948418 * self.a - 1.2914855 * self.b;
        let l = l_ * l_ * l_;
        let m = m_ * m_ * m_;
        let s = s_ * s_ * s_;
        Rgba::new(
            (4.0767417 * l - 3.3077116 * m + 0.23096994 * s).max(0.0),
            (-1.268438 * l + 2.6097574 * m - 0.34131938 * s).max(0.0),
            (-0.0041960863 * l - 0.7034186 * m + 1.7076147 * s).max(0.0),
            self.alpha,
        )
    }

    #[inline]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let u = clamp(t, 0.0, 1.0);
        Self {
            l: mix(self.l, other.l, u),
            a: mix(self.a, other.a, u),
            b: mix(self.b, other.b, u),
            alpha: mix(self.alpha, other.alpha, u),
        }
    }

    #[inline]
    pub fn perceptual_dist_sq(self, other: Self) -> f32 {
        let dl = self.l - other.l;
        let da = self.a - other.a;
        let db = self.b - other.b;
        dl * dl + da * da + db * db
    }
}

/// Cylindrical OKLCH color space (`h` in radians `[0, 2π)`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Oklch {
    pub l: f32,
    pub c: f32,
    pub h: f32,
    pub alpha: f32,
}

impl Oklch {
    #[inline]
    pub const fn new(l: f32, c: f32, h: f32, alpha: f32) -> Self {
        Self { l, c, h, alpha }
    }

    #[inline]
    pub fn from_oklab(lab: Oklab) -> Self {
        let c = sqrt(lab.a * lab.a + lab.b * lab.b);
        let h = atan2(lab.b, lab.a);
        Self {
            l: lab.l,
            c,
            h,
            alpha: lab.alpha,
        }
    }

    #[inline]
    pub fn to_oklab(self) -> Oklab {
        Oklab::new(
            self.l,
            self.c * cos(self.h),
            self.c * sin(self.h),
            self.alpha,
        )
    }
}

/// Converts HSV (`h` in `[0, 1]` wrapping, `s, v` in `[0, 1]`) to linear `Rgba`.
pub fn hsv_to_linear_rgba(h: f32, s: f32, v: f32, a: f32) -> Rgba {
    let h = h - floor(h);
    let s = clamp(s, 0.0, 1.0);
    let v = clamp(v, 0.0, 1.0);
    let i = floor(h * 6.0) as i32;
    let f = h * 6.0 - (i as f32);
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (sr, sg, sb) = match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Rgba::new(
        srgb_to_linear(sr),
        srgb_to_linear(sg),
        srgb_to_linear(sb),
        clamp(a, 0.0, 1.0),
    )
}

pub fn linear_rgba_to_hsv(c: Rgba) -> (f32, f32, f32) {
    let r = linear_to_srgb(c.r.clamp(0.0, 1.0));
    let g = linear_to_srgb(c.g.clamp(0.0, 1.0));
    let b = linear_to_srgb(c.b.clamp(0.0, 1.0));
    let max_c = r.max(g).max(b);
    let min_c = r.min(g).min(b);
    let delta = max_c - min_c;
    let h = if delta <= 1e-7 {
        0.0
    } else if max_c == r {
        let mut x = (g - b) / delta;
        if x < 0.0 {
            x += 6.0;
        }
        x / 6.0
    } else if max_c == g {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    let s = if max_c <= 1e-7 { 0.0 } else { delta / max_c };
    (h, s, max_c)
}

/// Multi-stop perceptual gradient interpolated in OKLab.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorRamp {
    stops: Vec<(f32, Oklab)>,
}

impl ColorRamp {
    pub fn new(mut stops: Vec<(f32, Rgba)>) -> Result<Self, String> {
        if stops.is_empty() {
            return Err("ColorRamp requires at least 1 stop".into());
        }
        for (t, c) in &stops {
            if !t.is_finite()
                || !c.r.is_finite()
                || !c.g.is_finite()
                || !c.b.is_finite()
                || !c.a.is_finite()
            {
                return Err("ColorRamp stops cannot contain NaN or infinity".into());
            }
        }
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mapped = stops
            .into_iter()
            .map(|(t, c)| (clamp(t, 0.0, 1.0), Oklab::from_linear(c)))
            .collect();
        Ok(Self { stops: mapped })
    }

    pub fn sample(&self, t: f32) -> Rgba {
        let u = clamp(t, 0.0, 1.0);
        if self.stops.len() == 1 || u <= self.stops[0].0 {
            return self.stops[0].1.to_linear();
        }
        let last = self.stops.len() - 1;
        if u >= self.stops[last].0 {
            return self.stops[last].1.to_linear();
        }
        for w in self.stops.windows(2) {
            let (t0, c0) = w[0];
            let (t1, c1) = w[1];
            if u >= t0 && u <= t1 {
                let span = (t1 - t0).max(1e-7);
                return c0.lerp(c1, (u - t0) / span).to_linear();
            }
        }
        self.stops[last].1.to_linear()
    }

    pub fn len(&self) -> usize {
        self.stops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.stops.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_linear_and_oklab_roundtrip_preserve_accuracy() {
        for (r, g, b) in [(255, 255, 255), (0, 0, 0), (86, 216, 242), (247, 168, 196)] {
            let lin = Rgba::from_srgb_u8(r, g, b, 255);
            let back = Oklab::from_linear(lin).to_linear().to_srgb_u8();
            assert!((back.0 as i32 - r as i32).abs() <= 1);
            assert!((back.1 as i32 - g as i32).abs() <= 1);
            assert!((back.2 as i32 - b as i32).abs() <= 1);
        }
    }

    #[test]
    fn contrast_ratio_white_on_black_is_21() {
        let cr = Rgba::WHITE.contrast_ratio(Rgba::BLACK);
        assert!((cr - 21.0).abs() < 0.05);
    }

    #[test]
    fn oklab_ramp_interpolates_midpoints_smoothly() {
        let ramp = ColorRamp::new(vec![
            (0.0, Rgba::from_hex("#000000").unwrap()),
            (1.0, Rgba::from_hex("#FFFFFF").unwrap()),
        ])
        .unwrap();
        let mid = ramp.sample(0.5);
        assert!(mid.luminance() > 0.1 && mid.luminance() < 0.35);
    }
}
