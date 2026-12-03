//! Deterministic CPU 3D triangle rasterizer (`Scene3D`) featuring:
//! - Perspective & orthographic cameras (`look_at`, near/far planes)
//! - Homogeneous Sutherland-Hodgman near-plane clipping (`z + w >= 0`)
//! - Directional, point, and spot lights with 4-tap PCF shadow mapping
//! - Planar reflection pass with Fresnel mirror blending
//! - Instanced draw batches + voluntary fragment `Kernel` override
//! - Tile-binned `rayon` parallel rasterization with optional `2x2` SSAA/MSAA coverage & depth fog

use crate::render::budget::{RenderCaps, WorkBudget};
use crate::render::color::Rgba;
use crate::render::field::FieldSnapshot;
use crate::render::kernel::{CompiledKernel, KernelContext, KernelVmScratch, UniformVal};
use crate::render::math::{Mat4, Vec2, Vec3, Vec4, clamp, exp, floor, mix, pow, sqrt};
use crate::render::mesh::Mesh;
use crate::render::surface::Surface;
use rayon::prelude::*;
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub struct Camera3D {
    pub eye: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_y_deg: f32,
    pub near: f32,
    pub far: f32,
    pub ortho_half_height: Option<f32>,
}

impl Default for Camera3D {
    fn default() -> Self {
        Self {
            eye: Vec3::new(0.0, 1.5, 4.0),
            target: Vec3::ZERO,
            up: Vec3::new(0.0, 1.0, 0.0),
            fov_y_deg: 48.0,
            near: 0.1,
            far: 100.0,
            ortho_half_height: None,
        }
    }
}

impl Camera3D {
    pub fn view_matrix(&self) -> Mat4 {
        Mat4::look_at(self.eye, self.target, self.up)
    }

    pub fn proj_matrix(&self, aspect: f32) -> Mat4 {
        let a = aspect.max(0.05);
        if let Some(hh) = self.ortho_half_height {
            let hw = hh.abs().max(0.05) * a;
            Mat4::ortho(-hw, hw, -hh.abs(), hh.abs(), self.near, self.far)
        } else {
            Mat4::perspective(self.fov_y_deg.to_radians(), a, self.near, self.far)
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum LightKind {
    Directional {
        dir: Vec3,
        cast_shadow: bool,
    },
    Point {
        pos: Vec3,
        range: f32,
    },
    Spot {
        pos: Vec3,
        dir: Vec3,
        range: f32,
        inner_cos: f32,
        outer_cos: f32,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Light3D {
    pub kind: LightKind,
    pub color: Rgba,
    pub intensity: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Material3D {
    pub albedo: Rgba,
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: Rgba,
    pub specular: f32,
    pub cull_backfaces: bool,
    pub unlit: bool,
}

impl Default for Material3D {
    fn default() -> Self {
        Self {
            albedo: Rgba::new(0.82, 0.84, 0.88, 1.0),
            roughness: 0.45,
            metallic: 0.1,
            emissive: Rgba::TRANSPARENT,
            specular: 0.5,
            cull_backfaces: true,
            unlit: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ReflectionPlane {
    pub point: Vec3,
    pub normal: Vec3,
    pub reflectivity: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct FogSpec {
    pub color: Rgba,
    pub density: f32,
    pub start: f32,
    pub end: f32,
    pub exp_mode: bool,
}

#[derive(Debug, Clone)]
pub struct DrawCall3D {
    pub mesh: Arc<Mesh>,
    pub model: Mat4,
    pub material: Material3D,
    pub kernel: Option<Arc<CompiledKernel>>,
    pub uniforms: Vec<UniformVal>,
    pub fields: Vec<FieldSnapshot>,
    pub instances: Vec<(Mat4, Option<Rgba>)>,
}

/// Immediate/retained CPU 3D scene rasterizer targeting [`Surface`].
#[derive(Debug, Clone)]
pub struct Scene3D {
    pub camera: Camera3D,
    pub clear_color: Option<Rgba>,
    pub ambient_sky: Rgba,
    pub ambient_ground: Rgba,
    pub lights: Vec<Light3D>,
    pub reflection_plane: Option<ReflectionPlane>,
    pub fog: Option<FogSpec>,
    pub msaa_samples: u32,
    pub shadow_size: u32,
    pub draws: Vec<DrawCall3D>,
}

impl Default for Scene3D {
    fn default() -> Self {
        Self {
            camera: Camera3D::default(),
            clear_color: Some(Rgba::new(0.015, 0.02, 0.04, 1.0)),
            ambient_sky: Rgba::new(0.18, 0.22, 0.30, 1.0),
            ambient_ground: Rgba::new(0.06, 0.05, 0.07, 1.0),
            lights: Vec::new(),
            reflection_plane: None,
            fog: None,
            msaa_samples: 1,
            shadow_size: 256,
            draws: Vec::new(),
        }
    }
}

impl Scene3D {
    pub fn clear_draws(&mut self) {
        self.draws.clear();
        self.lights.clear();
    }

    pub fn add_light(&mut self, light: Light3D) -> Result<(), String> {
        let max_l = RenderCaps::default().max_lights;
        if self.lights.len() >= max_l {
            return Err(format!(
                "[SECURITY] Scene3D light count exceeds limit ({max_l})"
            ));
        }
        self.lights.push(light);
        Ok(())
    }

    pub fn draw(&mut self, call: DrawCall3D) {
        self.draws.push(call);
    }

    pub fn render(
        &self,
        surface: &mut Surface,
        budget: Option<&mut WorkBudget>,
    ) -> Result<(), String> {
        let w = surface.width;
        let h = surface.height;
        if w == 0 || h == 0 {
            return Ok(());
        }
        let tri_total: u64 = self
            .draws
            .iter()
            .map(|d| {
                let mult = d.instances.len().max(1) as u64;
                (d.mesh.triangle_count() as u64) * mult
            })
            .sum();
        let msaa = if self.msaa_samples >= 2 { 2u64 } else { 1u64 };
        if let Some(b) = budget {
            b.charge(
                (w as u64 * h as u64) + tri_total * 24 * msaa,
                "scene3d:render",
            )
            .map_err(|e| e.to_string())?;
        }

        if let Some(bg) = self.clear_color {
            surface.clear(bg);
        }
        if let Some(db) = surface.depth.as_mut() {
            db.fill(f32::INFINITY);
        }
        let pixels = (w as usize) * (h as usize);
        let mut depth_buf = vec![1.0f32; pixels];
        let mut world_pos_buf: Option<Vec<Vec3>> =
            if self.fog.is_some() || self.reflection_plane.is_some() {
                Some(vec![Vec3::ZERO; pixels])
            } else {
                None
            };

        // 1. Optional directional shadow map pass
        let shadow_map = self.build_shadow_map();

        // 2. Optional planar reflection pass (rendered with mirrored view matrix)
        let reflection_buf = self
            .reflection_plane
            .map(|plane| self.render_reflection_pass(w, h, plane, shadow_map.as_ref()));

        let aspect = (w as f32) / (h as f32);
        let view = self.camera.view_matrix();
        let proj = self.camera.proj_matrix(aspect);
        let vp = proj.mul_mat4(view);

        // 3. Transform, clip & bin triangles into 16px horizontal strips
        let projected =
            collect_projected_tris(&self.draws, vp, w, h, true, self.reflection_plane, false);

        let tile_h = 16usize;
        let num_tiles = (h as usize).div_ceil(tile_h);
        let mut tile_bins: Vec<Vec<usize>> = vec![Vec::new(); num_tiles];
        for (ti, tri) in projected.iter().enumerate() {
            let t0 = (tri.min_y.max(0) as usize) / tile_h;
            let t1 = ((tri.max_y.min(h as i32 - 1)).max(0) as usize) / tile_h;
            for bin in tile_bins
                .iter_mut()
                .take(t1.min(num_tiles - 1) + 1)
                .skip(t0)
            {
                bin.push(ti);
            }
        }

        let ssaa_2x2 = self.msaa_samples >= 2;
        let stride = w as usize;
        let ref_buf_slice = reflection_buf.as_deref();
        let refl_plane = self.reflection_plane;
        let shadow_ref = shadow_map.as_ref();

        // Rasterize each tile independently in parallel (`rayon`) -> ZERO races & deterministic
        let tile_outputs: Vec<TileResult> = (0..num_tiles)
            .into_par_iter()
            .map(|tile_idx| {
                let y0 = tile_idx * tile_h;
                let y1 = ((tile_idx + 1) * tile_h).min(h as usize);
                let rows = y1 - y0;
                let n_px = rows * stride;
                let mut col_tile = Vec::with_capacity(n_px);
                let mut dep_tile = vec![1.0f32; n_px];
                let mut nrm_tile = if surface.normal.is_some() {
                    Some(vec![[0.0f32, 0.0, 1.0]; n_px])
                } else {
                    None
                };
                let mut emi_tile = if surface.emissive.is_some() {
                    Some(vec![[0.0f32; 3]; n_px])
                } else {
                    None
                };
                let mut wpos_tile = vec![Vec3::ZERO; n_px];
                let mut hit_tile = vec![false; n_px];

                for py in y0..y1 {
                    let row_off = (py - y0) * stride;
                    let src_off = py * stride;
                    col_tile.extend_from_slice(&surface.rgba[src_off..(src_off + stride)]);
                    let _ = row_off;
                }
                let mut msaa_col: Vec<[Rgba; 4]> = if ssaa_2x2 {
                    col_tile.iter().map(|&c| [c; 4]).collect()
                } else {
                    Vec::new()
                };
                let mut msaa_dep: Vec<[f32; 4]> = if ssaa_2x2 {
                    vec![[1.0f32; 4]; n_px]
                } else {
                    Vec::new()
                };

                let mut kernel_scratch: Option<KernelVmScratch> = None;

                for &tri_idx in &tile_bins[tile_idx] {
                    let tri = &projected[tri_idx];
                    let draw = &self.draws[tri.draw_idx];
                    let bx0 = tri.min_x.max(0);
                    let bx1 = tri.max_x.min(w as i32 - 1);
                    let by0 = tri.min_y.max(y0 as i32);
                    let by1 = tri.max_y.min(y1 as i32 - 1);
                    if bx1 < bx0 || by1 < by0 {
                        continue;
                    }

                    let inv_area = 1.0 / tri.area;
                    for py in by0..=by1 {
                        let ly = (py as usize) - y0;
                        for px in bx0..=bx1 {
                            let idx = ly * stride + (px as usize);
                            let mut pass_mask = 0u8;
                            let mut sub_z = [1.0f32; 4];
                            let (fx, fy, z, z_min) = if !ssaa_2x2 {
                                let x = px as f32 + 0.5;
                                let y = py as f32 + 0.5;
                                if !tri_contains(tri, x, y, tri.area) {
                                    continue;
                                }
                                let w0s = edge_fn(tri.s[1], tri.s[2], x, y) * inv_area;
                                let w1s = edge_fn(tri.s[2], tri.s[0], x, y) * inv_area;
                                let w2s = 1.0 - w0s - w1s;
                                let zs = tri.z[0] * w0s + tri.z[1] * w1s + tri.z[2] * w2s;
                                if !(0.0..=1.0).contains(&zs) || zs >= dep_tile[idx] {
                                    continue;
                                }
                                (x, y, zs, zs)
                            } else {
                                const OFF: [(f32, f32); 4] =
                                    [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
                                let mut hits = 0u8;
                                let mut avg_x = 0.0f32;
                                let mut avg_y = 0.0f32;
                                let mut min_zs = 1.0f32;
                                for (si, &(ox, oy)) in OFF.iter().enumerate() {
                                    let sx = px as f32 + ox;
                                    let sy = py as f32 + oy;
                                    if tri_contains(tri, sx, sy, tri.area) {
                                        let w0s = edge_fn(tri.s[1], tri.s[2], sx, sy) * inv_area;
                                        let w1s = edge_fn(tri.s[2], tri.s[0], sx, sy) * inv_area;
                                        let w2s = 1.0 - w0s - w1s;
                                        let zs = tri.z[0] * w0s + tri.z[1] * w1s + tri.z[2] * w2s;
                                        if (0.0..=1.0).contains(&zs) && zs < msaa_dep[idx][si] {
                                            pass_mask |= 1u8 << si;
                                            sub_z[si] = zs;
                                            min_zs = min_zs.min(zs);
                                            hits += 1;
                                            avg_x += sx;
                                            avg_y += sy;
                                        }
                                    }
                                }
                                if hits == 0 {
                                    continue;
                                }
                                let inv_h = 1.0 / (hits as f32);
                                (avg_x * inv_h, avg_y * inv_h, min_zs, min_zs)
                            };

                            let w0 = edge_fn(tri.s[1], tri.s[2], fx, fy) * inv_area;
                            let w1 = edge_fn(tri.s[2], tri.s[0], fx, fy) * inv_area;
                            let w2 = 1.0 - w0 - w1;
                            let denom = w0 * tri.inv_w[0] + w1 * tri.inv_w[1] + w2 * tri.inv_w[2];
                            if denom <= 1e-8 {
                                continue;
                            }
                            let b0 = (w0 * tri.inv_w[0]) / denom;
                            let b1 = (w1 * tri.inv_w[1]) / denom;
                            let b2 = 1.0 - b0 - b1;

                            // Perspective-corrected attributes
                            let wpos = tri.wpos[0] * b0 + tri.wpos[1] * b1 + tri.wpos[2] * b2;
                            let raw_nrm = tri.wnrm[0] * b0 + tri.wnrm[1] * b1 + tri.wnrm[2] * b2;
                            let wnrm = if raw_nrm.length_sq() > 1e-10 {
                                raw_nrm.normalize()
                            } else {
                                Vec3::new(0.0, 1.0, 0.0)
                            };
                            let uv = tri.uv[0] * b0 + tri.uv[1] * b1 + tri.uv[2] * b2;
                            let vcol = Rgba::new(
                                tri.col[0].r * b0 + tri.col[1].r * b1 + tri.col[2].r * b2,
                                tri.col[0].g * b0 + tri.col[1].g * b1 + tri.col[2].g * b2,
                                tri.col[0].b * b0 + tri.col[1].b * b1 + tri.col[2].b * b2,
                                tri.col[0].a * b0 + tri.col[1].a * b1 + tri.col[2].a * b2,
                            );

                            let mut mat = draw.material;
                            mat.albedo = Rgba::new(
                                mat.albedo.r * vcol.r * tri.inst_tint.r,
                                mat.albedo.g * vcol.g * tri.inst_tint.g,
                                mat.albedo.b * vcol.b * tri.inst_tint.b,
                                mat.albedo.a * vcol.a * tri.inst_tint.a,
                            );
                            if mat.albedo.a <= 1e-3 {
                                continue;
                            }

                            let lit_col = if let Some(ref k) = draw.kernel {
                                let sc = kernel_scratch
                                    .get_or_insert_with(|| KernelVmScratch::for_kernel(k));
                                k.prepare(&draw.uniforms, sc);
                                let ctx = KernelContext {
                                    uv: [uv.x, uv.y],
                                    xy: [fx, fy],
                                    pos: [wpos.x, wpos.y, wpos.z],
                                    size: [w as f32, h as f32],
                                    aspect,
                                    cell: [0.0, 0.0],
                                    normal: [wnrm.x, wnrm.y, wnrm.z],
                                    depth: z,
                                    emissive: [mat.emissive.r, mat.emissive.g, mat.emissive.b],
                                    color: [mat.albedo.r, mat.albedo.g, mat.albedo.b, mat.albedo.a],
                                    vel: [0.0; 3],
                                    life: 1.0,
                                    seed: 0.0,
                                    id: tri.draw_idx as f32,
                                    uniforms: &draw.uniforms,
                                    src_surface: None,
                                    fields: &draw.fields,
                                };
                                k.eval_dynamic(&ctx, sc).color
                            } else {
                                shade_fragment(
                                    wpos,
                                    wnrm,
                                    self.camera.eye,
                                    &mat,
                                    self.ambient_sky,
                                    self.ambient_ground,
                                    &self.lights,
                                    shadow_ref,
                                )
                            };

                            // Planar mirror blend if fragment sits on reflection plane
                            let final_col =
                                if let (Some(plane), Some(rbuf)) = (refl_plane, ref_buf_slice) {
                                    let dist_plane = (wpos - plane.point).dot(plane.normal).abs();
                                    if dist_plane < 0.04 && wnrm.dot(plane.normal) > 0.85 {
                                        let refl_px = rbuf[(py as usize) * stride + (px as usize)];
                                        let view_dir = (self.camera.eye - wpos).normalize();
                                        let ndotv = view_dir.dot(wnrm).clamp(0.0, 1.0);
                                        let fres = plane.reflectivity
                                            * (0.25 + 0.75 * pow(1.0 - ndotv, 3.0));
                                        Rgba::new(
                                            mix(lit_col.r, refl_px.r, fres),
                                            mix(lit_col.g, refl_px.g, fres),
                                            mix(lit_col.b, refl_px.b, fres),
                                            lit_col.a,
                                        )
                                    } else {
                                        lit_col
                                    }
                                } else {
                                    lit_col
                                };

                            if !ssaa_2x2 {
                                if final_col.a >= 0.999 {
                                    dep_tile[idx] = z;
                                    col_tile[idx] = final_col;
                                } else {
                                    let a = final_col.a.clamp(0.0, 1.0);
                                    let bg = col_tile[idx];
                                    col_tile[idx] = Rgba::new(
                                        mix(bg.r, final_col.r, a),
                                        mix(bg.g, final_col.g, a),
                                        mix(bg.b, final_col.b, a),
                                        (bg.a + a * (1.0 - bg.a)).min(1.0),
                                    );
                                }
                            } else {
                                for si in 0..4 {
                                    if (pass_mask & (1u8 << si)) != 0 {
                                        if final_col.a >= 0.999 {
                                            msaa_dep[idx][si] = sub_z[si];
                                            msaa_col[idx][si] = final_col;
                                        } else {
                                            let a = final_col.a.clamp(0.0, 1.0);
                                            let bg = msaa_col[idx][si];
                                            msaa_col[idx][si] = Rgba::new(
                                                mix(bg.r, final_col.r, a),
                                                mix(bg.g, final_col.g, a),
                                                mix(bg.b, final_col.b, a),
                                                (bg.a + a * (1.0 - bg.a)).min(1.0),
                                            );
                                        }
                                    }
                                }
                                dep_tile[idx] = dep_tile[idx].min(z_min);
                            }
                            hit_tile[idx] = true;
                            wpos_tile[idx] = wpos;
                            if let Some(ref mut nt) = nrm_tile {
                                nt[idx] = [wnrm.x, wnrm.y, wnrm.z];
                            }
                            if let Some(ref mut et) = emi_tile {
                                et[idx] = [mat.emissive.r, mat.emissive.g, mat.emissive.b];
                            }
                        }
                    }
                }

                if ssaa_2x2 {
                    for (idx, dst) in col_tile.iter_mut().enumerate() {
                        let s = &msaa_col[idx];
                        *dst = Rgba::new(
                            (s[0].r + s[1].r + s[2].r + s[3].r) * 0.25,
                            (s[0].g + s[1].g + s[2].g + s[3].g) * 0.25,
                            (s[0].b + s[1].b + s[2].b + s[3].b) * 0.25,
                            (s[0].a + s[1].a + s[2].a + s[3].a) * 0.25,
                        );
                    }
                }

                TileResult {
                    y0,
                    rows,
                    col_tile,
                    dep_tile,
                    nrm_tile,
                    emi_tile,
                    wpos_tile,
                    hit_tile,
                }
            })
            .collect();

        // Write tile results deterministically back into Surface
        for tr in tile_outputs {
            let off = tr.y0 * stride;
            let len = tr.rows * stride;
            surface.rgba[off..(off + len)].copy_from_slice(&tr.col_tile);
            depth_buf[off..(off + len)].copy_from_slice(&tr.dep_tile);
            if let (Some(dst_d), true) = (surface.depth.as_mut(), true) {
                dst_d[off..(off + len)].copy_from_slice(&tr.dep_tile);
            }
            if let (Some(dst_n), Some(src_n)) = (surface.normal.as_mut(), tr.nrm_tile.as_ref()) {
                dst_n[off..(off + len)].copy_from_slice(src_n);
            }
            if let (Some(dst_e), Some(src_e)) = (surface.emissive.as_mut(), tr.emi_tile.as_ref()) {
                dst_e[off..(off + len)].copy_from_slice(src_e);
            }
            if let Some(ref mut wp) = world_pos_buf {
                for i in 0..len {
                    if tr.hit_tile[i] {
                        wp[off + i] = tr.wpos_tile[i];
                    }
                }
            }
        }

        // 4. Depth-based volumetric/linear/exp fog pass
        if let (Some(fog), Some(wp)) = (self.fog, world_pos_buf.as_ref()) {
            let eye = self.camera.eye;
            surface
                .rgba
                .par_iter_mut()
                .enumerate()
                .for_each(|(idx, col)| {
                    if depth_buf[idx] >= 0.9999 {
                        return;
                    }
                    let dist = (wp[idx] - eye).length();
                    let factor = if fog.exp_mode {
                        1.0 - exp(-(dist * fog.density).max(0.0))
                    } else {
                        clamp(
                            (dist - fog.start) / (fog.end - fog.start).max(1e-4),
                            0.0,
                            1.0,
                        )
                    };
                    *col = Rgba::new(
                        mix(col.r, fog.color.r, factor),
                        mix(col.g, fog.color.g, factor),
                        mix(col.b, fog.color.b, factor),
                        col.a,
                    );
                });
        }

        Ok(())
    }

    fn build_shadow_map(&self) -> Option<ShadowMap> {
        let dir_light = self.lights.iter().find_map(|l| match l.kind {
            LightKind::Directional {
                dir,
                cast_shadow: true,
            } => Some(dir.normalize()),
            _ => None,
        })?;

        let sz = self.shadow_size.clamp(64, 1024);
        let light_pos = self.camera.target + dir_light * 14.0;
        let up = if dir_light.y.abs() > 0.95 {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let lv = Mat4::look_at(light_pos, self.camera.target, up);
        let lp = Mat4::ortho(-7.5, 7.5, -7.5, 7.5, 0.5, 32.0);
        let lvp = lp.mul_mat4(lv);

        let tris = collect_projected_tris(&self.draws, lvp, sz, sz, false, None, true);
        let mut depth = vec![1.0f32; (sz as usize) * (sz as usize)];

        for tri in &tris {
            let bx0 = tri.min_x.max(0);
            let bx1 = tri.max_x.min(sz as i32 - 1);
            let by0 = tri.min_y.max(0);
            let by1 = tri.max_y.min(sz as i32 - 1);
            if bx1 < bx0 || by1 < by0 {
                continue;
            }
            let inv_area = 1.0 / tri.area;
            for py in by0..=by1 {
                let fy = py as f32 + 0.5;
                for px in bx0..=bx1 {
                    let fx = px as f32 + 0.5;
                    if !tri_contains(tri, fx, fy, tri.area) {
                        continue;
                    }
                    let w0 = edge_fn(tri.s[1], tri.s[2], fx, fy) * inv_area;
                    let w1 = edge_fn(tri.s[2], tri.s[0], fx, fy) * inv_area;
                    let w2 = 1.0 - w0 - w1;
                    let z = tri.z[0] * w0 + tri.z[1] * w1 + tri.z[2] * w2;
                    let idx = (py as usize) * (sz as usize) + (px as usize);
                    if (0.0..=1.0).contains(&z) && z < depth[idx] {
                        depth[idx] = z;
                    }
                }
            }
        }
        Some(ShadowMap {
            size: sz,
            light_vp: lvp,
            depth,
        })
    }

    fn render_reflection_pass(
        &self,
        w: u32,
        h: u32,
        plane: ReflectionPlane,
        shadow_map: Option<&ShadowMap>,
    ) -> Vec<Rgba> {
        let aspect = (w as f32) / (h as f32);
        let refl_m = reflection_matrix(plane.point, plane.normal);
        let view = self.camera.view_matrix().mul_mat4(refl_m);
        let proj = self.camera.proj_matrix(aspect);
        let vp = proj.mul_mat4(view);

        let refl_eye = refl_m.transform_point(self.camera.eye);
        let tris = collect_projected_tris(&self.draws, vp, w, h, false, Some(plane), false);
        let n = (w as usize) * (h as usize);
        let mut color = vec![self.clear_color.unwrap_or(Rgba::BLACK); n];
        let mut zbuf = vec![1.0f32; n];
        let stride = w as usize;

        for tri in &tris {
            // Skip fragments belonging to the reflector plane itself to prevent self-reflection z-fighting
            let tri_avg_dist = ((tri.wpos[0] - plane.point).dot(plane.normal).abs()
                + (tri.wpos[1] - plane.point).dot(plane.normal).abs()
                + (tri.wpos[2] - plane.point).dot(plane.normal).abs())
                / 3.0;
            let nrm_avg = (tri.wnrm[0] + tri.wnrm[1] + tri.wnrm[2]).normalize();
            if tri_avg_dist < 0.03 && nrm_avg.dot(plane.normal) > 0.85 {
                continue;
            }
            let draw = &self.draws[tri.draw_idx];
            let bx0 = tri.min_x.max(0);
            let bx1 = tri.max_x.min(w as i32 - 1);
            let by0 = tri.min_y.max(0);
            let by1 = tri.max_y.min(h as i32 - 1);
            let inv_area = 1.0 / tri.area;
            for py in by0..=by1 {
                let fy = py as f32 + 0.5;
                for px in bx0..=bx1 {
                    let fx = px as f32 + 0.5;
                    if !tri_contains(tri, fx, fy, tri.area) {
                        continue;
                    }
                    let w0 = edge_fn(tri.s[1], tri.s[2], fx, fy) * inv_area;
                    let w1 = edge_fn(tri.s[2], tri.s[0], fx, fy) * inv_area;
                    let w2 = 1.0 - w0 - w1;
                    let denom = w0 * tri.inv_w[0] + w1 * tri.inv_w[1] + w2 * tri.inv_w[2];
                    if denom <= 1e-8 {
                        continue;
                    }
                    let b0 = (w0 * tri.inv_w[0]) / denom;
                    let b1 = (w1 * tri.inv_w[1]) / denom;
                    let b2 = 1.0 - b0 - b1;
                    let z = tri.z[0] * w0 + tri.z[1] * w1 + tri.z[2] * w2;
                    let idx = (py as usize) * stride + (px as usize);
                    if !(0.0..=1.0).contains(&z) || z >= zbuf[idx] {
                        continue;
                    }
                    let wpos = tri.wpos[0] * b0 + tri.wpos[1] * b1 + tri.wpos[2] * b2;
                    if (wpos - plane.point).dot(plane.normal) < -0.02 {
                        continue;
                    }
                    let wnrm = (tri.wnrm[0] * b0 + tri.wnrm[1] * b1 + tri.wnrm[2] * b2).normalize();
                    zbuf[idx] = z;
                    let mut mat = draw.material;
                    mat.albedo = Rgba::new(
                        mat.albedo.r * tri.inst_tint.r,
                        mat.albedo.g * tri.inst_tint.g,
                        mat.albedo.b * tri.inst_tint.b,
                        mat.albedo.a * tri.inst_tint.a,
                    );
                    color[idx] = shade_fragment(
                        wpos,
                        wnrm,
                        refl_eye,
                        &mat,
                        self.ambient_sky,
                        self.ambient_ground,
                        &self.lights,
                        shadow_map,
                    );
                }
            }
        }
        color
    }
}

struct TileResult {
    y0: usize,
    rows: usize,
    col_tile: Vec<Rgba>,
    dep_tile: Vec<f32>,
    nrm_tile: Option<Vec<[f32; 3]>>,
    emi_tile: Option<Vec<[f32; 3]>>,
    wpos_tile: Vec<Vec3>,
    hit_tile: Vec<bool>,
}

struct ShadowMap {
    size: u32,
    light_vp: Mat4,
    depth: Vec<f32>,
}

impl ShadowMap {
    fn sample_pcf4(&self, world_pos: Vec3, wnrm: Vec3, ldir: Vec3) -> f32 {
        let clip = self.light_vp.mul_vec4(world_pos.extend(1.0));
        if clip.w.abs() < 1e-6 {
            return 1.0;
        }
        let ndc = Vec3::new(clip.x / clip.w, clip.y / clip.w, clip.z / clip.w);
        let u = ndc.x * 0.5 + 0.5;
        let v = 0.5 - ndc.y * 0.5;
        let z = ndc.z * 0.5 + 0.5;
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) || !(0.0..=1.0).contains(&z) {
            return 1.0;
        }
        let bias = (0.004 * (1.0 - wnrm.dot(ldir).clamp(0.0, 1.0))).max(0.0025);
        let sz = self.size as i32;
        let px = floor(u * sz as f32) as i32;
        let py = floor(v * sz as f32) as i32;
        let mut lit = 0.0f32;
        const TAPS: [(i32, i32); 4] = [(0, 0), (1, 0), (0, 1), (1, 1)];
        for &(ox, oy) in &TAPS {
            let sx = (px + ox).clamp(0, sz - 1) as usize;
            let sy = (py + oy).clamp(0, sz - 1) as usize;
            let map_d = self.depth[sy * (self.size as usize) + sx];
            if z - bias <= map_d {
                lit += 0.25;
            }
        }
        lit
    }
}

#[derive(Clone, Copy)]
struct ProjectedTri {
    draw_idx: usize,
    inst_tint: Rgba,
    s: [(f32, f32); 3],
    z: [f32; 3],
    inv_w: [f32; 3],
    wpos: [Vec3; 3],
    wnrm: [Vec3; 3],
    uv: [Vec2; 3],
    col: [Rgba; 3],
    area: f32,
    min_x: i32,
    max_x: i32,
    min_y: i32,
    max_y: i32,
}

#[derive(Clone, Copy)]
struct ClipVertex {
    clip: Vec4,
    wpos: Vec3,
    wnrm: Vec3,
    uv: Vec2,
    col: Rgba,
}

impl ClipVertex {
    fn lerp(a: Self, b: Self, t: f32) -> Self {
        Self {
            clip: Vec4::new(
                mix(a.clip.x, b.clip.x, t),
                mix(a.clip.y, b.clip.y, t),
                mix(a.clip.z, b.clip.z, t),
                mix(a.clip.w, b.clip.w, t),
            ),
            wpos: a.wpos.lerp(b.wpos, t),
            wnrm: a.wnrm.lerp(b.wnrm, t).normalize(),
            uv: a.uv.lerp(b.uv, t),
            col: a.col.lerp_linear(b.col, t),
        }
    }
}

fn collect_projected_tris(
    draws: &[DrawCall3D],
    vp: Mat4,
    w: u32,
    h: u32,
    respect_cull: bool,
    _refl_plane: Option<ReflectionPlane>,
    is_shadow: bool,
) -> Vec<ProjectedTri> {
    let mut out = Vec::new();
    let fw = w as f32;
    let fh = h as f32;

    for (draw_idx, dc) in draws.iter().enumerate() {
        let cull = respect_cull && dc.material.cull_backfaces;
        let single = [(dc.model, None)];
        let inst_list: &[(Mat4, Option<Rgba>)] = if dc.instances.is_empty() {
            &single
        } else {
            &dc.instances
        };

        for &(inst_mat, tint_opt) in inst_list {
            let model = if dc.instances.is_empty() {
                dc.model
            } else {
                dc.model.mul_mat4(inst_mat)
            };
            let mvp = vp.mul_mat4(model);
            let tint = tint_opt.unwrap_or(Rgba::WHITE);

            let verts = &dc.mesh.vertices;
            let inds = &dc.mesh.indices;

            for tri in inds.chunks_exact(3) {
                let v0 = verts[tri[0] as usize];
                let v1 = verts[tri[1] as usize];
                let v2 = verts[tri[2] as usize];

                let make_cv = |v: crate::render::mesh::Vertex| -> ClipVertex {
                    let wp = model.transform_point(v.pos);
                    let wn = model.transform_vector(v.normal).normalize();
                    ClipVertex {
                        clip: mvp.mul_vec4(v.pos.extend(1.0)),
                        wpos: wp,
                        wnrm: wn,
                        uv: v.uv,
                        col: v.color,
                    }
                };
                let poly = [make_cv(v0), make_cv(v1), make_cv(v2)];

                // Clip against homogeneous near plane (`clip.z + clip.w >= 0`)
                let mut clipped = [poly[0]; 4];
                let n_clip = clip_near_plane(&poly, &mut clipped);
                if n_clip < 3 {
                    continue;
                }
                for fan in 1..(n_clip - 1) {
                    let cv = [clipped[0], clipped[fan], clipped[fan + 1]];
                    let mut s = [(0.0f32, 0.0f32); 3];
                    let mut z = [0.0f32; 3];
                    let mut inv_w = [0.0f32; 3];
                    for k in 0..3 {
                        let cw = cv[k].clip.w.max(1e-5);
                        let iw = 1.0 / cw;
                        inv_w[k] = iw;
                        let nx = cv[k].clip.x * iw;
                        let ny = cv[k].clip.y * iw;
                        let nz = cv[k].clip.z * iw;
                        s[k] = ((nx * 0.5 + 0.5) * fw, (0.5 - ny * 0.5) * fh);
                        z[k] = nz * 0.5 + 0.5;
                    }
                    let area = edge_fn(s[0], s[1], s[2].0, s[2].1);
                    if area.abs() < 1e-4 {
                        continue;
                    }
                    // CCW OpenGL front faces project with area < 0 in +Y-down screen space
                    if cull && !is_shadow && area >= 0.0 {
                        continue;
                    }
                    let min_x = floor(s[0].0.min(s[1].0).min(s[2].0)) as i32;
                    let max_x = s[0].0.max(s[1].0).max(s[2].0).ceil() as i32;
                    let min_y = floor(s[0].1.min(s[1].1).min(s[2].1)) as i32;
                    let max_y = s[0].1.max(s[1].1).max(s[2].1).ceil() as i32;
                    if max_x < 0 || min_x >= w as i32 || max_y < 0 || min_y >= h as i32 {
                        continue;
                    }
                    out.push(ProjectedTri {
                        draw_idx,
                        inst_tint: tint,
                        s,
                        z,
                        inv_w,
                        wpos: [cv[0].wpos, cv[1].wpos, cv[2].wpos],
                        wnrm: [cv[0].wnrm, cv[1].wnrm, cv[2].wnrm],
                        uv: [cv[0].uv, cv[1].uv, cv[2].uv],
                        col: [cv[0].col, cv[1].col, cv[2].col],
                        area,
                        min_x,
                        max_x,
                        min_y,
                        max_y,
                    });
                }
            }
        }
    }
    out
}

fn clip_near_plane(poly: &[ClipVertex; 3], out: &mut [ClipVertex; 4]) -> usize {
    let mut count = 0usize;
    let dist = |v: &ClipVertex| v.clip.z + v.clip.w;
    for i in 0..3 {
        let a = poly[i];
        let b = poly[(i + 1) % 3];
        let da = dist(&a);
        let db = dist(&b);
        let ina = da >= 0.0;
        let inb = db >= 0.0;
        if ina && inb {
            if count < 4 {
                out[count] = b;
                count += 1;
            }
        } else if ina && !inb {
            let t = clamp(da / (da - db), 0.0, 1.0);
            if count < 4 {
                out[count] = ClipVertex::lerp(a, b, t);
                count += 1;
            }
        } else if !ina && inb {
            let t = clamp(da / (da - db), 0.0, 1.0);
            if count < 4 {
                out[count] = ClipVertex::lerp(a, b, t);
                count += 1;
            }
            if count < 4 {
                out[count] = b;
                count += 1;
            }
        }
    }
    count
}

#[inline(always)]
fn edge_fn(a: (f32, f32), b: (f32, f32), x: f32, y: f32) -> f32 {
    (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0)
}

#[inline(always)]
fn tri_contains(tri: &ProjectedTri, x: f32, y: f32, area: f32) -> bool {
    let e0 = edge_fn(tri.s[0], tri.s[1], x, y);
    let e1 = edge_fn(tri.s[1], tri.s[2], x, y);
    let e2 = edge_fn(tri.s[2], tri.s[0], x, y);
    let tol = area.abs() * 1e-5;
    if area < 0.0 {
        e0 <= tol && e1 <= tol && e2 <= tol
    } else {
        e0 >= -tol && e1 >= -tol && e2 >= -tol
    }
}

#[allow(clippy::too_many_arguments)]
fn shade_fragment(
    wpos: Vec3,
    wnrm: Vec3,
    eye: Vec3,
    mat: &Material3D,
    ambient_sky: Rgba,
    ambient_ground: Rgba,
    lights: &[Light3D],
    shadow_map: Option<&ShadowMap>,
) -> Rgba {
    if mat.unlit {
        return Rgba::new(
            mat.albedo.r + mat.emissive.r,
            mat.albedo.g + mat.emissive.g,
            mat.albedo.b + mat.emissive.b,
            mat.albedo.a,
        );
    }

    let hemi = wnrm.y * 0.5 + 0.5;
    let amb = ambient_ground.lerp_linear(ambient_sky, hemi);
    let mut r = mat.albedo.r * amb.r + mat.emissive.r;
    let mut g = mat.albedo.g * amb.g + mat.emissive.g;
    let mut b = mat.albedo.b * amb.b + mat.emissive.b;

    let view_dir = (eye - wpos).normalize();
    let shininess = mix(96.0, 6.0, mat.roughness.clamp(0.02, 1.0));
    let metallic = mat.metallic.clamp(0.0, 1.0);
    let spec_base = Rgba::new(
        mix(mat.specular * 0.08, mat.albedo.r, metallic),
        mix(mat.specular * 0.08, mat.albedo.g, metallic),
        mix(mat.specular * 0.08, mat.albedo.b, metallic),
        1.0,
    );

    let mut shadow_used = false;
    for l in lights {
        let (ldir, atten, cast_sh) = match l.kind {
            LightKind::Directional { dir, cast_shadow } => {
                (dir.normalize(), l.intensity, cast_shadow)
            }
            LightKind::Point { pos, range } => {
                let d = pos - wpos;
                let dist = sqrt(d.length_sq()).max(1e-4);
                let fall = clamp(1.0 - dist / range.max(0.1), 0.0, 1.0);
                (d / dist, l.intensity * fall * fall, false)
            }
            LightKind::Spot {
                pos,
                dir,
                range,
                inner_cos,
                outer_cos,
            } => {
                let d = pos - wpos;
                let dist = sqrt(d.length_sq()).max(1e-4);
                let lvec = d / dist;
                let fall = clamp(1.0 - dist / range.max(0.1), 0.0, 1.0);
                let cone = (-lvec).dot(dir.normalize());
                let spot = clamp(
                    (cone - outer_cos) / (inner_cos - outer_cos).max(1e-4),
                    0.0,
                    1.0,
                );
                (lvec, l.intensity * fall * fall * spot, false)
            }
        };
        if atten <= 1e-4 {
            continue;
        }
        let sh = if cast_sh && !shadow_used {
            shadow_used = true;
            shadow_map
                .map(|sm| sm.sample_pcf4(wpos, wnrm, ldir))
                .unwrap_or(1.0)
        } else {
            1.0
        };
        let ndotl = wnrm.dot(ldir).max(0.0) * atten * sh;
        let half_v = (ldir + view_dir).normalize();
        let spec = pow(wnrm.dot(half_v).max(0.0), shininess) * atten * sh;
        let diff_scale = 1.0 - 0.65 * metallic;
        r += (mat.albedo.r * l.color.r * ndotl * diff_scale) + spec_base.r * l.color.r * spec;
        g += (mat.albedo.g * l.color.g * ndotl * diff_scale) + spec_base.g * l.color.g * spec;
        b += (mat.albedo.b * l.color.b * ndotl * diff_scale) + spec_base.b * l.color.b * spec;
    }

    Rgba::new(r, g, b, mat.albedo.a)
}

fn reflection_matrix(p: Vec3, n_in: Vec3) -> Mat4 {
    let n = n_in.normalize();
    let d = -n.dot(p);
    Mat4 {
        cols: [
            [
                1.0 - 2.0 * n.x * n.x,
                -2.0 * n.y * n.x,
                -2.0 * n.z * n.x,
                0.0,
            ],
            [
                -2.0 * n.x * n.y,
                1.0 - 2.0 * n.y * n.y,
                -2.0 * n.z * n.y,
                0.0,
            ],
            [
                -2.0 * n.x * n.z,
                -2.0 * n.y * n.z,
                1.0 - 2.0 * n.z * n.z,
                0.0,
            ],
            [-2.0 * n.x * d, -2.0 * n.y * d, -2.0 * n.z * d, 1.0],
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::budget::ResourceTracker;
    use crate::render::surface::SurfaceChannelsSpec;

    #[test]
    fn scene3d_renders_cube_shadow_and_planar_reflection_cleanly() {
        let tr = ResourceTracker::for_container("scene3d_test");
        let cube = Arc::new(Mesh::box_mesh(1.2, 1.2, 1.2, tr.clone()).unwrap());
        let floor = Arc::new(Mesh::plane(8.0, 8.0, 4, 4, tr.clone()).unwrap());

        let mut scene = Scene3D {
            camera: Camera3D {
                eye: Vec3::new(2.2, 1.9, 3.0),
                target: Vec3::new(0.0, 0.4, 0.0),
                ..Default::default()
            },
            msaa_samples: 2,
            reflection_plane: Some(ReflectionPlane {
                point: Vec3::ZERO,
                normal: Vec3::new(0.0, 1.0, 0.0),
                reflectivity: 0.45,
            }),
            fog: Some(FogSpec {
                color: Rgba::new(0.02, 0.03, 0.06, 1.0),
                density: 0.06,
                start: 3.0,
                end: 18.0,
                exp_mode: true,
            }),
            ..Default::default()
        };
        scene
            .add_light(Light3D {
                kind: LightKind::Directional {
                    dir: Vec3::new(0.6, 0.9, 0.4),
                    cast_shadow: true,
                },
                color: Rgba::new(1.0, 0.95, 0.9, 1.0),
                intensity: 1.2,
            })
            .unwrap();
        scene.draw(DrawCall3D {
            mesh: floor,
            model: Mat4::IDENTITY,
            material: Material3D {
                albedo: Rgba::new(0.12, 0.14, 0.18, 1.0),
                roughness: 0.2,
                ..Default::default()
            },
            kernel: None,
            uniforms: Vec::new(),
            fields: Vec::new(),
            instances: Vec::new(),
        });
        scene.draw(DrawCall3D {
            mesh: cube,
            model: Mat4::translation(0.0, 0.65, 0.0).mul_mat4(Mat4::rotation_y(0.5)),
            material: Material3D {
                albedo: Rgba::new(0.25, 0.65, 0.95, 1.0),
                roughness: 0.3,
                ..Default::default()
            },
            kernel: None,
            uniforms: Vec::new(),
            fields: Vec::new(),
            instances: Vec::new(),
        });

        let mut surf = Surface::new(
            128,
            64,
            1.0,
            SurfaceChannelsSpec {
                depth: true,
                normal: true,
                ..Default::default()
            },
            tr,
        )
        .unwrap();
        scene.render(&mut surf, None).unwrap();

        let lit_pixels = surf.rgba.iter().filter(|c| c.b > 0.25 && c.r < 0.5).count();
        assert!(
            lit_pixels > 40,
            "expected visible lit cube pixels, got {lit_pixels}"
        );
    }
}
