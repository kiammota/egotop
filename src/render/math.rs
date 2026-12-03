//! Deterministic linear algebra and scalar math backed by pure-Rust `libm`.

use core::ops::{Add, Div, Mul, Neg, Sub};

#[inline]
pub fn sin(x: f32) -> f32 {
    libm::sinf(x)
}

#[inline]
pub fn cos(x: f32) -> f32 {
    libm::cosf(x)
}

#[inline]
pub fn tan(x: f32) -> f32 {
    libm::tanf(x)
}

#[inline]
pub fn asin(x: f32) -> f32 {
    libm::asinf(x.clamp(-1.0, 1.0))
}

#[inline]
pub fn acos(x: f32) -> f32 {
    libm::acosf(x.clamp(-1.0, 1.0))
}

#[inline]
pub fn atan(x: f32) -> f32 {
    libm::atanf(x)
}

#[inline]
pub fn atan2(y: f32, x: f32) -> f32 {
    libm::atan2f(y, x)
}

#[inline]
pub fn exp(x: f32) -> f32 {
    libm::expf(x)
}

#[inline]
pub fn log(x: f32) -> f32 {
    libm::logf(x.max(1e-30))
}

#[inline]
pub fn pow(x: f32, y: f32) -> f32 {
    if x == 0.0 && y <= 0.0 {
        return 0.0;
    }
    libm::powf(x, y)
}

#[inline]
pub fn sqrt(x: f32) -> f32 {
    if x <= 0.0 { 0.0 } else { libm::sqrtf(x) }
}

#[inline]
pub fn cbrt(x: f32) -> f32 {
    libm::cbrtf(x)
}

#[inline]
pub fn floor(x: f32) -> f32 {
    libm::floorf(x)
}

#[inline]
pub fn ceil(x: f32) -> f32 {
    libm::ceilf(x)
}

#[inline]
pub fn fract(x: f32) -> f32 {
    x - floor(x)
}

#[inline]
pub fn fmod(a: f32, b: f32) -> f32 {
    if b.abs() < 1e-30 {
        0.0
    } else {
        a - floor(a / b) * b
    }
}

#[inline]
pub fn clamp(x: f32, lo: f32, hi: f32) -> f32 {
    let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    x.clamp(a, b)
}

#[inline]
pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
pub fn step(edge: f32, x: f32) -> f32 {
    if x < edge { 0.0 } else { 1.0 }
}

#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub fn finite_or(x: f32, fallback: f32) -> f32 {
    if x.is_finite() { x } else { fallback }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
    pub const ONE: Self = Self { x: 1.0, y: 1.0 };

    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn dot(self, rhs: Self) -> f32 {
        self.x * rhs.x + self.y * rhs.y
    }

    #[inline]
    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f32 {
        sqrt(self.length_sq())
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let len = self.length();
        if len > 1e-12 { self / len } else { Self::ZERO }
    }

    #[inline]
    pub fn lerp(self, rhs: Self, t: f32) -> Self {
        Self::new(mix(self.x, rhs.x, t), mix(self.y, rhs.y, t))
    }

    #[inline]
    pub fn clamp_comp(self, lo: f32, hi: f32) -> Self {
        Self::new(clamp(self.x, lo, hi), clamp(self.y, lo, hi))
    }

    #[inline]
    pub fn min_comp(self, rhs: Self) -> Self {
        Self::new(self.x.min(rhs.x), self.y.min(rhs.y))
    }

    #[inline]
    pub fn max_comp(self, rhs: Self) -> Self {
        Self::new(self.x.max(rhs.x), self.y.max(rhs.y))
    }

    #[inline]
    pub fn perp(self) -> Self {
        Self::new(-self.y, self.x)
    }

    #[inline]
    pub fn reflect(self, n: Self) -> Self {
        self - n * (2.0 * self.dot(n))
    }
}

impl Add for Vec2 {
    type Output = Self;
    #[inline]
    fn add(self, r: Self) -> Self {
        Self::new(self.x + r.x, self.y + r.y)
    }
}
impl Sub for Vec2 {
    type Output = Self;
    #[inline]
    fn sub(self, r: Self) -> Self {
        Self::new(self.x - r.x, self.y - r.y)
    }
}
impl Mul for Vec2 {
    type Output = Self;
    #[inline]
    fn mul(self, r: Self) -> Self {
        Self::new(self.x * r.x, self.y * r.y)
    }
}
impl Mul<f32> for Vec2 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s)
    }
}
impl Div for Vec2 {
    type Output = Self;
    #[inline]
    fn div(self, r: Self) -> Self {
        Self::new(self.x / r.x, self.y / r.y)
    }
}
impl Div<f32> for Vec2 {
    type Output = Self;
    #[inline]
    fn div(self, s: f32) -> Self {
        Self::new(self.x / s, self.y / s)
    }
}
impl Neg for Vec2 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub const ONE: Self = Self {
        x: 1.0,
        y: 1.0,
        z: 1.0,
    };
    pub const UP: Self = Self {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub const fn xy(self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }

    #[inline]
    pub const fn extend(self, w: f32) -> Vec4 {
        Vec4::new(self.x, self.y, self.z, w)
    }

    #[inline]
    pub fn dot(self, r: Self) -> f32 {
        self.x * r.x + self.y * r.y + self.z * r.z
    }

    #[inline]
    pub fn cross(self, r: Self) -> Self {
        Self::new(
            self.y * r.z - self.z * r.y,
            self.z * r.x - self.x * r.z,
            self.x * r.y - self.y * r.x,
        )
    }

    #[inline]
    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f32 {
        sqrt(self.length_sq())
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let len = self.length();
        if len > 1e-12 { self / len } else { Self::ZERO }
    }

    #[inline]
    pub fn lerp(self, r: Self, t: f32) -> Self {
        Self::new(
            mix(self.x, r.x, t),
            mix(self.y, r.y, t),
            mix(self.z, r.z, t),
        )
    }

    #[inline]
    pub fn clamp_comp(self, lo: f32, hi: f32) -> Self {
        Self::new(
            clamp(self.x, lo, hi),
            clamp(self.y, lo, hi),
            clamp(self.z, lo, hi),
        )
    }

    #[inline]
    pub fn min_comp(self, r: Self) -> Self {
        Self::new(self.x.min(r.x), self.y.min(r.y), self.z.min(r.z))
    }

    #[inline]
    pub fn max_comp(self, r: Self) -> Self {
        Self::new(self.x.max(r.x), self.y.max(r.y), self.z.max(r.z))
    }

    #[inline]
    pub fn reflect(self, n: Self) -> Self {
        self - n * (2.0 * self.dot(n))
    }
}

impl Add for Vec3 {
    type Output = Self;
    #[inline]
    fn add(self, r: Self) -> Self {
        Self::new(self.x + r.x, self.y + r.y, self.z + r.z)
    }
}
impl Sub for Vec3 {
    type Output = Self;
    #[inline]
    fn sub(self, r: Self) -> Self {
        Self::new(self.x - r.x, self.y - r.y, self.z - r.z)
    }
}
impl Mul for Vec3 {
    type Output = Self;
    #[inline]
    fn mul(self, r: Self) -> Self {
        Self::new(self.x * r.x, self.y * r.y, self.z * r.z)
    }
}
impl Mul<f32> for Vec3 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
}
impl Div for Vec3 {
    type Output = Self;
    #[inline]
    fn div(self, r: Self) -> Self {
        Self::new(self.x / r.x, self.y / r.y, self.z / r.z)
    }
}
impl Div<f32> for Vec3 {
    type Output = Self;
    #[inline]
    fn div(self, s: f32) -> Self {
        Self::new(self.x / s, self.y / s, self.z / s)
    }
}
impl Neg for Vec3 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec4 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Vec4 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    };

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }

    #[inline]
    pub const fn xyz(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }

    #[inline]
    pub fn dot(self, r: Self) -> f32 {
        self.x * r.x + self.y * r.y + self.z * r.z + self.w * r.w
    }

    #[inline]
    pub fn length(self) -> f32 {
        sqrt(self.dot(self))
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let len = self.length();
        if len > 1e-12 { self / len } else { Self::ZERO }
    }

    #[inline]
    pub fn lerp(self, r: Self, t: f32) -> Self {
        Self::new(
            mix(self.x, r.x, t),
            mix(self.y, r.y, t),
            mix(self.z, r.z, t),
            mix(self.w, r.w, t),
        )
    }

    #[inline]
    pub fn clamp_comp(self, lo: f32, hi: f32) -> Self {
        Self::new(
            clamp(self.x, lo, hi),
            clamp(self.y, lo, hi),
            clamp(self.z, lo, hi),
            clamp(self.w, lo, hi),
        )
    }
}

impl Add for Vec4 {
    type Output = Self;
    #[inline]
    fn add(self, r: Self) -> Self {
        Self::new(self.x + r.x, self.y + r.y, self.z + r.z, self.w + r.w)
    }
}
impl Sub for Vec4 {
    type Output = Self;
    #[inline]
    fn sub(self, r: Self) -> Self {
        Self::new(self.x - r.x, self.y - r.y, self.z - r.z, self.w - r.w)
    }
}
impl Mul for Vec4 {
    type Output = Self;
    #[inline]
    fn mul(self, r: Self) -> Self {
        Self::new(self.x * r.x, self.y * r.y, self.z * r.z, self.w * r.w)
    }
}
impl Mul<f32> for Vec4 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s, self.w * s)
    }
}
impl Div for Vec4 {
    type Output = Self;
    #[inline]
    fn div(self, r: Self) -> Self {
        Self::new(self.x / r.x, self.y / r.y, self.z / r.z, self.w / r.w)
    }
}
impl Div<f32> for Vec4 {
    type Output = Self;
    #[inline]
    fn div(self, s: f32) -> Self {
        Self::new(self.x / s, self.y / s, self.z / s, self.w / s)
    }
}
impl Neg for Vec4 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z, -self.w)
    }
}

/// Column-major 3x3 matrix (`cols[col][row]`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat3 {
    pub cols: [[f32; 3]; 3],
}

impl Default for Mat3 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat3 {
    pub const IDENTITY: Self = Self {
        cols: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };

    #[inline]
    pub const fn from_cols(c0: Vec3, c1: Vec3, c2: Vec3) -> Self {
        Self {
            cols: [[c0.x, c0.y, c0.z], [c1.x, c1.y, c1.z], [c2.x, c2.y, c2.z]],
        }
    }

    #[inline]
    pub fn mul_vec3(self, v: Vec3) -> Vec3 {
        Vec3::new(
            self.cols[0][0] * v.x + self.cols[1][0] * v.y + self.cols[2][0] * v.z,
            self.cols[0][1] * v.x + self.cols[1][1] * v.y + self.cols[2][1] * v.z,
            self.cols[0][2] * v.x + self.cols[1][2] * v.y + self.cols[2][2] * v.z,
        )
    }

    #[inline]
    pub fn mul_mat3(self, r: Self) -> Self {
        let mut out = [[0.0f32; 3]; 3];
        for (c, col_out) in out.iter_mut().enumerate() {
            let v = self.mul_vec3(Vec3::new(r.cols[c][0], r.cols[c][1], r.cols[c][2]));
            *col_out = [v.x, v.y, v.z];
        }
        Self { cols: out }
    }

    #[inline]
    pub fn transpose(self) -> Self {
        Self {
            cols: [
                [self.cols[0][0], self.cols[1][0], self.cols[2][0]],
                [self.cols[0][1], self.cols[1][1], self.cols[2][1]],
                [self.cols[0][2], self.cols[1][2], self.cols[2][2]],
            ],
        }
    }

    #[inline]
    pub fn determinant(self) -> f32 {
        let a = self.cols[0];
        let b = self.cols[1];
        let c = self.cols[2];
        a[0] * (b[1] * c[2] - b[2] * c[1]) - b[0] * (a[1] * c[2] - a[2] * c[1])
            + c[0] * (a[1] * b[2] - a[2] * b[1])
    }
}

/// Column-major 4x4 homogeneous transform matrix (`cols[col][row]`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat4 {
    pub cols: [[f32; 4]; 4],
}

impl Default for Mat4 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mat4 {
    pub const IDENTITY: Self = Self {
        cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    };

    #[inline]
    pub const fn from_cols(c0: Vec4, c1: Vec4, c2: Vec4, c3: Vec4) -> Self {
        Self {
            cols: [
                [c0.x, c0.y, c0.z, c0.w],
                [c1.x, c1.y, c1.z, c1.w],
                [c2.x, c2.y, c2.z, c2.w],
                [c3.x, c3.y, c3.z, c3.w],
            ],
        }
    }

    #[inline]
    pub fn translation(x: f32, y: f32, z: f32) -> Self {
        Self {
            cols: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [x, y, z, 1.0],
            ],
        }
    }

    #[inline]
    pub fn scale(x: f32, y: f32, z: f32) -> Self {
        Self {
            cols: [
                [x, 0.0, 0.0, 0.0],
                [0.0, y, 0.0, 0.0],
                [0.0, 0.0, z, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    #[inline]
    pub fn rotation_x(rad: f32) -> Self {
        let (s, c) = (sin(rad), cos(rad));
        Self {
            cols: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, c, s, 0.0],
                [0.0, -s, c, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    #[inline]
    pub fn rotation_y(rad: f32) -> Self {
        let (s, c) = (sin(rad), cos(rad));
        Self {
            cols: [
                [c, 0.0, -s, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [s, 0.0, c, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    #[inline]
    pub fn rotation_z(rad: f32) -> Self {
        let (s, c) = (sin(rad), cos(rad));
        Self {
            cols: [
                [c, s, 0.0, 0.0],
                [-s, c, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }

    #[inline]
    pub fn rotation_axis(axis: Vec3, rad: f32) -> Self {
        Quat::from_axis_angle(axis, rad).to_mat4()
    }

    #[inline]
    pub fn perspective(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Self {
        let safe_aspect = if aspect.abs() > 1e-6 { aspect } else { 1.0 };
        let half_fov = (fov_y_rad * 0.5).clamp(0.01, core::f32::consts::FRAC_PI_2 - 0.01);
        let f = 1.0 / tan(half_fov);
        let n = near.max(1e-4);
        let fa = far.max(n + 1e-3);
        let inv_nf = 1.0 / (n - fa);
        Self {
            cols: [
                [f / safe_aspect, 0.0, 0.0, 0.0],
                [0.0, f, 0.0, 0.0],
                [0.0, 0.0, (fa + n) * inv_nf, -1.0],
                [0.0, 0.0, (2.0 * fa * n) * inv_nf, 0.0],
            ],
        }
    }

    #[inline]
    pub fn ortho(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Self {
        let rl = (right - left).abs().max(1e-6).copysign(right - left);
        let tb = (top - bottom).abs().max(1e-6).copysign(top - bottom);
        let fn_ = (far - near).abs().max(1e-6).copysign(far - near);
        Self {
            cols: [
                [2.0 / rl, 0.0, 0.0, 0.0],
                [0.0, 2.0 / tb, 0.0, 0.0],
                [0.0, 0.0, -2.0 / fn_, 0.0],
                [
                    -(right + left) / rl,
                    -(top + bottom) / tb,
                    -(far + near) / fn_,
                    1.0,
                ],
            ],
        }
    }

    #[inline]
    pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Self {
        let f = (target - eye).normalize();
        let up_n = if up.cross(f).length_sq() > 1e-10 {
            up.normalize()
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let s = f.cross(up_n).normalize();
        let u = s.cross(f);
        Self {
            cols: [
                [s.x, u.x, -f.x, 0.0],
                [s.y, u.y, -f.y, 0.0],
                [s.z, u.z, -f.z, 0.0],
                [-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0],
            ],
        }
    }

    #[inline]
    pub fn mul_vec4(self, v: Vec4) -> Vec4 {
        Vec4::new(
            self.cols[0][0] * v.x
                + self.cols[1][0] * v.y
                + self.cols[2][0] * v.z
                + self.cols[3][0] * v.w,
            self.cols[0][1] * v.x
                + self.cols[1][1] * v.y
                + self.cols[2][1] * v.z
                + self.cols[3][1] * v.w,
            self.cols[0][2] * v.x
                + self.cols[1][2] * v.y
                + self.cols[2][2] * v.z
                + self.cols[3][2] * v.w,
            self.cols[0][3] * v.x
                + self.cols[1][3] * v.y
                + self.cols[2][3] * v.z
                + self.cols[3][3] * v.w,
        )
    }

    #[inline]
    pub fn transform_point(self, p: Vec3) -> Vec3 {
        let v = self.mul_vec4(p.extend(1.0));
        if v.w.abs() > 1e-12 {
            v.xyz() / v.w
        } else {
            v.xyz()
        }
    }

    #[inline]
    pub fn transform_vector(self, v: Vec3) -> Vec3 {
        self.mul_vec4(v.extend(0.0)).xyz()
    }

    #[inline]
    pub fn mul_mat4(self, r: Self) -> Self {
        let mut out = [[0.0f32; 4]; 4];
        for (c, col_out) in out.iter_mut().enumerate() {
            let v = self.mul_vec4(Vec4::new(
                r.cols[c][0],
                r.cols[c][1],
                r.cols[c][2],
                r.cols[c][3],
            ));
            *col_out = [v.x, v.y, v.z, v.w];
        }
        Self { cols: out }
    }

    #[inline]
    pub fn transpose(self) -> Self {
        Self {
            cols: [
                [
                    self.cols[0][0],
                    self.cols[1][0],
                    self.cols[2][0],
                    self.cols[3][0],
                ],
                [
                    self.cols[0][1],
                    self.cols[1][1],
                    self.cols[2][1],
                    self.cols[3][1],
                ],
                [
                    self.cols[0][2],
                    self.cols[1][2],
                    self.cols[2][2],
                    self.cols[3][2],
                ],
                [
                    self.cols[0][3],
                    self.cols[1][3],
                    self.cols[2][3],
                    self.cols[3][3],
                ],
            ],
        }
    }

    #[inline]
    pub fn upper_mat3(self) -> Mat3 {
        Mat3 {
            cols: [
                [self.cols[0][0], self.cols[0][1], self.cols[0][2]],
                [self.cols[1][0], self.cols[1][1], self.cols[1][2]],
                [self.cols[2][0], self.cols[2][1], self.cols[2][2]],
            ],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quat {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quat {
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Self {
        Self { x, y, z, w }
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let len = sqrt(self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w);
        if len > 1e-12 {
            Self::new(self.x / len, self.y / len, self.z / len, self.w / len)
        } else {
            Self::IDENTITY
        }
    }

    #[inline]
    pub fn from_axis_angle(axis: Vec3, rad: f32) -> Self {
        let n = axis.normalize();
        if n.length_sq() < 1e-12 {
            return Self::IDENTITY;
        }
        let half = rad * 0.5;
        let s = sin(half);
        Self::new(n.x * s, n.y * s, n.z * s, cos(half)).normalize()
    }

    #[inline]
    pub fn mul_quat(self, r: Self) -> Self {
        Self::new(
            self.w * r.x + self.x * r.w + self.y * r.z - self.z * r.y,
            self.w * r.y - self.x * r.z + self.y * r.w + self.z * r.x,
            self.w * r.z + self.x * r.y - self.y * r.x + self.z * r.w,
            self.w * r.w - self.x * r.x - self.y * r.y - self.z * r.z,
        )
    }

    #[inline]
    pub fn rotate_vec3(self, v: Vec3) -> Vec3 {
        let qv = Vec3::new(self.x, self.y, self.z);
        let t = qv.cross(v) * 2.0;
        v + t * self.w + qv.cross(t)
    }

    #[inline]
    pub fn slerp(self, mut rhs: Self, t: f32) -> Self {
        let a = self.normalize();
        rhs = rhs.normalize();
        let mut dot = a.x * rhs.x + a.y * rhs.y + a.z * rhs.z + a.w * rhs.w;
        if dot < 0.0 {
            rhs = Self::new(-rhs.x, -rhs.y, -rhs.z, -rhs.w);
            dot = -dot;
        }
        let u = clamp(t, 0.0, 1.0);
        if dot > 0.9995 {
            return Self::new(
                mix(a.x, rhs.x, u),
                mix(a.y, rhs.y, u),
                mix(a.z, rhs.z, u),
                mix(a.w, rhs.w, u),
            )
            .normalize();
        }
        let theta0 = acos(dot);
        let theta = theta0 * u;
        let sin_theta = sin(theta);
        let sin_theta0 = sin(theta0);
        let s0 = cos(theta) - dot * sin_theta / sin_theta0;
        let s1 = sin_theta / sin_theta0;
        Self::new(
            a.x * s0 + rhs.x * s1,
            a.y * s0 + rhs.y * s1,
            a.z * s0 + rhs.z * s1,
            a.w * s0 + rhs.w * s1,
        )
        .normalize()
    }

    #[inline]
    pub fn to_mat4(self) -> Mat4 {
        let q = self.normalize();
        let (x, y, z, w) = (q.x, q.y, q.z, q.w);
        let x2 = x + x;
        let y2 = y + y;
        let z2 = z + z;
        let xx = x * x2;
        let xy = x * y2;
        let xz = x * z2;
        let yy = y * y2;
        let yz = y * z2;
        let zz = z * z2;
        let wx = w * x2;
        let wy = w * y2;
        let wz = w * z2;
        Mat4 {
            cols: [
                [1.0 - (yy + zz), xy + wz, xz - wy, 0.0],
                [xy - wz, 1.0 - (xx + zz), yz + wx, 0.0],
                [xz + wy, yz - wx, 1.0 - (xx + yy), 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_matrix_and_quat_transforms_match_analytic_expectations() {
        let a = Vec3::new(1.0, 0.0, 0.0);
        let b = Vec3::new(0.0, 1.0, 0.0);
        assert_eq!(a.cross(b), Vec3::new(0.0, 0.0, 1.0));
        assert!((a.dot(b)).abs() < 1e-6);

        let rot = Mat4::rotation_y(core::f32::consts::FRAC_PI_2);
        let rotated = rot.transform_vector(Vec3::new(0.0, 0.0, 1.0));
        assert!((rotated.x - 1.0).abs() < 1e-5);
        assert!(rotated.z.abs() < 1e-5);

        let q = Quat::from_axis_angle(Vec3::UP, core::f32::consts::FRAC_PI_2);
        let qv = q.rotate_vec3(Vec3::new(0.0, 0.0, 1.0));
        assert!((qv.x - 1.0).abs() < 1e-5);
        assert!(qv.z.abs() < 1e-5);
    }

    #[test]
    fn perspective_look_at_projects_target_near_center() {
        let view = Mat4::look_at(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::UP);
        let proj = Mat4::perspective(core::f32::consts::FRAC_PI_3, 1.0, 0.1, 100.0);
        let clip = proj.mul_vec4(view.mul_vec4(Vec3::ZERO.extend(1.0)));
        assert!((clip.x / clip.w).abs() < 1e-6);
        assert!((clip.y / clip.w).abs() < 1e-6);
        assert!(clip.z / clip.w > 0.0 && clip.z / clip.w < 1.0);
    }
}
