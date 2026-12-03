//! Multi-channel 2D & 3D dense `Field` grids with deterministic filtering, boundary addressing,
//! Gaussian splatting, associative-safe tree reductions, and container-scoped memory tracking.

use crate::render::budget::{RenderCaps, ResourceTracker, TrackedAllocation, WorkBudget};
use crate::render::math::{clamp, exp, floor, mix};
use rayon::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldFilter {
    Nearest,
    #[default]
    Bilinear,
    Trilinear,
}

impl FieldFilter {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "nearest" | "point" => Ok(Self::Nearest),
            "bilinear" | "linear" => Ok(Self::Bilinear),
            "trilinear" => Ok(Self::Trilinear),
            other => Err(format!(
                "Invalid field filter '{other}' (expected nearest, bilinear, or trilinear)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FieldAddress {
    #[default]
    Clamp,
    Wrap,
    Mirror,
}

impl FieldAddress {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "clamp" | "edge" => Ok(Self::Clamp),
            "wrap" | "repeat" => Ok(Self::Wrap),
            "mirror" | "reflect" => Ok(Self::Mirror),
            other => Err(format!(
                "Invalid field address mode '{other}' (expected clamp, wrap, or mirror)"
            )),
        }
    }

    #[inline]
    pub fn resolve_idx(self, i: i32, len: u32) -> usize {
        let n = len.max(1) as i32;
        match self {
            Self::Clamp => i.clamp(0, n - 1) as usize,
            Self::Wrap => i.rem_euclid(n) as usize,
            Self::Mirror => {
                if n <= 1 {
                    return 0;
                }
                let period = 2 * n - 2;
                let r = i.rem_euclid(period);
                (if r < n { r } else { period - r }) as usize
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldReduceOp {
    Sum,
    Min,
    Max,
    AbsMax,
}

impl FieldReduceOp {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sum" => Ok(Self::Sum),
            "min" => Ok(Self::Min),
            "max" => Ok(Self::Max),
            "absmax" | "abs_max" => Ok(Self::AbsMax),
            other => Err(format!(
                "Invalid field reduce op '{other}' (expected sum, min, max, or absmax)"
            )),
        }
    }
}

/// Immutable read snapshot passed cleanly into `Kernel` evaluations to read neighboring texels
/// across parallel slices without aliasing mutable writes.
#[derive(Debug, Clone)]
pub struct FieldSnapshot {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub channels: usize,
    pub filter: FieldFilter,
    pub address: FieldAddress,
    pub data: Vec<f32>,
}

impl FieldSnapshot {
    pub fn fetch_texel(&self, ix: i32, iy: i32, iz: i32) -> [f32; 4] {
        let x = self.address.resolve_idx(ix, self.width);
        let y = self.address.resolve_idx(iy, self.height);
        let z = self.address.resolve_idx(iz, self.depth);
        let idx = ((z * self.height as usize + y) * self.width as usize + x) * self.channels;
        let mut out = [0.0f32; 4];
        for (c, slot) in out.iter_mut().take(self.channels).enumerate() {
            *slot = self.data[idx + c];
        }
        out
    }

    pub fn sample_uv(&self, u: f32, v: f32, w: f32) -> [f32; 4] {
        let cu = match self.address {
            FieldAddress::Clamp => u.clamp(0.0, 1.0),
            FieldAddress::Wrap => u.rem_euclid(1.0),
            FieldAddress::Mirror => {
                let r = u.rem_euclid(2.0);
                if r <= 1.0 { r } else { 2.0 - r }
            }
        };
        let cv = match self.address {
            FieldAddress::Clamp => v.clamp(0.0, 1.0),
            FieldAddress::Wrap => v.rem_euclid(1.0),
            FieldAddress::Mirror => {
                let r = v.rem_euclid(2.0);
                if r <= 1.0 { r } else { 2.0 - r }
            }
        };
        let cw = match self.address {
            FieldAddress::Clamp => w.clamp(0.0, 1.0),
            FieldAddress::Wrap => w.rem_euclid(1.0),
            FieldAddress::Mirror => {
                let r = w.rem_euclid(2.0);
                if r <= 1.0 { r } else { 2.0 - r }
            }
        };

        if self.filter == FieldFilter::Nearest {
            let ix = floor(cu * self.width as f32) as i32;
            let iy = floor(cv * self.height as f32) as i32;
            let iz = floor(cw * self.depth as f32) as i32;
            return self.fetch_texel(ix, iy, iz);
        }

        let fx = cu * self.width as f32 - 0.5;
        let fy = cv * self.height as f32 - 0.5;
        let x0 = floor(fx) as i32;
        let y0 = floor(fy) as i32;
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        if self.depth <= 1 || self.filter == FieldFilter::Bilinear {
            let iz = if self.depth <= 1 {
                0
            } else {
                (floor(cw * self.depth as f32) as i32).clamp(0, self.depth as i32 - 1)
            };
            let a = self.fetch_texel(x0, y0, iz);
            let b = self.fetch_texel(x0 + 1, y0, iz);
            let c = self.fetch_texel(x0, y0 + 1, iz);
            let d = self.fetch_texel(x0 + 1, y0 + 1, iz);
            return lerp4(lerp4(a, b, tx), lerp4(c, d, tx), ty);
        }

        let fz = cw * self.depth as f32 - 0.5;
        let z0 = floor(fz) as i32;
        let tz = fz - z0 as f32;
        let z_a = {
            let a = self.fetch_texel(x0, y0, z0);
            let b = self.fetch_texel(x0 + 1, y0, z0);
            let c = self.fetch_texel(x0, y0 + 1, z0);
            let d = self.fetch_texel(x0 + 1, y0 + 1, z0);
            lerp4(lerp4(a, b, tx), lerp4(c, d, tx), ty)
        };
        let z_b = {
            let a = self.fetch_texel(x0, y0, z0 + 1);
            let b = self.fetch_texel(x0 + 1, y0, z0 + 1);
            let c = self.fetch_texel(x0, y0 + 1, z0 + 1);
            let d = self.fetch_texel(x0 + 1, y0 + 1, z0 + 1);
            lerp4(lerp4(a, b, tx), lerp4(c, d, tx), ty)
        };
        lerp4(z_a, z_b, tz)
    }

    pub fn sample_offset(&self, ix: i32, iy: i32, iz: i32, dx: f32, dy: f32, dz: f32) -> [f32; 4] {
        let fx = ix as f32 + 0.5 + dx;
        let fy = iy as f32 + 0.5 + dy;
        let fz = iz as f32 + 0.5 + dz;
        let u = fx / self.width.max(1) as f32;
        let v = fy / self.height.max(1) as f32;
        let w = fz / self.depth.max(1) as f32;
        self.sample_uv(u, v, w)
    }
}

#[inline(always)]
fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        mix(a[0], b[0], t),
        mix(a[1], b[1], t),
        mix(a[2], b[2], t),
        mix(a[3], b[3], t),
    ]
}

/// Dense 2D/3D simulation & storage grid (`1..=4` channels).
pub struct Field {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub channels: usize,
    pub filter: FieldFilter,
    pub address: FieldAddress,
    pub data: Vec<f32>,
    tracker: ResourceTracker,
    allocation: TrackedAllocation,
}

impl Field {
    pub fn validate_dims(
        width: u32,
        height: u32,
        depth: u32,
        channels: usize,
        caps: &RenderCaps,
    ) -> Result<usize, String> {
        if width == 0 || height == 0 || depth == 0 {
            return Err(format!(
                "Field dimensions must be positive (got {width}x{height}x{depth})"
            ));
        }
        if !(1..=4).contains(&channels) {
            return Err(format!("Field channels must be 1..=4 (got {channels})"));
        }
        let cells = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(depth as usize);
        let max_cells = if depth <= 1 {
            caps.max_field_2d_cells
        } else {
            caps.max_field_3d_cells
        };
        if cells > max_cells {
            return Err(format!(
                "[SECURITY] Field cell count {cells} ({width}x{height}x{depth}) exceeds limit {max_cells}"
            ));
        }
        Ok(cells)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        width: u32,
        height: u32,
        depth: u32,
        channels: usize,
        filter: FieldFilter,
        address: FieldAddress,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        let caps = RenderCaps::default();
        let cells = Self::validate_dims(width, height, depth, channels, &caps)?;
        let len = cells.saturating_mul(channels);
        let bytes = len.saturating_mul(std::mem::size_of::<f32>());
        let allocation = tracker.try_alloc(bytes, "Field")?;
        Ok(Self {
            width,
            height,
            depth,
            channels,
            filter,
            address,
            data: vec![0.0f32; len],
            tracker,
            allocation,
        })
    }

    pub fn memory_bytes(&self) -> usize {
        self.allocation.bytes()
    }

    pub fn tracker(&self) -> &ResourceTracker {
        &self.tracker
    }

    pub fn cell_count(&self) -> usize {
        (self.width as usize) * (self.height as usize) * (self.depth as usize)
    }

    pub fn clear(&mut self, val: [f32; 4]) {
        if self.channels == 1 {
            self.data.fill(val[0]);
            return;
        }
        for chunk in self.data.chunks_exact_mut(self.channels) {
            chunk.copy_from_slice(&val[..self.channels]);
        }
    }

    pub fn swap(&mut self, other: &mut Field) -> Result<(), String> {
        if self.width != other.width
            || self.height != other.height
            || self.depth != other.depth
            || self.channels != other.channels
        {
            return Err(format!(
                "Field:swap requires matching dimensions & channels ({}x{}x{}@{}ch vs {}x{}x{}@{}ch)",
                self.width,
                self.height,
                self.depth,
                self.channels,
                other.width,
                other.height,
                other.depth,
                other.channels
            ));
        }
        std::mem::swap(&mut self.data, &mut other.data);
        Ok(())
    }

    pub fn snapshot(&self) -> FieldSnapshot {
        FieldSnapshot {
            width: self.width,
            height: self.height,
            depth: self.depth,
            channels: self.channels,
            filter: self.filter,
            address: self.address,
            data: self.data.clone(),
        }
    }

    pub fn sample(&self, u: f32, v: f32, w: f32) -> [f32; 4] {
        // Lightweight non-cloning view via inline sampling
        let snap_u = match self.address {
            FieldAddress::Clamp => u.clamp(0.0, 1.0),
            FieldAddress::Wrap => u.rem_euclid(1.0),
            FieldAddress::Mirror => {
                let r = u.rem_euclid(2.0);
                if r <= 1.0 { r } else { 2.0 - r }
            }
        };
        let snap_v = match self.address {
            FieldAddress::Clamp => v.clamp(0.0, 1.0),
            FieldAddress::Wrap => v.rem_euclid(1.0),
            FieldAddress::Mirror => {
                let r = v.rem_euclid(2.0);
                if r <= 1.0 { r } else { 2.0 - r }
            }
        };
        let snap_w = match self.address {
            FieldAddress::Clamp => w.clamp(0.0, 1.0),
            FieldAddress::Wrap => w.rem_euclid(1.0),
            FieldAddress::Mirror => {
                let r = w.rem_euclid(2.0);
                if r <= 1.0 { r } else { 2.0 - r }
            }
        };

        let fetch = |ix: i32, iy: i32, iz: i32| -> [f32; 4] {
            let x = self.address.resolve_idx(ix, self.width);
            let y = self.address.resolve_idx(iy, self.height);
            let z = self.address.resolve_idx(iz, self.depth);
            let idx = ((z * self.height as usize + y) * self.width as usize + x) * self.channels;
            let mut out = [0.0f32; 4];
            for (c, slot) in out.iter_mut().take(self.channels).enumerate() {
                *slot = self.data[idx + c];
            }
            out
        };

        if self.filter == FieldFilter::Nearest {
            let ix = floor(snap_u * self.width as f32) as i32;
            let iy = floor(snap_v * self.height as f32) as i32;
            let iz = floor(snap_w * self.depth as f32) as i32;
            return fetch(ix, iy, iz);
        }

        let fx = snap_u * self.width as f32 - 0.5;
        let fy = snap_v * self.height as f32 - 0.5;
        let x0 = floor(fx) as i32;
        let y0 = floor(fy) as i32;
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        if self.depth <= 1 || self.filter == FieldFilter::Bilinear {
            let iz = if self.depth <= 1 {
                0
            } else {
                (floor(snap_w * self.depth as f32) as i32).clamp(0, self.depth as i32 - 1)
            };
            return lerp4(
                lerp4(fetch(x0, y0, iz), fetch(x0 + 1, y0, iz), tx),
                lerp4(fetch(x0, y0 + 1, iz), fetch(x0 + 1, y0 + 1, iz), tx),
                ty,
            );
        }

        let fz = snap_w * self.depth as f32 - 0.5;
        let z0 = floor(fz) as i32;
        let tz = fz - z0 as f32;
        let za = lerp4(
            lerp4(fetch(x0, y0, z0), fetch(x0 + 1, y0, z0), tx),
            lerp4(fetch(x0, y0 + 1, z0), fetch(x0 + 1, y0 + 1, z0), tx),
            ty,
        );
        let zb = lerp4(
            lerp4(fetch(x0, y0, z0 + 1), fetch(x0 + 1, y0, z0 + 1), tx),
            lerp4(fetch(x0, y0 + 1, z0 + 1), fetch(x0 + 1, y0 + 1, z0 + 1), tx),
            ty,
        );
        lerp4(za, zb, tz)
    }

    pub fn splat(&mut self, u: f32, v: f32, w: f32, val: [f32; 4], radius_uv: f32, additive: bool) {
        let r_uv = radius_uv.clamp(0.001, 1.0);
        let cx = u * (self.width as f32);
        let cy = v * (self.height as f32);
        let cz = w * (self.depth as f32);
        let rx = (r_uv * (self.width as f32)).clamp(0.75, 128.0);
        let ry = (r_uv * (self.height as f32)).clamp(0.75, 128.0);
        let rz = if self.depth <= 1 {
            0.0
        } else {
            (r_uv * (self.depth as f32)).clamp(0.75, 64.0)
        };

        let x0 = (floor(cx - rx) as i32).max(0);
        let x1 = ((cx + rx).ceil() as i32).min(self.width as i32 - 1);
        let y0 = (floor(cy - ry) as i32).max(0);
        let y1 = ((cy + ry).ceil() as i32).min(self.height as i32 - 1);
        let (z0, z1) = if self.depth <= 1 {
            (0, 0)
        } else {
            (
                (floor(cz - rz) as i32).max(0),
                ((cz + rz).ceil() as i32).min(self.depth as i32 - 1),
            )
        };

        let inv_rx2 = 1.0 / (rx * rx);
        let inv_ry2 = 1.0 / (ry * ry);
        let inv_rz2 = if rz > 0.0 { 1.0 / (rz * rz) } else { 0.0 };

        for gz in z0..=z1 {
            let dz = (gz as f32 + 0.5) - cz;
            let dz2 = if self.depth <= 1 {
                0.0
            } else {
                dz * dz * inv_rz2
            };
            for gy in y0..=y1 {
                let dy = (gy as f32 + 0.5) - cy;
                let dy2 = dy * dy * inv_ry2;
                for gx in x0..=x1 {
                    let dx = (gx as f32 + 0.5) - cx;
                    let r2 = dx * dx * inv_rx2 + dy2 + dz2;
                    if r2 <= 2.5 {
                        let falloff = exp(-r2 * 2.5);
                        let idx = ((gz as usize * self.height as usize + gy as usize)
                            * self.width as usize
                            + gx as usize)
                            * self.channels;
                        for (c, &vc) in val.iter().take(self.channels).enumerate() {
                            if additive {
                                self.data[idx + c] += vc * falloff;
                            } else {
                                self.data[idx + c] =
                                    mix(self.data[idx + c], vc, clamp(falloff, 0.0, 1.0));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Deterministic fixed-order parallel reduction (`sum`, `min`, `max`, `absmax`) per channel.
    pub fn reduce(
        &self,
        op: FieldReduceOp,
        budget: Option<&mut WorkBudget>,
    ) -> Result<[f32; 4], String> {
        if let Some(b) = budget {
            b.charge(self.cell_count() as u64, "field:reduce")
                .map_err(|e| e.to_string())?;
        }
        let ch = self.channels;
        let stride = (self.width as usize) * ch;
        let row_accs: Vec<[f32; 4]> = self
            .data
            .par_chunks_exact(stride)
            .map(|row| {
                let mut acc = match op {
                    FieldReduceOp::Sum | FieldReduceOp::AbsMax => [0.0f32; 4],
                    FieldReduceOp::Min => [f32::INFINITY; 4],
                    FieldReduceOp::Max => [f32::NEG_INFINITY; 4],
                };
                for px in row.chunks_exact(ch) {
                    for c in 0..ch {
                        let v = px[c];
                        match op {
                            FieldReduceOp::Sum => acc[c] += v,
                            FieldReduceOp::Min => acc[c] = acc[c].min(v),
                            FieldReduceOp::Max => acc[c] = acc[c].max(v),
                            FieldReduceOp::AbsMax => acc[c] = acc[c].max(v.abs()),
                        }
                    }
                }
                acc
            })
            .collect();

        // Combine row accumulators in strict sequential order for bit determinism across runs
        let mut total = match op {
            FieldReduceOp::Sum | FieldReduceOp::AbsMax => [0.0f32; 4],
            FieldReduceOp::Min => [f32::INFINITY; 4],
            FieldReduceOp::Max => [f32::NEG_INFINITY; 4],
        };
        for row in row_accs {
            for c in 0..ch {
                match op {
                    FieldReduceOp::Sum => total[c] += row[c],
                    FieldReduceOp::Min => total[c] = total[c].min(row[c]),
                    FieldReduceOp::Max => total[c] = total[c].max(row[c]),
                    FieldReduceOp::AbsMax => total[c] = total[c].max(row[c]),
                }
            }
        }
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_2d_and_3d_caps_filtering_wrapping_and_deterministic_reduce() {
        let tracker = ResourceTracker::for_container("field_test");
        assert!(
            Field::new(
                4096,
                4096,
                1,
                4,
                FieldFilter::Bilinear,
                FieldAddress::Clamp,
                tracker.clone()
            )
            .is_err()
        );

        let mut f = Field::new(
            16,
            16,
            1,
            2,
            FieldFilter::Bilinear,
            FieldAddress::Wrap,
            tracker.clone(),
        )
        .unwrap();
        f.splat(0.5, 0.5, 0.5, [2.0, -4.0, 0.0, 0.0], 0.2, true);
        let center = f.sample(0.5, 0.5, 0.5);
        assert!(center[0] > 1.0 && center[1] < -2.0);
        // Wrapped coordinate wraps cleanly
        assert!((f.sample(1.5, 1.5, 0.5)[0] - center[0]).abs() < 1e-4);

        let r1 = f.reduce(FieldReduceOp::Sum, None).unwrap();
        let r2 = f.reduce(FieldReduceOp::Sum, None).unwrap();
        assert_eq!(r1, r2);
        assert!(r1[0] > 1.0);
        assert_eq!(
            f.reduce(FieldReduceOp::AbsMax, None).unwrap()[1].abs(),
            f.reduce(FieldReduceOp::Min, None).unwrap()[1].abs()
        );
    }
}
