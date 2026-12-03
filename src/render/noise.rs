//! Seeded PCG32 pseudo-random generator and deterministic multi-dimensional noise
//! (value, gradient/Perlin, simplex, fBm, curl) implemented strictly with integer hashing and `libm`.

use crate::render::math::{Vec2, Vec3, clamp, floor, mix, sqrt};

pub const MAX_FBM_OCTAVES: u32 = 12;

/// Deterministic PCG-XSH-RR 32-bit PRNG (64-bit state, fixed odd increment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcg32 {
    state: u64,
    inc: u64,
}

impl Pcg32 {
    pub fn seed(seed: u64) -> Self {
        Self::with_stream(seed, 1)
    }

    pub fn with_stream(seed: u64, stream: u64) -> Self {
        let inc = (stream << 1) | 1;
        let mut rng = Self { state: 0, inc };
        let _ = rng.next_u32();
        rng.state = rng.state.wrapping_add(seed);
        let _ = rng.next_u32();
        rng
    }

    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        let oldstate = self.state;
        self.state = oldstate
            .wrapping_mul(6364136223846793005)
            .wrapping_add(self.inc);
        let xorshifted = (((oldstate >> 18) ^ oldstate) >> 27) as u32;
        let rot = (oldstate >> 59) as u32;
        xorshifted.rotate_right(rot)
    }

    #[inline]
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16777216.0)
    }

    #[inline]
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
        a + (b - a) * self.next_f32()
    }

    #[inline]
    pub fn int(&mut self, lo: i64, hi: i64) -> i64 {
        let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
        let span = (b as i128 - a as i128 + 1) as u128;
        let r = (((self.next_u32() as u64) << 32) | self.next_u32() as u64) as u128;
        (a as i128 + (r % span) as i128) as i64
    }

    #[inline]
    pub fn vec2(&mut self) -> Vec2 {
        Vec2::new(self.next_f32(), self.next_f32())
    }

    #[inline]
    pub fn vec3(&mut self) -> Vec3 {
        Vec3::new(self.next_f32(), self.next_f32(), self.next_f32())
    }

    #[inline]
    pub fn fork(&self, salt: u64) -> Self {
        let mixed = splitmix64(self.state ^ salt);
        Self::seed(mixed)
    }
}

#[inline]
pub fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

#[inline]
pub fn hash_u32_3d(ix: i32, iy: i32, iz: i32, seed: u32) -> u32 {
    let mut h = (ix as u32).wrapping_mul(0x27d4_eb2d);
    h ^= (iy as u32).wrapping_mul(0x1656_67b1);
    h ^= (iz as u32).wrapping_mul(0x9e37_79b1);
    h ^= seed.wrapping_mul(0x85eb_ca77);
    h ^= h >> 15;
    h = h.wrapping_mul(0xc2b2_ae3d);
    h ^= h >> 16;
    h
}

#[inline]
pub fn hash_01(ix: i32, iy: i32, iz: i32, seed: u32) -> f32 {
    (hash_u32_3d(ix, iy, iz, seed) >> 8) as f32 * (1.0 / 16777216.0)
}

#[inline]
fn quintic(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Deterministic 3D value noise in `[0.0, 1.0]`.
pub fn value_noise_3d(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    let ix = floor(x) as i32;
    let iy = floor(y) as i32;
    let iz = floor(z) as i32;
    let fx = x - (ix as f32);
    let fy = y - (iy as f32);
    let fz = z - (iz as f32);
    let ux = quintic(fx);
    let uy = quintic(fy);
    let uz = quintic(fz);

    let c000 = hash_01(ix, iy, iz, seed);
    let c100 = hash_01(ix + 1, iy, iz, seed);
    let c010 = hash_01(ix, iy + 1, iz, seed);
    let c110 = hash_01(ix + 1, iy + 1, iz, seed);
    let c001 = hash_01(ix, iy, iz + 1, seed);
    let c101 = hash_01(ix + 1, iy, iz + 1, seed);
    let c011 = hash_01(ix, iy + 1, iz + 1, seed);
    let c111 = hash_01(ix + 1, iy + 1, iz + 1, seed);

    let x00 = mix(c000, c100, ux);
    let x10 = mix(c010, c110, ux);
    let x01 = mix(c001, c101, ux);
    let x11 = mix(c011, c111, ux);
    mix(mix(x00, x10, uy), mix(x01, x11, uy), uz)
}

#[inline]
fn grad3(hash: u32, x: f32, y: f32, z: f32) -> f32 {
    let h = hash & 15;
    let u = if h < 8 { x } else { y };
    let v = if h < 4 {
        y
    } else if h == 12 || h == 14 {
        x
    } else {
        z
    };
    (if (h & 1) == 0 { u } else { -u }) + (if (h & 2) == 0 { v } else { -v })
}

/// Deterministic 3D Perlin gradient noise normalized approximately to `[-1.0, 1.0]`.
pub fn gradient_noise_3d(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    let ix = floor(x) as i32;
    let iy = floor(y) as i32;
    let iz = floor(z) as i32;
    let fx = x - (ix as f32);
    let fy = y - (iy as f32);
    let fz = z - (iz as f32);
    let ux = quintic(fx);
    let uy = quintic(fy);
    let uz = quintic(fz);

    let g000 = grad3(hash_u32_3d(ix, iy, iz, seed), fx, fy, fz);
    let g100 = grad3(hash_u32_3d(ix + 1, iy, iz, seed), fx - 1.0, fy, fz);
    let g010 = grad3(hash_u32_3d(ix, iy + 1, iz, seed), fx, fy - 1.0, fz);
    let g110 = grad3(
        hash_u32_3d(ix + 1, iy + 1, iz, seed),
        fx - 1.0,
        fy - 1.0,
        fz,
    );
    let g001 = grad3(hash_u32_3d(ix, iy, iz + 1, seed), fx, fy, fz - 1.0);
    let g101 = grad3(
        hash_u32_3d(ix + 1, iy, iz + 1, seed),
        fx - 1.0,
        fy,
        fz - 1.0,
    );
    let g011 = grad3(
        hash_u32_3d(ix, iy + 1, iz + 1, seed),
        fx,
        fy - 1.0,
        fz - 1.0,
    );
    let g111 = grad3(
        hash_u32_3d(ix + 1, iy + 1, iz + 1, seed),
        fx - 1.0,
        fy - 1.0,
        fz - 1.0,
    );

    let x00 = mix(g000, g100, ux);
    let x10 = mix(g010, g110, ux);
    let x01 = mix(g001, g101, ux);
    let x11 = mix(g011, g111, ux);
    clamp(mix(mix(x00, x10, uy), mix(x01, x11, uy), uz), -1.0, 1.0)
}

/// Deterministic 2D simplex noise in `[-1.0, 1.0]`.
pub fn simplex_noise_2d(x: f32, y: f32, seed: u32) -> f32 {
    const F2: f32 = 0.36602542; // 0.5 * (sqrt(3) - 1)
    const G2: f32 = 0.21132487; // (3 - sqrt(3)) / 6

    let s = (x + y) * F2;
    let i = floor(x + s) as i32;
    let j = floor(y + s) as i32;
    let t = ((i + j) as f32) * G2;
    let x0 = x - ((i as f32) - t);
    let y0 = y - ((j as f32) - t);

    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let x1 = x0 - (i1 as f32) + G2;
    let y1 = y0 - (j1 as f32) + G2;
    let x2 = x0 - 1.0 + 2.0 * G2;
    let y2 = y0 - 1.0 + 2.0 * G2;

    let contrib = |gx: i32, gy: i32, dx: f32, dy: f32| -> f32 {
        let t_val = 0.5 - dx * dx - dy * dy;
        if t_val <= 0.0 {
            return 0.0;
        }
        let t2 = t_val * t_val;
        let h = hash_u32_3d(gx, gy, 0, seed) & 7;
        let g = match h {
            0 => dx + dy,
            1 => -dx + dy,
            2 => dx - dy,
            3 => -dx - dy,
            4 => dx * core::f32::consts::SQRT_2,
            5 => -dx * core::f32::consts::SQRT_2,
            6 => dy * core::f32::consts::SQRT_2,
            _ => -dy * core::f32::consts::SQRT_2,
        };
        t2 * t2 * g
    };

    let n = contrib(i, j, x0, y0) + contrib(i + i1, j + j1, x1, y1) + contrib(i + 1, j + 1, x2, y2);
    clamp(45.0 * n, -1.0, 1.0)
}

/// Deterministic 3D simplex noise in `[-1.0, 1.0]`.
pub fn simplex_noise_3d(x: f32, y: f32, z: f32, seed: u32) -> f32 {
    const F3: f32 = 1.0 / 3.0;
    const G3: f32 = 1.0 / 6.0;

    let s = (x + y + z) * F3;
    let i = floor(x + s) as i32;
    let j = floor(y + s) as i32;
    let k = floor(z + s) as i32;
    let t = ((i + j + k) as f32) * G3;
    let x0 = x - ((i as f32) - t);
    let y0 = y - ((j as f32) - t);
    let z0 = z - ((k as f32) - t);

    let (i1, j1, k1, i2, j2, k2) = if x0 >= y0 {
        if y0 >= z0 {
            (1, 0, 0, 1, 1, 0)
        } else if x0 >= z0 {
            (1, 0, 0, 1, 0, 1)
        } else {
            (0, 0, 1, 1, 0, 1)
        }
    } else if y0 < z0 {
        (0, 0, 1, 0, 1, 1)
    } else if x0 < z0 {
        (0, 1, 0, 0, 1, 1)
    } else {
        (0, 1, 0, 1, 1, 0)
    };

    let corners = [
        (0, 0, 0, x0, y0, z0),
        (
            i1,
            j1,
            k1,
            x0 - i1 as f32 + G3,
            y0 - j1 as f32 + G3,
            z0 - k1 as f32 + G3,
        ),
        (
            i2,
            j2,
            k2,
            x0 - i2 as f32 + 2.0 * G3,
            y0 - j2 as f32 + 2.0 * G3,
            z0 - k2 as f32 + 2.0 * G3,
        ),
        (
            1,
            1,
            1,
            x0 - 1.0 + 3.0 * G3,
            y0 - 1.0 + 3.0 * G3,
            z0 - 1.0 + 3.0 * G3,
        ),
    ];

    let mut sum = 0.0f32;
    for &(oi, oj, ok, dx, dy, dz) in &corners {
        let tv = 0.6 - dx * dx - dy * dy - dz * dz;
        if tv > 0.0 {
            let t2 = tv * tv;
            let g = grad3(hash_u32_3d(i + oi, j + oj, k + ok, seed), dx, dy, dz);
            sum += t2 * t2 * g;
        }
    }
    clamp(32.0 * sum, -1.0, 1.0)
}

/// Deterministic fractional Brownian motion using gradient noise (`[-1.0, 1.0]`).
pub fn fbm_3d(x: f32, y: f32, z: f32, octaves: u32, lacunarity: f32, gain: f32, seed: u32) -> f32 {
    let oct = octaves.clamp(1, MAX_FBM_OCTAVES);
    let lac = lacunarity.clamp(1.0, 4.0);
    let g = gain.clamp(0.05, 0.95);
    let mut amp = 0.5f32;
    let mut freq = 1.0f32;
    let mut acc = 0.0f32;
    let mut norm = 0.0f32;
    for o in 0..oct {
        acc += amp * gradient_noise_3d(x * freq, y * freq, z * freq, seed.wrapping_add(o * 1013));
        norm += amp;
        freq *= lac;
        amp *= g;
    }
    if norm > 1e-6 { acc / norm } else { 0.0 }
}

/// Divergence-free 2D curl noise derived from finite differences of 2D simplex potential.
pub fn curl_2d(x: f32, y: f32, eps: f32, seed: u32) -> Vec2 {
    let e = eps.abs().clamp(1e-4, 0.25);
    let inv = 1.0 / (2.0 * e);
    let dpsi_dy = (simplex_noise_2d(x, y + e, seed) - simplex_noise_2d(x, y - e, seed)) * inv;
    let dpsi_dx = (simplex_noise_2d(x + e, y, seed) - simplex_noise_2d(x - e, y, seed)) * inv;
    Vec2::new(dpsi_dy, -dpsi_dx)
}

/// Divergence-free 3D curl noise (`∇ × Ψ`) derived from 3 orthogonal noise potentials.
pub fn curl_3d(x: f32, y: f32, z: f32, eps: f32, seed: u32) -> Vec3 {
    let e = eps.abs().clamp(1e-4, 0.25);
    let inv = 1.0 / (2.0 * e);
    let s1 = seed;
    let s2 = seed.wrapping_add(31_337);
    let s3 = seed.wrapping_add(65_537);

    let p3_dy = (simplex_noise_3d(x, y + e, z, s3) - simplex_noise_3d(x, y - e, z, s3)) * inv;
    let p2_dz = (simplex_noise_3d(x, y, z + e, s2) - simplex_noise_3d(x, y, z - e, s2)) * inv;

    let p1_dz = (simplex_noise_3d(x, y, z + e, s1) - simplex_noise_3d(x, y, z - e, s1)) * inv;
    let p3_dx = (simplex_noise_3d(x + e, y, z, s3) - simplex_noise_3d(x - e, y, z, s3)) * inv;

    let p2_dx = (simplex_noise_3d(x + e, y, z, s2) - simplex_noise_3d(x - e, y, z, s2)) * inv;
    let p1_dy = (simplex_noise_3d(x, y + e, z, s1) - simplex_noise_3d(x, y - e, z, s1)) * inv;

    let v = Vec3::new(p3_dy - p2_dz, p1_dz - p3_dx, p2_dx - p1_dy);
    let m = sqrt(v.x * v.x + v.y * v.y + v.z * v.z);
    if m.is_finite() { v } else { Vec3::ZERO }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcg_and_noise_are_strictly_deterministic_for_identical_seed() {
        let mut r1 = Pcg32::seed(42);
        let mut r2 = Pcg32::seed(42);
        let mut r3 = Pcg32::seed(99);
        for _ in 0..32 {
            assert_eq!(r1.next_u32(), r2.next_u32());
        }
        assert_ne!(Pcg32::seed(42).next_u32(), r3.next_u32());

        let v1 = value_noise_3d(1.25, -3.5, 0.75, 7);
        let v2 = value_noise_3d(1.25, -3.5, 0.75, 7);
        assert_eq!(v1.to_bits(), v2.to_bits());

        let c = curl_2d(0.4, 0.8, 0.01, 13);
        assert!(c.x.is_finite() && c.y.is_finite());
        let f = fbm_3d(0.5, 0.5, 0.5, 999, 2.0, 0.5, 1);
        assert!((-1.0..=1.0).contains(&f));
    }
}
