//! Procedural 3D triangle `Mesh` container with container-scoped vertex/triangle quotas
//! and deterministic generators (`box`, `sphere`, `cylinder`, `cone`, `plane`, `torus`, `revolve`, `extrude`).

use crate::render::budget::{RenderCaps, ResourceTracker, TrackedAllocation};
use crate::render::color::Rgba;
use crate::render::math::{Mat4, Vec2, Vec3, cos, sin};

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: Vec2,
    pub color: Rgba,
}

impl Default for Vertex {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            normal: Vec3::new(0.0, 1.0, 0.0),
            uv: Vec2::ZERO,
            color: Rgba::WHITE,
        }
    }
}

/// Indexed triangle mesh tracked in the owning container's `ResourceTracker`.
#[derive(Debug)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    tracker: ResourceTracker,
    allocation: TrackedAllocation,
}

impl Mesh {
    fn bytes_for(verts: usize, inds: usize) -> usize {
        verts
            .saturating_mul(std::mem::size_of::<Vertex>())
            .saturating_add(inds.saturating_mul(std::mem::size_of::<u32>()))
    }

    pub fn validate_counts(verts: usize, inds: usize, caps: &RenderCaps) -> Result<(), String> {
        if verts > caps.max_vertices {
            return Err(format!(
                "[SECURITY] Mesh vertex count {verts} exceeds cap {}",
                caps.max_vertices
            ));
        }
        let tris = inds / 3;
        if tris > caps.max_triangles {
            return Err(format!(
                "[SECURITY] Mesh triangle count {tris} exceeds cap {}",
                caps.max_triangles
            ));
        }
        Ok(())
    }

    pub fn from_raw(
        vertices: Vec<Vertex>,
        indices: Vec<u32>,
        compute_normals: bool,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        let caps = RenderCaps::default();
        Self::validate_counts(vertices.len(), indices.len(), &caps)?;
        for &idx in &indices {
            if (idx as usize) >= vertices.len() {
                return Err(format!(
                    "Mesh index {idx} out of bounds (vertex count {})",
                    vertices.len()
                ));
            }
        }
        let allocation =
            tracker.try_alloc(Self::bytes_for(vertices.len(), indices.len()), "Mesh")?;
        let mut m = Self {
            vertices,
            indices,
            tracker,
            allocation,
        };
        if compute_normals {
            m.compute_normals();
        }
        Ok(m)
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn memory_bytes(&self) -> usize {
        self.allocation.bytes()
    }

    pub fn tracker(&self) -> &ResourceTracker {
        &self.tracker
    }

    /// Recomputes area-weighted smooth vertex normals from triangle indices.
    pub fn compute_normals(&mut self) {
        for v in &mut self.vertices {
            v.normal = Vec3::ZERO;
        }
        for tri in self.indices.chunks_exact(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            let a = self.vertices[i0].pos;
            let b = self.vertices[i1].pos;
            let c = self.vertices[i2].pos;
            let n = (b - a).cross(c - a);
            self.vertices[i0].normal = self.vertices[i0].normal + n;
            self.vertices[i1].normal = self.vertices[i1].normal + n;
            self.vertices[i2].normal = self.vertices[i2].normal + n;
        }
        for v in &mut self.vertices {
            if v.normal.length_sq() > 1e-12 {
                v.normal = v.normal.normalize();
            } else {
                v.normal = Vec3::new(0.0, 1.0, 0.0);
            }
        }
    }

    pub fn transform(&mut self, mat: Mat4) {
        let normal_mat = normal_matrix_3x3(&mat);
        for v in &mut self.vertices {
            v.pos = mat.transform_point(v.pos);
            let n = Vec3::new(
                normal_mat[0][0] * v.normal.x
                    + normal_mat[1][0] * v.normal.y
                    + normal_mat[2][0] * v.normal.z,
                normal_mat[0][1] * v.normal.x
                    + normal_mat[1][1] * v.normal.y
                    + normal_mat[2][1] * v.normal.z,
                normal_mat[0][2] * v.normal.x
                    + normal_mat[1][2] * v.normal.y
                    + normal_mat[2][2] * v.normal.z,
            );
            v.normal = if n.length_sq() > 1e-12 {
                n.normalize()
            } else {
                Vec3::new(0.0, 1.0, 0.0)
            };
        }
    }

    pub fn merge(
        &mut self,
        other: &Mesh,
        transform: Option<Mat4>,
        tint: Option<Rgba>,
    ) -> Result<(), String> {
        let caps = RenderCaps::default();
        let next_verts = self.vertices.len().saturating_add(other.vertices.len());
        let next_inds = self.indices.len().saturating_add(other.indices.len());
        Self::validate_counts(next_verts, next_inds, &caps)?;
        self.allocation
            .resize(Self::bytes_for(next_verts, next_inds), "Mesh::merge")?;

        let base = self.vertices.len() as u32;
        let norm_m = transform.map(|m| normal_matrix_3x3(&m));
        for v in &other.vertices {
            let mut nv = *v;
            if let Some(m) = transform {
                nv.pos = m.transform_point(v.pos);
            }
            if let Some(nm) = norm_m {
                let n = Vec3::new(
                    nm[0][0] * v.normal.x + nm[1][0] * v.normal.y + nm[2][0] * v.normal.z,
                    nm[0][1] * v.normal.x + nm[1][1] * v.normal.y + nm[2][1] * v.normal.z,
                    nm[0][2] * v.normal.x + nm[1][2] * v.normal.y + nm[2][2] * v.normal.z,
                );
                if n.length_sq() > 1e-12 {
                    nv.normal = n.normalize();
                }
            }
            if let Some(t) = tint {
                nv.color = Rgba::new(
                    v.color.r * t.r,
                    v.color.g * t.g,
                    v.color.b * t.b,
                    v.color.a * t.a,
                );
            }
            self.vertices.push(nv);
        }
        for &idx in &other.indices {
            self.indices.push(base + idx);
        }
        Ok(())
    }

    /// Centered axis-aligned box with sharp face normals & per-face UVs.
    pub fn box_mesh(sx: f32, sy: f32, sz: f32, tracker: ResourceTracker) -> Result<Self, String> {
        let hx = sx.abs() * 0.5;
        let hy = sy.abs() * 0.5;
        let hz = sz.abs() * 0.5;
        let faces: [([Vec3; 4], Vec3); 6] = [
            (
                [
                    Vec3::new(-hx, -hy, hz),
                    Vec3::new(hx, -hy, hz),
                    Vec3::new(hx, hy, hz),
                    Vec3::new(-hx, hy, hz),
                ],
                Vec3::new(0.0, 0.0, 1.0),
            ), // +Z front
            (
                [
                    Vec3::new(hx, -hy, -hz),
                    Vec3::new(-hx, -hy, -hz),
                    Vec3::new(-hx, hy, -hz),
                    Vec3::new(hx, hy, -hz),
                ],
                Vec3::new(0.0, 0.0, -1.0),
            ), // -Z back
            (
                [
                    Vec3::new(hx, -hy, hz),
                    Vec3::new(hx, -hy, -hz),
                    Vec3::new(hx, hy, -hz),
                    Vec3::new(hx, hy, hz),
                ],
                Vec3::new(1.0, 0.0, 0.0),
            ), // +X right
            (
                [
                    Vec3::new(-hx, -hy, -hz),
                    Vec3::new(-hx, -hy, hz),
                    Vec3::new(-hx, hy, hz),
                    Vec3::new(-hx, hy, -hz),
                ],
                Vec3::new(-1.0, 0.0, 0.0),
            ), // -X left
            (
                [
                    Vec3::new(-hx, hy, hz),
                    Vec3::new(hx, hy, hz),
                    Vec3::new(hx, hy, -hz),
                    Vec3::new(-hx, hy, -hz),
                ],
                Vec3::new(0.0, 1.0, 0.0),
            ), // +Y top
            (
                [
                    Vec3::new(-hx, -hy, -hz),
                    Vec3::new(hx, -hy, -hz),
                    Vec3::new(hx, -hy, hz),
                    Vec3::new(-hx, -hy, hz),
                ],
                Vec3::new(0.0, -1.0, 0.0),
            ), // -Y bottom
        ];
        const UVS: [Vec2; 4] = [
            Vec2 { x: 0.0, y: 1.0 },
            Vec2 { x: 1.0, y: 1.0 },
            Vec2 { x: 1.0, y: 0.0 },
            Vec2 { x: 0.0, y: 0.0 },
        ];
        let mut verts = Vec::with_capacity(24);
        let mut inds = Vec::with_capacity(36);
        for (f_i, (corners, nrm)) in faces.iter().enumerate() {
            let base = (f_i * 4) as u32;
            for k in 0..4 {
                verts.push(Vertex {
                    pos: corners[k],
                    normal: *nrm,
                    uv: UVS[k],
                    color: Rgba::WHITE,
                });
            }
            inds.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        Self::from_raw(verts, inds, false, tracker)
    }

    pub fn sphere(
        radius: f32,
        rings: u32,
        segments: u32,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        let r = radius.abs().max(1e-4);
        let rings = rings.max(4);
        let segs = segments.max(6);
        let v_cnt = (rings as usize)
            .saturating_add(1)
            .saturating_mul((segs as usize).saturating_add(1));
        let i_cnt = (rings as usize)
            .saturating_mul(segs as usize)
            .saturating_mul(6);
        Self::validate_counts(v_cnt, i_cnt, &RenderCaps::default())?;
        let mut verts = Vec::with_capacity(v_cnt);
        let mut inds = Vec::with_capacity(i_cnt);

        for iy in 0..=rings {
            let v = (iy as f32) / (rings as f32);
            let phi = v * core::f32::consts::PI;
            let sp = sin(phi);
            let cp = cos(phi);
            for ix in 0..=segs {
                let u = (ix as f32) / (segs as f32);
                let theta = u * core::f32::consts::TAU;
                let nx = sp * cos(theta);
                let ny = cp;
                let nz = sp * sin(theta);
                let n = Vec3::new(nx, ny, nz).normalize();
                verts.push(Vertex {
                    pos: n * r,
                    normal: n,
                    uv: Vec2::new(u, v),
                    color: Rgba::WHITE,
                });
            }
        }
        let stride = segs + 1;
        for iy in 0..rings {
            for ix in 0..segs {
                let a = iy * stride + ix;
                let b = a + 1;
                let c = a + stride;
                let d = c + 1;
                inds.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }
        Self::from_raw(verts, inds, false, tracker)
    }

    pub fn cylinder(
        radius: f32,
        height: f32,
        segments: u32,
        capped: bool,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        let r = radius.abs().max(1e-4);
        let hh = height.abs() * 0.5;
        let segs = segments.clamp(6, 256);
        let mut verts = Vec::new();
        let mut inds = Vec::new();

        for iy in 0..=1 {
            let y = if iy == 0 { hh } else { -hh };
            let v = iy as f32;
            for ix in 0..=segs {
                let u = (ix as f32) / (segs as f32);
                let th = u * core::f32::consts::TAU;
                let n = Vec3::new(cos(th), 0.0, sin(th));
                verts.push(Vertex {
                    pos: Vec3::new(n.x * r, y, n.z * r),
                    normal: n,
                    uv: Vec2::new(u, v),
                    color: Rgba::WHITE,
                });
            }
        }
        let stride = segs + 1;
        for ix in 0..segs {
            let a = ix;
            let b = ix + 1;
            let c = ix + stride;
            let d = c + 1;
            inds.extend_from_slice(&[a, b, d, a, d, c]);
        }

        if capped {
            // Top (+Y) & bottom (-Y) caps
            let top_c = verts.len() as u32;
            verts.push(Vertex {
                pos: Vec3::new(0.0, hh, 0.0),
                normal: Vec3::new(0.0, 1.0, 0.0),
                uv: Vec2::new(0.5, 0.5),
                color: Rgba::WHITE,
            });
            for ix in 0..=segs {
                let th = (ix as f32) / (segs as f32) * core::f32::consts::TAU;
                let cx = cos(th);
                let cz = sin(th);
                verts.push(Vertex {
                    pos: Vec3::new(cx * r, hh, cz * r),
                    normal: Vec3::new(0.0, 1.0, 0.0),
                    uv: Vec2::new(cx * 0.5 + 0.5, cz * 0.5 + 0.5),
                    color: Rgba::WHITE,
                });
            }
            for ix in 0..segs {
                inds.extend_from_slice(&[top_c, top_c + 2 + ix, top_c + 1 + ix]);
            }

            let bot_c = verts.len() as u32;
            verts.push(Vertex {
                pos: Vec3::new(0.0, -hh, 0.0),
                normal: Vec3::new(0.0, -1.0, 0.0),
                uv: Vec2::new(0.5, 0.5),
                color: Rgba::WHITE,
            });
            for ix in 0..=segs {
                let th = (ix as f32) / (segs as f32) * core::f32::consts::TAU;
                let cx = cos(th);
                let cz = sin(th);
                verts.push(Vertex {
                    pos: Vec3::new(cx * r, -hh, cz * r),
                    normal: Vec3::new(0.0, -1.0, 0.0),
                    uv: Vec2::new(cx * 0.5 + 0.5, cz * 0.5 + 0.5),
                    color: Rgba::WHITE,
                });
            }
            for ix in 0..segs {
                inds.extend_from_slice(&[bot_c, bot_c + 1 + ix, bot_c + 2 + ix]);
            }
        }
        Self::from_raw(verts, inds, false, tracker)
    }

    pub fn cone(
        radius: f32,
        height: f32,
        segments: u32,
        capped: bool,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        let r = radius.abs().max(1e-4);
        let hh = height.abs() * 0.5;
        let segs = segments.clamp(6, 256);
        let mut verts = Vec::new();
        let mut inds = Vec::new();

        let slope_y = r / height.abs().max(1e-4);
        for ix in 0..=segs {
            let u = (ix as f32) / (segs as f32);
            let th = u * core::f32::consts::TAU;
            let cx = cos(th);
            let cz = sin(th);
            let n = Vec3::new(cx, slope_y, cz).normalize();
            verts.push(Vertex {
                pos: Vec3::new(0.0, hh, 0.0),
                normal: n,
                uv: Vec2::new(u, 0.0),
                color: Rgba::WHITE,
            });
            verts.push(Vertex {
                pos: Vec3::new(cx * r, -hh, cz * r),
                normal: n,
                uv: Vec2::new(u, 1.0),
                color: Rgba::WHITE,
            });
        }
        for ix in 0..segs {
            let a = ix * 2;
            inds.extend_from_slice(&[a, a + 2, a + 3]);
        }

        if capped {
            let bot_c = verts.len() as u32;
            verts.push(Vertex {
                pos: Vec3::new(0.0, -hh, 0.0),
                normal: Vec3::new(0.0, -1.0, 0.0),
                uv: Vec2::new(0.5, 0.5),
                color: Rgba::WHITE,
            });
            for ix in 0..=segs {
                let th = (ix as f32) / (segs as f32) * core::f32::consts::TAU;
                let cx = cos(th);
                let cz = sin(th);
                verts.push(Vertex {
                    pos: Vec3::new(cx * r, -hh, cz * r),
                    normal: Vec3::new(0.0, -1.0, 0.0),
                    uv: Vec2::new(cx * 0.5 + 0.5, cz * 0.5 + 0.5),
                    color: Rgba::WHITE,
                });
            }
            for ix in 0..segs {
                inds.extend_from_slice(&[bot_c, bot_c + 1 + ix, bot_c + 2 + ix]);
            }
        }
        Self::from_raw(verts, inds, false, tracker)
    }

    pub fn plane(
        width: f32,
        depth: f32,
        seg_x: u32,
        seg_z: u32,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        let sx = seg_x.max(1);
        let sz = seg_z.max(1);
        let v_cnt = (sx as usize)
            .saturating_add(1)
            .saturating_mul((sz as usize).saturating_add(1));
        let i_cnt = (sx as usize).saturating_mul(sz as usize).saturating_mul(6);
        Self::validate_counts(v_cnt, i_cnt, &RenderCaps::default())?;
        let w = width.abs().max(1e-4);
        let d = depth.abs().max(1e-4);
        let mut verts = Vec::with_capacity(v_cnt);
        let mut inds = Vec::with_capacity(i_cnt);

        for iz in 0..=sz {
            let v = (iz as f32) / (sz as f32);
            let z = (v - 0.5) * d;
            for ix in 0..=sx {
                let u = (ix as f32) / (sx as f32);
                let x = (u - 0.5) * w;
                verts.push(Vertex {
                    pos: Vec3::new(x, 0.0, z),
                    normal: Vec3::new(0.0, 1.0, 0.0),
                    uv: Vec2::new(u, v),
                    color: Rgba::WHITE,
                });
            }
        }
        let stride = sx + 1;
        for iz in 0..sz {
            for ix in 0..sx {
                let a = iz * stride + ix;
                let b = a + 1;
                let c = a + stride;
                let d_idx = c + 1;
                inds.extend_from_slice(&[a, c, d_idx, a, d_idx, b]);
            }
        }
        Self::from_raw(verts, inds, false, tracker)
    }

    pub fn torus(
        major_r: f32,
        minor_r: f32,
        major_segs: u32,
        minor_segs: u32,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        let maj = major_r.abs().max(1e-3);
        let min_r = minor_r.abs().max(1e-4);
        let mj = major_segs.max(6);
        let mn = minor_segs.max(6);
        let v_cnt = (mj as usize)
            .saturating_add(1)
            .saturating_mul((mn as usize).saturating_add(1));
        let i_cnt = (mj as usize).saturating_mul(mn as usize).saturating_mul(6);
        Self::validate_counts(v_cnt, i_cnt, &RenderCaps::default())?;
        let mut verts = Vec::with_capacity(v_cnt);
        let mut inds = Vec::with_capacity(i_cnt);

        for i in 0..=mj {
            let u = (i as f32) / (mj as f32);
            let th = u * core::f32::consts::TAU;
            let (ct, st) = (cos(th), sin(th));
            let center = Vec3::new(maj * ct, 0.0, maj * st);
            for j in 0..=mn {
                let v = (j as f32) / (mn as f32);
                let ph = v * core::f32::consts::TAU;
                let (cp, sp) = (cos(ph), sin(ph));
                let n = Vec3::new(cp * ct, sp, cp * st).normalize();
                verts.push(Vertex {
                    pos: center + n * min_r,
                    normal: n,
                    uv: Vec2::new(u, v),
                    color: Rgba::WHITE,
                });
            }
        }
        let stride = mn + 1;
        for i in 0..mj {
            for j in 0..mn {
                let a = i * stride + j;
                let b = a + 1;
                let c = a + stride;
                let d = c + 1;
                inds.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }
        Self::from_raw(verts, inds, false, tracker)
    }

    /// Surface of revolution around `+Y` given `(radius, y)` profile points.
    pub fn revolve(
        profile: &[Vec2],
        segments: u32,
        tracker: ResourceTracker,
    ) -> Result<Self, String> {
        if profile.len() < 2 {
            return Err("Mesh::revolve requires at least 2 profile points".to_string());
        }
        let segs = segments.clamp(6, 128);
        let mut verts = Vec::new();
        let mut inds = Vec::new();

        for (pi, &pt) in profile.iter().enumerate() {
            let v = (pi as f32) / ((profile.len() - 1) as f32);
            let r = pt.x.max(0.0);
            for ix in 0..=segs {
                let u = (ix as f32) / (segs as f32);
                let th = u * core::f32::consts::TAU;
                verts.push(Vertex {
                    pos: Vec3::new(r * cos(th), pt.y, r * sin(th)),
                    normal: Vec3::new(cos(th), 0.0, sin(th)),
                    uv: Vec2::new(u, v),
                    color: Rgba::WHITE,
                });
            }
        }
        let stride = segs + 1;
        for pi in 0..(profile.len() as u32 - 1) {
            for ix in 0..segs {
                let a = pi * stride + ix;
                let b = a + 1;
                let c = a + stride;
                let d = c + 1;
                inds.extend_from_slice(&[a, c, d, a, d, b]);
            }
        }
        Self::from_raw(verts, inds, true, tracker)
    }

    /// Extrudes a closed 2D polygon `(x, y)` symmetrically along `Z in [-depth/2, +depth/2]`.
    pub fn extrude(poly: &[Vec2], depth: f32, tracker: ResourceTracker) -> Result<Self, String> {
        if poly.len() < 3 {
            return Err("Mesh::extrude requires at least 3 2D vertices".to_string());
        }
        let hz = depth.abs().max(1e-4) * 0.5;
        let mut verts = Vec::new();
        let mut inds = Vec::new();

        // Normalize winding to CCW in XY so caps & side walls face cleanly outward
        let mut signed_area = 0.0f32;
        for i in 0..poly.len() {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            signed_area += a.x * b.y - b.x * a.y;
        }
        let ordered: Vec<Vec2> = if signed_area < 0.0 {
            poly.iter().copied().rev().collect()
        } else {
            poly.to_vec()
        };

        let n = ordered.len();
        // Ear-clipping fan/centroid triangulation? Centroid fan works robustly for star-shaped silhouettes,
        // and clean ear clipping handles arbitrary simple concave car silhouettes!
        let cap_tris = triangulate_simple_2d(&ordered);

        // Front cap (+Z)
        let f_base = verts.len() as u32;
        for &p in &ordered {
            verts.push(Vertex {
                pos: Vec3::new(p.x, p.y, hz),
                normal: Vec3::new(0.0, 0.0, 1.0),
                uv: Vec2::new(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5),
                color: Rgba::WHITE,
            });
        }
        for tri in &cap_tris {
            inds.extend_from_slice(&[f_base + tri[0], f_base + tri[1], f_base + tri[2]]);
        }

        // Back cap (-Z, reversed winding)
        let b_base = verts.len() as u32;
        for &p in &ordered {
            verts.push(Vertex {
                pos: Vec3::new(p.x, p.y, -hz),
                normal: Vec3::new(0.0, 0.0, -1.0),
                uv: Vec2::new(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5),
                color: Rgba::WHITE,
            });
        }
        for tri in &cap_tris {
            inds.extend_from_slice(&[b_base + tri[0], b_base + tri[2], b_base + tri[1]]);
        }

        // Side walls
        for i in 0..n {
            let a = ordered[i];
            let b = ordered[(i + 1) % n];
            let edge = b - a;
            let wall_n = Vec3::new(edge.y, -edge.x, 0.0).normalize();
            let sb = verts.len() as u32;
            verts.push(Vertex {
                pos: Vec3::new(a.x, a.y, hz),
                normal: wall_n,
                uv: Vec2::new(0.0, 0.0),
                color: Rgba::WHITE,
            });
            verts.push(Vertex {
                pos: Vec3::new(a.x, a.y, -hz),
                normal: wall_n,
                uv: Vec2::new(0.0, 1.0),
                color: Rgba::WHITE,
            });
            verts.push(Vertex {
                pos: Vec3::new(b.x, b.y, -hz),
                normal: wall_n,
                uv: Vec2::new(1.0, 1.0),
                color: Rgba::WHITE,
            });
            verts.push(Vertex {
                pos: Vec3::new(b.x, b.y, hz),
                normal: wall_n,
                uv: Vec2::new(1.0, 0.0),
                color: Rgba::WHITE,
            });
            inds.extend_from_slice(&[sb, sb + 1, sb + 2, sb, sb + 2, sb + 3]);
        }

        Self::from_raw(verts, inds, false, tracker)
    }
}

fn normal_matrix_3x3(m: &Mat4) -> [[f32; 3]; 3] {
    let a = [
        [m.cols[0][0], m.cols[0][1], m.cols[0][2]],
        [m.cols[1][0], m.cols[1][1], m.cols[1][2]],
        [m.cols[2][0], m.cols[2][1], m.cols[2][2]],
    ];
    let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[1][0] * (a[0][1] * a[2][2] - a[0][2] * a[2][1])
        + a[2][0] * (a[0][1] * a[1][2] - a[0][2] * a[1][1]);
    if det.abs() < 1e-8 {
        return a;
    }
    let inv = 1.0 / det;
    // Inverse transpose columns directly
    [
        [
            (a[1][1] * a[2][2] - a[1][2] * a[2][1]) * inv,
            (a[1][2] * a[2][0] - a[1][0] * a[2][2]) * inv,
            (a[1][0] * a[2][1] - a[1][1] * a[2][0]) * inv,
        ],
        [
            (a[0][2] * a[2][1] - a[0][1] * a[2][2]) * inv,
            (a[0][0] * a[2][2] - a[0][2] * a[2][0]) * inv,
            (a[0][1] * a[2][0] - a[0][0] * a[2][1]) * inv,
        ],
        [
            (a[0][1] * a[1][2] - a[0][2] * a[1][1]) * inv,
            (a[0][2] * a[1][0] - a[0][0] * a[1][2]) * inv,
            (a[0][0] * a[1][1] - a[0][1] * a[1][0]) * inv,
        ],
    ]
}

fn triangulate_simple_2d(pts: &[Vec2]) -> Vec<[u32; 3]> {
    let n = pts.len();
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    let mut rem: Vec<u32> = (0..n as u32).collect();
    let mut tris = Vec::with_capacity(n - 2);
    let mut guard = n * n + 4;
    let mut idx = 0usize;

    let pt_in_tri = |p: Vec2, a: Vec2, b: Vec2, c: Vec2| -> bool {
        let c1 = (b - a).perp_dot_val(p - a);
        let c2 = (c - b).perp_dot_val(p - b);
        let c3 = (a - c).perp_dot_val(p - c);
        c1 >= 0.0 && c2 >= 0.0 && c3 >= 0.0
    };

    while rem.len() > 3 && guard > 0 {
        guard -= 1;
        let len = rem.len();
        let i_prev = (idx + len - 1) % len;
        let i_cur = idx % len;
        let i_next = (idx + 1) % len;
        let a = pts[rem[i_prev] as usize];
        let b = pts[rem[i_cur] as usize];
        let c = pts[rem[i_next] as usize];
        if (b - a).perp_dot_val(c - a) > 1e-6 {
            let mut empty = true;
            for (k, &rk) in rem.iter().enumerate() {
                if k != i_prev && k != i_cur && k != i_next && pt_in_tri(pts[rk as usize], a, b, c)
                {
                    empty = false;
                    break;
                }
            }
            if empty {
                tris.push([rem[i_prev], rem[i_cur], rem[i_next]]);
                rem.remove(i_cur);
                idx = i_cur % rem.len();
                continue;
            }
        }
        idx = (idx + 1) % len;
    }
    if rem.len() == 3 {
        tris.push([rem[0], rem[1], rem[2]]);
    } else if tris.is_empty() {
        for i in 1..(n - 1) {
            tris.push([0, i as u32, (i + 1) as u32]);
        }
    }
    tris
}

trait Vec2Cross {
    fn perp_dot_val(self, o: Self) -> f32;
}
impl Vec2Cross for Vec2 {
    #[inline]
    fn perp_dot_val(self, o: Self) -> f32 {
        self.x * o.y - self.y * o.x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_builders_and_caps_work_cleanly() {
        let t = ResourceTracker::for_container("mesh_test");
        let mut cube = Mesh::box_mesh(1.0, 1.0, 1.0, t.clone()).unwrap();
        assert_eq!(cube.vertex_count(), 24);
        assert_eq!(cube.triangle_count(), 12);

        let sph = Mesh::sphere(0.5, 12, 24, t.clone()).unwrap();
        let cyl = Mesh::cylinder(0.3, 1.0, 16, true, t.clone()).unwrap();
        let cone = Mesh::cone(0.4, 0.8, 16, true, t.clone()).unwrap();
        let tor = Mesh::torus(1.0, 0.25, 16, 12, t.clone()).unwrap();
        let pl = Mesh::plane(4.0, 4.0, 2, 2, t.clone()).unwrap();
        let rev = Mesh::revolve(
            &[
                Vec2::new(0.2, -0.5),
                Vec2::new(0.5, 0.0),
                Vec2::new(0.1, 0.5),
            ],
            12,
            t.clone(),
        )
        .unwrap();
        let ext = Mesh::extrude(
            &[
                Vec2::new(-1.0, -0.3),
                Vec2::new(1.0, -0.3),
                Vec2::new(0.5, 0.4),
                Vec2::new(-0.6, 0.4),
            ],
            0.8,
            t.clone(),
        )
        .unwrap();
        assert!(sph.triangle_count() > 0 && cyl.triangle_count() > 0 && cone.triangle_count() > 0);
        assert!(tor.triangle_count() > 0 && pl.triangle_count() == 8);
        assert!(rev.triangle_count() > 0 && ext.triangle_count() >= 10);

        cube.merge(&ext, Some(Mat4::translation(0.0, 1.0, 0.0)), None)
            .unwrap();
        assert!(cube.triangle_count() > 12);
        assert!(Mesh::sphere(1.0, 500, 500, t).is_err());
    }
}
