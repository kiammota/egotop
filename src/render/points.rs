//! High-throughput Struct-of-Arrays (SoA) particle buffer (`Points`) supporting
//! 50k+ particle simulation, deterministic depth sorting, SDF/Field coupling, and
//! strip-parallel anti-aliased dot/disc/streak rendering onto `Surface` & `CellLayer`.

use crate::render::budget::{RenderCaps, ResourceTracker, TrackedAllocation, WorkBudget};
use crate::render::cells::{CellBlend, CellLayer, GlyphSet, glyph_for_angle};
use crate::render::color::Rgba;
use crate::render::field::FieldSnapshot;
use crate::render::kernel::{CompiledKernel, KernelContext, KernelVmScratch, UniformVal};
use crate::render::math::{Vec3, atan2, clamp, floor, sqrt};
use crate::render::noise::Pcg32;
use crate::render::surface::{BlendMode, Surface};
use rayon::prelude::*;

pub const BYTES_PER_POINT: usize = 68; // 16 x f32 (64B) + 4B char glyph

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PointShape {
    Dot,
    Disc,
    #[default]
    Streak,
    Line,
}

impl PointShape {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dot" | "point" => Ok(Self::Dot),
            "disc" | "circle" => Ok(Self::Disc),
            "streak" => Ok(Self::Streak),
            "line" => Ok(Self::Line),
            other => Err(format!(
                "Invalid point shape '{other}' (expected dot, disc, streak, or line)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PointCoordSpace {
    #[default]
    Uv,
    Pixel,
    Ndc,
}

impl PointCoordSpace {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "uv" | "normalized" => Ok(Self::Uv),
            "pixel" | "px" | "screen" => Ok(Self::Pixel),
            "ndc" => Ok(Self::Ndc),
            other => Err(format!(
                "Invalid coord space '{other}' (expected uv, pixel, or ndc)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoundsMode {
    #[default]
    None,
    Wrap,
    Clamp,
    Kill,
}

impl BoundsMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "wrap" | "repeat" => Ok(Self::Wrap),
            "clamp" => Ok(Self::Clamp),
            "kill" | "despawn" => Ok(Self::Kill),
            other => Err(format!(
                "Invalid bounds mode '{other}' (expected none, wrap, clamp, or kill)"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PointEmitSpec {
    pub pos: Vec3,
    pub vel: Vec3,
    pub color: Rgba,
    pub size: f32,
    pub life: f32,
    pub seed: f32,
    pub custom0: f32,
    pub custom1: f32,
    pub glyph: char,
}

impl Default for PointEmitSpec {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            vel: Vec3::ZERO,
            color: Rgba::WHITE,
            size: 1.0,
            life: 1.0,
            seed: 0.0,
            custom0: 0.0,
            custom1: 0.0,
            glyph: '.',
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PointsStepOpts {
    pub dt: f32,
    pub gravity: Vec3,
    pub drag: f32,
    pub bounds: BoundsMode,
    pub field_strength: f32,
    pub age_life: bool,
    pub restitution: f32,
    pub kill_on_hit: bool,
}

impl Default for PointsStepOpts {
    fn default() -> Self {
        Self {
            dt: 1.0 / 60.0,
            gravity: Vec3::ZERO,
            drag: 0.0,
            bounds: BoundsMode::None,
            field_strength: 1.0,
            age_life: true,
            restitution: 0.4,
            kill_on_hit: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PointsRenderOpts {
    pub shape: PointShape,
    pub coord_space: PointCoordSpace,
    pub blend: BlendMode,
    pub opacity: f32,
    pub streak_scale: f32,
    pub size_scale: f32,
    pub max_streak_px: f32,
    pub fade_with_life: bool,
}

impl Default for PointsRenderOpts {
    fn default() -> Self {
        Self {
            shape: PointShape::Dot,
            coord_space: PointCoordSpace::Uv,
            blend: BlendMode::Add,
            opacity: 1.0,
            streak_scale: 0.03,
            size_scale: 1.0,
            max_streak_px: 24.0,
            fade_with_life: true,
        }
    }
}

/// Struct-of-Arrays CPU particle buffer tracked per container.
pub struct Points {
    pub capacity: usize,
    pub px: Vec<f32>,
    pub py: Vec<f32>,
    pub pz: Vec<f32>,
    pub vx: Vec<f32>,
    pub vy: Vec<f32>,
    pub vz: Vec<f32>,
    pub r: Vec<f32>,
    pub g: Vec<f32>,
    pub b: Vec<f32>,
    pub a: Vec<f32>,
    pub size: Vec<f32>,
    pub life: Vec<f32>,
    pub max_life: Vec<f32>,
    pub seed: Vec<f32>,
    pub custom0: Vec<f32>,
    pub custom1: Vec<f32>,
    pub glyph: Vec<char>,
    pub last_impacts: Vec<(Vec3, Vec3)>,
    #[allow(dead_code)]
    tracker: ResourceTracker,
    allocation: TrackedAllocation,
}

impl Points {
    pub fn new(capacity: usize, tracker: ResourceTracker) -> Result<Self, String> {
        let caps = RenderCaps::default();
        if capacity == 0 {
            return Err("Points capacity must be positive".to_string());
        }
        if capacity > caps.max_points {
            return Err(format!(
                "[SECURITY] Points capacity {capacity} exceeds cap {}",
                caps.max_points
            ));
        }
        let bytes = capacity.saturating_mul(BYTES_PER_POINT);
        let allocation = tracker.try_alloc(bytes, "Points")?;
        Ok(Self {
            capacity,
            px: Vec::with_capacity(capacity.min(4096)),
            py: Vec::with_capacity(capacity.min(4096)),
            pz: Vec::with_capacity(capacity.min(4096)),
            vx: Vec::with_capacity(capacity.min(4096)),
            vy: Vec::with_capacity(capacity.min(4096)),
            vz: Vec::with_capacity(capacity.min(4096)),
            r: Vec::with_capacity(capacity.min(4096)),
            g: Vec::with_capacity(capacity.min(4096)),
            b: Vec::with_capacity(capacity.min(4096)),
            a: Vec::with_capacity(capacity.min(4096)),
            size: Vec::with_capacity(capacity.min(4096)),
            life: Vec::with_capacity(capacity.min(4096)),
            max_life: Vec::with_capacity(capacity.min(4096)),
            seed: Vec::with_capacity(capacity.min(4096)),
            custom0: Vec::with_capacity(capacity.min(4096)),
            custom1: Vec::with_capacity(capacity.min(4096)),
            glyph: Vec::with_capacity(capacity.min(4096)),
            last_impacts: Vec::new(),
            tracker,
            allocation,
        })
    }

    pub fn count(&self) -> usize {
        self.px.len()
    }

    pub fn memory_bytes(&self) -> usize {
        self.allocation.bytes()
    }

    pub fn clear(&mut self) {
        self.px.clear();
        self.py.clear();
        self.pz.clear();
        self.vx.clear();
        self.vy.clear();
        self.vz.clear();
        self.r.clear();
        self.g.clear();
        self.b.clear();
        self.a.clear();
        self.size.clear();
        self.life.clear();
        self.max_life.clear();
        self.seed.clear();
        self.custom0.clear();
        self.custom1.clear();
        self.glyph.clear();
        self.last_impacts.clear();
    }

    pub fn push(&mut self, spec: PointEmitSpec) -> bool {
        if self.px.len() >= self.capacity {
            return false;
        }
        self.px.push(spec.pos.x);
        self.py.push(spec.pos.y);
        self.pz.push(spec.pos.z);
        self.vx.push(spec.vel.x);
        self.vy.push(spec.vel.y);
        self.vz.push(spec.vel.z);
        self.r.push(spec.color.r);
        self.g.push(spec.color.g);
        self.b.push(spec.color.b);
        self.a.push(spec.color.a);
        self.size.push(spec.size.max(0.25));
        let l = spec.life.max(1e-4);
        self.life.push(l);
        self.max_life.push(l);
        self.seed.push(spec.seed);
        self.custom0.push(spec.custom0);
        self.custom1.push(spec.custom1);
        self.glyph.push(spec.glyph);
        true
    }

    /// Deterministic high-speed native emitter populating `count` particles across a UV/world box.
    #[allow(clippy::too_many_arguments)]
    pub fn emit_seeded_box(
        &mut self,
        count: usize,
        pos_min: Vec3,
        pos_max: Vec3,
        vel_min: Vec3,
        vel_max: Vec3,
        col_a: Rgba,
        col_b: Rgba,
        size_range: (f32, f32),
        life_range: (f32, f32),
        glyph: char,
        seed: u64,
    ) -> usize {
        let mut rng = Pcg32::seed(seed);
        let avail = self.capacity.saturating_sub(self.count());
        let to_spawn = count.min(avail);
        for _ in 0..to_spawn {
            let p = Vec3::new(
                rng.range(pos_min.x, pos_max.x),
                rng.range(pos_min.y, pos_max.y),
                rng.range(pos_min.z, pos_max.z),
            );
            let v = Vec3::new(
                rng.range(vel_min.x, vel_max.x),
                rng.range(vel_min.y, vel_max.y),
                rng.range(vel_min.z, vel_max.z),
            );
            let ct = rng.next_f32();
            let c = col_a.lerp_linear(col_b, ct);
            let sz = rng.range(size_range.0, size_range.1);
            let lf = rng.range(life_range.0, life_range.1);
            let sd = rng.next_f32();
            self.push(PointEmitSpec {
                pos: p,
                vel: v,
                color: c,
                size: sz,
                life: lf,
                seed: sd,
                custom0: 0.0,
                custom1: 0.0,
                glyph,
            });
        }
        to_spawn
    }

    fn swap_remove_dead(&mut self, idx: usize) {
        self.px.swap_remove(idx);
        self.py.swap_remove(idx);
        self.pz.swap_remove(idx);
        self.vx.swap_remove(idx);
        self.vy.swap_remove(idx);
        self.vz.swap_remove(idx);
        self.r.swap_remove(idx);
        self.g.swap_remove(idx);
        self.b.swap_remove(idx);
        self.a.swap_remove(idx);
        self.size.swap_remove(idx);
        self.life.swap_remove(idx);
        self.max_life.swap_remove(idx);
        self.seed.swap_remove(idx);
        self.custom0.swap_remove(idx);
        self.custom1.swap_remove(idx);
        self.glyph.swap_remove(idx);
    }

    /// Parallel Euler step across all SoA particles with optional vector-field force sampling,
    /// SDF surface collision response, impact capture, and deterministic dead compaction.
    pub fn step(
        &mut self,
        opts: PointsStepOpts,
        force_field: Option<&FieldSnapshot>,
        sdf_collider: Option<(&CompiledKernel, &[UniformVal], &[FieldSnapshot])>,
        budget: Option<&mut WorkBudget>,
    ) -> Result<usize, String> {
        self.last_impacts.clear();
        let n = self.count();
        if n == 0 {
            return Ok(0);
        }
        let ops = if sdf_collider.is_some() {
            16u64
        } else if force_field.is_some() {
            10u64
        } else {
            4u64
        };
        if let Some(b) = budget {
            b.charge((n as u64).saturating_mul(ops), "points:step")
                .map_err(|e| e.to_string())?;
        }
        let dt = opts.dt.clamp(0.0, 0.25);
        let drag_factor = (1.0 - opts.drag.max(0.0) * dt).clamp(0.0, 1.0);
        let gx = opts.gravity.x * dt;
        let gy = opts.gravity.y * dt;
        let gz = opts.gravity.z * dt;
        let f_strength = opts.field_strength;
        let wrap = opts.bounds == BoundsMode::Wrap;
        let clamp_b = opts.bounds == BoundsMode::Clamp;
        let kill_bounds = opts.bounds == BoundsMode::Kill;
        let age = opts.age_life;
        let rest = opts.restitution.clamp(0.0, 1.0);
        let kill_hit = opts.kill_on_hit;

        let px = &mut self.px;
        let py = &mut self.py;
        let pz = &mut self.pz;
        let vx = &mut self.vx;
        let vy = &mut self.vy;
        let vz = &mut self.vz;
        let life = &mut self.life;
        let custom1 = &mut self.custom1;

        px.par_iter_mut()
            .zip(py.par_iter_mut())
            .zip(pz.par_iter_mut())
            .zip(vx.par_iter_mut())
            .zip(vy.par_iter_mut())
            .zip(vz.par_iter_mut())
            .zip(life.par_iter_mut())
            .zip(custom1.par_iter_mut())
            .for_each(|(((((((x, y), z), ux), uy), uz), lf), hit_flag)| {
                *hit_flag = 0.0;
                if let Some(fld) = force_field {
                    let s = fld.sample_uv(*x, *y, *z);
                    *ux += s[0] * f_strength * dt;
                    *uy += s[1] * f_strength * dt;
                    if fld.depth > 1 {
                        *uz += s[2] * f_strength * dt;
                    }
                }
                *ux = (*ux + gx) * drag_factor;
                *uy = (*uy + gy) * drag_factor;
                *uz = (*uz + gz) * drag_factor;

                *x += *ux * dt;
                *y += *uy * dt;
                *z += *uz * dt;

                if wrap {
                    *x = x.rem_euclid(1.0);
                    *y = y.rem_euclid(1.0);
                } else if clamp_b {
                    *x = x.clamp(0.0, 1.0);
                    *y = y.clamp(0.0, 1.0);
                } else if kill_bounds && (*x < -0.05 || *x > 1.05 || *y < -0.05 || *y > 1.05) {
                    *lf = -1.0;
                }

                if age {
                    *lf -= dt;
                }
            });

        if let Some((sdf_k, uniforms, fields)) = sdf_collider {
            let hits_per_chunk: Vec<Vec<(usize, Vec3, Vec3)>> = (0..n)
                .into_par_iter()
                .chunks(512)
                .map_init(
                    || {
                        let mut sc = KernelVmScratch::for_kernel(sdf_k);
                        sdf_k.prepare(uniforms, &mut sc);
                        sc
                    },
                    |sc, idxs| {
                        let mut local_hits = Vec::new();
                        let eps = 0.0025f32;
                        for idx in idxs {
                            if self.life[idx] <= 0.0 {
                                continue;
                            }
                            let p = [self.px[idx], self.py[idx], self.pz[idx]];
                            let eval_d = |pt: [f32; 3], s: &mut KernelVmScratch| -> f32 {
                                let ctx = KernelContext {
                                    uv: [pt[0], pt[1]],
                                    xy: [pt[0], pt[1]],
                                    pos: pt,
                                    size: [1.0, 1.0],
                                    aspect: 1.0,
                                    cell: [0.0, 0.0],
                                    normal: [0.0, 0.0, 1.0],
                                    depth: pt[2],
                                    emissive: [0.0; 3],
                                    color: [1.0; 4],
                                    vel: [0.0; 3],
                                    life: 1.0,
                                    seed: 0.0,
                                    id: 0.0,
                                    uniforms,
                                    src_surface: None,
                                    fields,
                                };
                                sdf_k.eval_dynamic(&ctx, s).raw[0]
                            };
                            let d = eval_d(p, sc);
                            if d < 0.0 {
                                let dx = eval_d([p[0] + eps, p[1], p[2]], sc)
                                    - eval_d([p[0] - eps, p[1], p[2]], sc);
                                let dy = eval_d([p[0], p[1] + eps, p[2]], sc)
                                    - eval_d([p[0], p[1] - eps, p[2]], sc);
                                let dz = eval_d([p[0], p[1], p[2] + eps], sc)
                                    - eval_d([p[0], p[1], p[2] - eps], sc);
                                let len = sqrt(dx * dx + dy * dy + dz * dz).max(1e-6);
                                let nrm = Vec3::new(dx / len, dy / len, dz / len);
                                let hit_pos =
                                    Vec3::new(p[0] - nrm.x * d, p[1] - nrm.y * d, p[2] - nrm.z * d);
                                local_hits.push((idx, hit_pos, nrm));
                            }
                        }
                        local_hits
                    },
                )
                .collect();

            for chunk_hits in hits_per_chunk {
                for (idx, hit_pos, nrm) in chunk_hits {
                    self.px[idx] = hit_pos.x;
                    self.py[idx] = hit_pos.y;
                    self.pz[idx] = hit_pos.z;
                    self.custom1[idx] = 1.0;
                    if kill_hit {
                        self.life[idx] = -1.0;
                    } else {
                        let v = Vec3::new(self.vx[idx], self.vy[idx], self.vz[idx]);
                        let vn = v.dot(nrm);
                        if vn < 0.0 {
                            let vr = v - nrm * ((1.0 + rest) * vn);
                            self.vx[idx] = vr.x;
                            self.vy[idx] = vr.y;
                            self.vz[idx] = vr.z;
                        }
                    }
                    if self.last_impacts.len() < 2048 {
                        self.last_impacts.push((hit_pos, nrm));
                    }
                }
            }
        }

        // Deterministic LIFO swap-remove for dead particles (preserves order when needed via sort)
        let mut i = self.count();
        let mut removed = 0usize;
        while i > 0 {
            i -= 1;
            if self.life[i] <= 0.0 {
                self.swap_remove_dead(i);
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Emits secondary particles around impacts captured during `source.step(...)`.
    #[allow(clippy::too_many_arguments)]
    pub fn emit_from_impacts(
        &mut self,
        impacts: &[(Vec3, Vec3)],
        per_impact: usize,
        speed: f32,
        spread: f32,
        col: Rgba,
        size: f32,
        life: f32,
        glyph: char,
        seed: u64,
    ) -> usize {
        if impacts.is_empty() || per_impact == 0 {
            return 0;
        }
        let mut rng = Pcg32::seed(seed);
        let mut spawned = 0usize;
        let per = per_impact.min(16);
        for &(pos, nrm) in impacts {
            for _ in 0..per {
                if self.count() >= self.capacity {
                    return spawned;
                }
                let jitter = Vec3::new(
                    rng.range(-spread, spread),
                    rng.range(-spread * 0.5, spread * 0.5),
                    rng.range(-spread, spread),
                );
                let dir = (nrm + jitter).normalize();
                let spd = speed * rng.range(0.55, 1.25);
                self.push(PointEmitSpec {
                    pos,
                    vel: dir * spd,
                    color: col,
                    size,
                    life: life * rng.range(0.65, 1.2),
                    seed: rng.next_f32(),
                    custom0: 0.0,
                    custom1: 0.0,
                    glyph,
                });
                spawned += 1;
            }
        }
        spawned
    }

    /// Evaluates a compiled `Kernel` per particle in parallel across `pos`, `vel`, `color`, `life`.
    pub fn update_with_kernel(
        &mut self,
        kernel: &CompiledKernel,
        uniforms: &[UniformVal],
        fields: &[FieldSnapshot],
        budget: Option<&mut WorkBudget>,
    ) -> Result<(), String> {
        let n = self.count();
        if n == 0 {
            return Ok(());
        }
        if let Some(b) = budget {
            b.charge(
                (n as u64).saturating_mul(kernel.op_cost_est),
                "points:update",
            )
            .map_err(|e| e.to_string())?;
        }

        // Evaluate into thread-local chunks sequentially indexed `0..n` -> completely deterministic
        let mut scratch = KernelVmScratch::for_kernel(kernel);
        kernel.prepare(uniforms, &mut scratch);

        let chunk = 512usize;
        let out: Vec<[f32; 4]> = (0..n)
            .into_par_iter()
            .chunks(chunk)
            .map_init(
                || {
                    let mut sc = KernelVmScratch::for_kernel(kernel);
                    kernel.prepare(uniforms, &mut sc);
                    sc
                },
                |sc, indices| {
                    let mut vals = Vec::with_capacity(indices.len());
                    for idx in indices {
                        let lf = (self.life[idx] / self.max_life[idx].max(1e-5)).clamp(0.0, 1.0);
                        let ctx = KernelContext {
                            uv: [self.px[idx], self.py[idx]],
                            xy: [self.px[idx], self.py[idx]],
                            pos: [self.px[idx], self.py[idx], self.pz[idx]],
                            size: [self.size[idx], 1.0],
                            aspect: 1.0,
                            cell: [0.0, 0.0],
                            normal: [0.0, 0.0, 1.0],
                            depth: self.pz[idx],
                            emissive: [0.0; 3],
                            color: [self.r[idx], self.g[idx], self.b[idx], self.a[idx]],
                            vel: [self.vx[idx], self.vy[idx], self.vz[idx]],
                            life: lf,
                            seed: self.seed[idx],
                            id: idx as f32,
                            uniforms,
                            src_surface: None,
                            fields,
                        };
                        vals.push(kernel.eval_dynamic(&ctx, sc).raw);
                    }
                    vals
                },
            )
            .flatten()
            .collect();

        // Update velocities / outputs directly
        for (idx, o) in out.into_iter().enumerate() {
            self.vx[idx] = o[0];
            self.vy[idx] = o[1];
            self.vz[idx] = o[2];
            if o[3] != 0.0 {
                self.custom0[idx] = o[3];
            }
        }
        Ok(())
    }

    /// Deterministically sorts particles by squared Euclidean distance from `eye`.
    pub fn sort_by_depth(&mut self, eye: Vec3, descending: bool) {
        let n = self.count();
        if n <= 1 {
            return;
        }
        let mut order: Vec<(f32, usize)> = (0..n)
            .map(|i| {
                let dx = self.px[i] - eye.x;
                let dy = self.py[i] - eye.y;
                let dz = self.pz[i] - eye.z;
                (dx * dx + dy * dy + dz * dz, i)
            })
            .collect();
        if descending {
            order.par_sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        } else {
            order.par_sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        }

        macro_rules! permute {
            ($vec:expr, $t:ty) => {{
                let next: Vec<$t> = order.iter().map(|&(_, idx)| $vec[idx]).collect();
                $vec = next;
            }};
        }
        permute!(self.px, f32);
        permute!(self.py, f32);
        permute!(self.pz, f32);
        permute!(self.vx, f32);
        permute!(self.vy, f32);
        permute!(self.vz, f32);
        permute!(self.r, f32);
        permute!(self.g, f32);
        permute!(self.b, f32);
        permute!(self.a, f32);
        permute!(self.size, f32);
        permute!(self.life, f32);
        permute!(self.max_life, f32);
        permute!(self.seed, f32);
        permute!(self.custom0, f32);
        permute!(self.custom1, f32);
        permute!(self.glyph, char);
    }

    /// Strip-parallel rasterizer onto `Surface` targeting 50,000+ points cleanly per frame.
    pub fn render_to_surface(
        &self,
        surface: &mut Surface,
        opts: PointsRenderOpts,
        budget: Option<&mut WorkBudget>,
    ) -> Result<(), String> {
        let n = self.count();
        if n == 0 || surface.width == 0 || surface.height == 0 {
            return Ok(());
        }
        if let Some(b) = budget {
            let cost = match opts.shape {
                PointShape::Dot => 2u64,
                PointShape::Disc => 6u64,
                PointShape::Streak | PointShape::Line => 8u64,
            };
            b.charge((n as u64).saturating_mul(cost), "surface:points")
                .map_err(|e| e.to_string())?;
        }

        let clip = surface.active_clip();
        if clip.x1 <= clip.x0 || clip.y1 <= clip.y0 {
            return Ok(());
        }
        let w = surface.width as usize;
        let fw = surface.width as f32;
        let fh = surface.height as f32;
        let op = opts.opacity.clamp(0.0, 1.0);

        // Precompute screen-space primitives sequentially once (tight array, zero alloc per strip)
        struct Prim {
            x0: f32,
            y0: f32,
            x1: f32,
            y1: f32,
            rad: f32,
            by0: i32,
            by1: i32,
            col: Rgba,
        }
        let mut prims = Vec::with_capacity(n);
        for i in 0..n {
            let (sx, sy, svx, svy) = match opts.coord_space {
                PointCoordSpace::Uv => (
                    self.px[i] * fw,
                    self.py[i] * fh,
                    self.vx[i] * fw,
                    self.vy[i] * fh,
                ),
                PointCoordSpace::Pixel => (self.px[i], self.py[i], self.vx[i], self.vy[i]),
                PointCoordSpace::Ndc => (
                    (self.px[i] * 0.5 + 0.5) * fw,
                    (self.py[i] * 0.5 + 0.5) * fh,
                    self.vx[i] * 0.5 * fw,
                    self.vy[i] * 0.5 * fh,
                ),
            };
            let life_fac = if opts.fade_with_life {
                clamp(self.life[i] / self.max_life[i].max(1e-4), 0.0, 1.0)
            } else {
                1.0
            };
            let alpha = self.a[i] * op * life_fac;
            if alpha <= 1e-4 {
                continue;
            }
            let rad = (self.size[i] * opts.size_scale * 0.5).clamp(0.35, 16.0);
            let (ex, ey) = match opts.shape {
                PointShape::Dot | PointShape::Disc => (sx, sy),
                PointShape::Streak | PointShape::Line => {
                    let mut dx = -svx * opts.streak_scale;
                    let mut dy = -svy * opts.streak_scale;
                    let len = sqrt(dx * dx + dy * dy);
                    if len > opts.max_streak_px && len > 1e-4 {
                        let s = opts.max_streak_px / len;
                        dx *= s;
                        dy *= s;
                    }
                    (sx + dx, sy + dy)
                }
            };
            let pad = rad + 0.8;
            let by0 = (floor(sy.min(ey) - pad) as i32).max(clip.y0);
            let by1 = ((sy.max(ey) + pad).ceil() as i32).min(clip.y1 - 1);
            if by1 < by0 {
                continue;
            }
            let bx0 = (floor(sx.min(ex) - pad) as i32).max(clip.x0);
            let bx1 = ((sx.max(ex) + pad).ceil() as i32).min(clip.x1 - 1);
            if bx1 < bx0 {
                continue;
            }
            prims.push(Prim {
                x0: sx,
                y0: sy,
                x1: ex,
                y1: ey,
                rad,
                by0,
                by1,
                col: Rgba::new(self.r[i], self.g[i], self.b[i], alpha),
            });
        }

        let strip_h = 8usize;
        let blend = opts.blend;
        let is_dot = opts.shape == PointShape::Dot;
        let strip_stride = w * strip_h;

        surface
            .rgba
            .par_chunks_mut(strip_stride)
            .enumerate()
            .for_each(|(strip_idx, strip)| {
                let sy0 = (strip_idx * strip_h) as i32;
                let sy1 = sy0 + (strip.len() / w) as i32 - 1;
                if sy1 < clip.y0 || sy0 >= clip.y1 {
                    return;
                }
                for p in &prims {
                    if p.by1 < sy0 || p.by0 > sy1 {
                        continue;
                    }
                    let y_lo = p.by0.max(sy0);
                    let y_hi = p.by1.min(sy1);
                    if is_dot && p.rad <= 0.75 {
                        let px = (floor(p.x0) as i32).clamp(clip.x0, clip.x1 - 1);
                        let py = (floor(p.y0) as i32).clamp(y_lo, y_hi);
                        let local_y = (py - sy0) as usize;
                        let idx = local_y * w + (px as usize);
                        strip[idx] = blend.blend_pixel(strip[idx], p.col, 1.0);
                        continue;
                    }
                    let abx = p.x1 - p.x0;
                    let aby = p.y1 - p.y0;
                    let ab_len_sq = abx * abx + aby * aby;
                    let pad = p.rad + 0.6;
                    let x_lo = (floor(p.x0.min(p.x1) - pad) as i32).max(clip.x0);
                    let x_hi = ((p.x0.max(p.x1) + pad).ceil() as i32).min(clip.x1 - 1);

                    for py in y_lo..=y_hi {
                        let local_y = (py - sy0) as usize;
                        let fy = py as f32 + 0.5;
                        for px in x_lo..=x_hi {
                            let fx = px as f32 + 0.5;
                            let t = if ab_len_sq > 1e-6 {
                                clamp(
                                    ((fx - p.x0) * abx + (fy - p.y0) * aby) / ab_len_sq,
                                    0.0,
                                    1.0,
                                )
                            } else {
                                0.0
                            };
                            let cx = p.x0 + abx * t;
                            let cy = p.y0 + aby * t;
                            let dist = sqrt((fx - cx) * (fx - cx) + (fy - cy) * (fy - cy));
                            let cov = clamp(p.rad + 0.5 - dist, 0.0, 1.0);
                            if cov > 1e-4 {
                                let idx = local_y * w + (px as usize);
                                strip[idx] = blend.blend_pixel(strip[idx], p.col, cov);
                            }
                        }
                    }
                }
            });

        Ok(())
    }

    pub fn render_to_cells(
        &self,
        cells: &mut CellLayer,
        coord_space: PointCoordSpace,
        blend: CellBlend,
        velocity_glyphs: bool,
        glyph_set: GlyphSet,
        punch_surface: bool,
    ) {
        let cw = cells.width as f32;
        let ch = cells.height as f32;
        if cw <= 0.0 || ch <= 0.0 {
            return;
        }
        for i in 0..self.count() {
            let (cx, cy) = match coord_space {
                PointCoordSpace::Uv => (self.px[i] * cw, self.py[i] * ch),
                PointCoordSpace::Pixel => (self.px[i], self.py[i]),
                PointCoordSpace::Ndc => {
                    ((self.px[i] * 0.5 + 0.5) * cw, (self.py[i] * 0.5 + 0.5) * ch)
                }
            };
            let sym = if velocity_glyphs {
                glyph_for_angle(atan2(self.vy[i], self.vx[i]), glyph_set)
            } else {
                self.glyph[i]
            };
            let life_fac = clamp(self.life[i] / self.max_life[i].max(1e-4), 0.0, 1.0);
            let col = Rgba::new(self.r[i], self.g[i], self.b[i], self.a[i] * life_fac);
            cells.put(
                cx,
                cy,
                sym,
                Some(col),
                None,
                -self.pz[i],
                col.a,
                blend,
                punch_surface,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::surface::SurfaceChannelsSpec;

    #[test]
    fn points_soa_supports_50k_step_sort_and_strip_parallel_render() {
        let tracker = ResourceTracker::for_container("pts_50k");
        assert!(Points::new(200_000, tracker.clone()).is_err());

        let mut pts = Points::new(50_000, tracker.clone()).unwrap();
        let spawned = pts.emit_seeded_box(
            50_000,
            Vec3::new(0.0, 0.0, 0.1),
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(-0.1, 0.4, 0.0),
            Vec3::new(0.1, 0.9, 0.0),
            Rgba::new(0.3, 0.6, 1.0, 0.6),
            Rgba::new(0.8, 0.95, 1.0, 0.8),
            (0.8, 1.6),
            (0.5, 2.0),
            '│',
            12345,
        );
        assert_eq!(spawned, 50_000);
        assert_eq!(pts.count(), 50_000);

        pts.step(
            PointsStepOpts {
                dt: 1.0 / 60.0,
                gravity: Vec3::new(0.0, 0.5, 0.0),
                drag: 0.1,
                bounds: BoundsMode::Wrap,
                ..Default::default()
            },
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!(pts.count(), 50_000);

        pts.sort_by_depth(Vec3::ZERO, true);
        let mut surf = Surface::new(160, 80, 1.0, SurfaceChannelsSpec::default(), tracker).unwrap();
        pts.render_to_surface(
            &mut surf,
            PointsRenderOpts {
                shape: PointShape::Streak,
                coord_space: PointCoordSpace::Uv,
                blend: BlendMode::Add,
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let non_black = surf.rgba.iter().filter(|c| c.r + c.g + c.b > 0.05).count();
        assert!(non_black > 500);
    }
}
