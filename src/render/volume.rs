//! Volumetric rendering primitives (`libm` deterministic):
//! - `raymarch_sdf`: sphere-tracing signed distance fields with central-tetrahedron normals,
//!   soft shadows, and multi-tap ambient occlusion.
//! - `volume_march_3d`:Beer-Lambert emission/absorption integration over 3D `Field` grids with
//!   Henyey-Greenstein anisotropic scattering and directional light self-shadowing.

use crate::render::field::FieldSnapshot;
use crate::render::kernel::{CompiledKernel, KernelContext, KernelVmScratch, UniformVal};
use crate::render::math::{Vec3, clamp, pow};

#[derive(Debug, Clone, Copy)]
pub struct RaymarchParams {
    pub steps: u32,
    pub max_dist: f32,
    pub eps: f32,
    pub k_shadow: f32,
    pub light_dir: Vec3,
    pub compute_normal: bool,
    pub compute_shadow: bool,
    pub compute_ao: bool,
}

impl Default for RaymarchParams {
    fn default() -> Self {
        Self {
            steps: 48,
            max_dist: 24.0,
            eps: 0.002,
            k_shadow: 10.0,
            light_dir: Vec3::new(0.4, 0.8, 0.5).normalize(),
            compute_normal: true,
            compute_shadow: true,
            compute_ao: true,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RaymarchResult {
    pub meta: [f32; 4],   // [dist, hit (0|1), ao, shadow]
    pub pos: [f32; 4],    // [px, py, pz, steps_frac]
    pub normal: [f32; 4], // [nx, ny, nz, 0.0]
}

#[inline]
fn eval_sub_sdf(
    pt: Vec3,
    sub: &CompiledKernel,
    uniforms: &[UniformVal],
    fields: &[FieldSnapshot],
    scratch: &mut KernelVmScratch,
) -> f32 {
    let ctx = KernelContext {
        uv: [pt.x, pt.y],
        xy: [pt.x, pt.y],
        pos: [pt.x, pt.y, pt.z],
        size: [1.0, 1.0],
        aspect: 1.0,
        cell: [0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        depth: pt.z,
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
    sub.eval_dynamic(&ctx, scratch).raw[0]
}

/// Sphere-traces `sdf` from ray origin `ro` along normalized `rd`.
pub fn raymarch_sdf(
    ro: Vec3,
    rd_in: Vec3,
    sdf: &CompiledKernel,
    uniforms: &[UniformVal],
    fields: &[FieldSnapshot],
    params: RaymarchParams,
    scratch: &mut KernelVmScratch,
) -> RaymarchResult {
    let rd = if rd_in.length_sq() > 1e-12 {
        rd_in.normalize()
    } else {
        Vec3::new(0.0, 0.0, -1.0)
    };
    let steps = params.steps.clamp(1, 128);
    let max_d = params.max_dist.clamp(0.1, 256.0);
    let eps = params.eps.clamp(1e-5, 0.05);

    let mut t = 0.0f32;
    let mut hit = 0.0f32;
    let mut used_steps = 0u32;

    for i in 0..steps {
        used_steps = i + 1;
        let p = ro + rd * t;
        let d = eval_sub_sdf(p, sdf, uniforms, fields, scratch);
        if d < eps {
            hit = 1.0;
            break;
        }
        t += d.max(eps * 0.5);
        if t >= max_d {
            t = max_d;
            break;
        }
    }

    let steps_frac = (used_steps as f32) / (steps as f32);
    if hit < 0.5 {
        return RaymarchResult {
            meta: [max_d, 0.0, 1.0, 1.0],
            pos: [
                ro.x + rd.x * max_d,
                ro.y + rd.y * max_d,
                ro.z + rd.z * max_d,
                steps_frac,
            ],
            normal: [0.0, 1.0, 0.0, 0.0],
        };
    }

    let pos = ro + rd * t;
    let normal = if params.compute_normal {
        let e = eps.max(0.0015);
        let kx = Vec3::new(1.0, -1.0, -1.0);
        let ky = Vec3::new(-1.0, -1.0, 1.0);
        let kz = Vec3::new(-1.0, 1.0, -1.0);
        let kw = Vec3::new(1.0, 1.0, 1.0);
        let d1 = eval_sub_sdf(pos + kx * e, sdf, uniforms, fields, scratch);
        let d2 = eval_sub_sdf(pos + ky * e, sdf, uniforms, fields, scratch);
        let d3 = eval_sub_sdf(pos + kz * e, sdf, uniforms, fields, scratch);
        let d4 = eval_sub_sdf(pos + kw * e, sdf, uniforms, fields, scratch);
        let n = kx * d1 + ky * d2 + kz * d3 + kw * d4;
        if n.length_sq() > 1e-12 {
            n.normalize()
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        }
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };

    let ao = if params.compute_ao {
        let mut occ = 0.0f32;
        let mut w = 1.0f32;
        for j in 1..=4 {
            let hr = 0.04 * (j as f32);
            let d = eval_sub_sdf(pos + normal * hr, sdf, uniforms, fields, scratch);
            occ += (hr - d) * w;
            w *= 0.55;
        }
        clamp(1.0 - 2.2 * occ, 0.0, 1.0)
    } else {
        1.0
    };

    let shadow = if params.compute_shadow {
        let ldir = if params.light_dir.length_sq() > 1e-12 {
            params.light_dir.normalize()
        } else {
            Vec3::new(0.4, 0.8, 0.5).normalize()
        };
        let mut sh = 1.0f32;
        let mut st = eps * 6.0;
        let k_s = params.k_shadow.clamp(1.0, 64.0);
        for _ in 0..16 {
            let h = eval_sub_sdf(pos + ldir * st, sdf, uniforms, fields, scratch);
            if h < eps {
                sh = 0.0;
                break;
            }
            sh = sh.min(k_s * h / st.max(1e-4));
            st += h.clamp(0.02, 0.5);
            if st > max_d * 0.5 {
                break;
            }
        }
        clamp(sh, 0.0, 1.0)
    } else {
        1.0
    };

    RaymarchResult {
        meta: [t, 1.0, ao, shadow],
        pos: [pos.x, pos.y, pos.z, steps_frac],
        normal: [normal.x, normal.y, normal.z, 0.0],
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VolumeMarchParams {
    pub steps: u32,
    pub light_steps: u32,
    pub max_dist: f32,
    pub absorption: f32,
    pub scatter: f32,
    pub phase_g: f32,
    pub density_scale: f32,
    pub light_dir: Vec3,
    pub light_color: Vec3,
    pub ambient_color: Vec3,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

impl Default for VolumeMarchParams {
    fn default() -> Self {
        Self {
            steps: 32,
            light_steps: 4,
            max_dist: 8.0,
            absorption: 1.6,
            scatter: 0.9,
            phase_g: 0.45,
            density_scale: 1.2,
            light_dir: Vec3::new(0.4, 0.8, 0.4).normalize(),
            light_color: Vec3::new(1.0, 0.94, 0.86),
            ambient_color: Vec3::new(0.16, 0.22, 0.34),
            bounds_min: Vec3::new(-1.0, -1.0, -1.0),
            bounds_max: Vec3::new(1.0, 1.0, 1.0),
        }
    }
}

#[inline]
fn henyey_greenstein(cos_theta: f32, g: f32) -> f32 {
    let gg = g * g;
    let denom = 1.0 + gg - 2.0 * g * cos_theta;
    (1.0 - gg) / (4.0 * core::f32::consts::PI * pow(denom.max(1e-4), 1.5))
}

#[inline]
fn intersect_aabb(ro: Vec3, inv_rd: Vec3, bmin: Vec3, bmax: Vec3) -> Option<(f32, f32)> {
    let t0x = (bmin.x - ro.x) * inv_rd.x;
    let t1x = (bmax.x - ro.x) * inv_rd.x;
    let tmin_x = t0x.min(t1x);
    let tmax_x = t0x.max(t1x);

    let t0y = (bmin.y - ro.y) * inv_rd.y;
    let t1y = (bmax.y - ro.y) * inv_rd.y;
    let tmin_y = t0y.min(t1y);
    let tmax_y = t0y.max(t1y);

    let t0z = (bmin.z - ro.z) * inv_rd.z;
    let t1z = (bmax.z - ro.z) * inv_rd.z;
    let tmin_z = t0z.min(t1z);
    let tmax_z = t0z.max(t1z);

    let t_enter = tmin_x.max(tmin_y).max(tmin_z).max(0.0);
    let t_exit = tmax_x.min(tmax_y).min(tmax_z);
    if t_exit > t_enter {
        Some((t_enter, t_exit))
    } else {
        None
    }
}

/// Evaluates volumetric absorption + anisotropic scattering over a 3D density/emission `Field`.
/// Channel layout in `field`: `[density, optional_emissive_r, optional_g, optional_b]`.
/// Returns linear `[r, g, b, alpha]` (`alpha = 1 - transmittance`).
pub fn volume_march_3d(
    ro: Vec3,
    rd_in: Vec3,
    field: &FieldSnapshot,
    params: VolumeMarchParams,
    jitter: f32,
) -> [f32; 4] {
    let rd = if rd_in.length_sq() > 1e-12 {
        rd_in.normalize()
    } else {
        Vec3::new(0.0, 0.0, -1.0)
    };
    let inv_rd = Vec3::new(
        if rd.x.abs() > 1e-6 { 1.0 / rd.x } else { 1e6 },
        if rd.y.abs() > 1e-6 { 1.0 / rd.y } else { 1e6 },
        if rd.z.abs() > 1e-6 { 1.0 / rd.z } else { 1e6 },
    );

    let Some((t_start, raw_end)) = intersect_aabb(ro, inv_rd, params.bounds_min, params.bounds_max)
    else {
        return [0.0, 0.0, 0.0, 0.0];
    };

    let t_end = raw_end.min(t_start + params.max_dist.max(0.05));
    let span = (t_end - t_start).max(1e-4);
    let steps = params.steps.clamp(2, 128);
    let dt = span / (steps as f32);

    let size = Vec3::new(
        (params.bounds_max.x - params.bounds_min.x).max(1e-4),
        (params.bounds_max.y - params.bounds_min.y).max(1e-4),
        (params.bounds_max.z - params.bounds_min.z).max(1e-4),
    );
    let ldir = if params.light_dir.length_sq() > 1e-12 {
        params.light_dir.normalize()
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let cos_th = rd.dot(ldir);
    let phase =
        henyey_greenstein(cos_th, clamp(params.phase_g, -0.9, 0.9)) * 4.0 * core::f32::consts::PI;

    let mut transmittance = 1.0f32;
    let mut accum = Vec3::ZERO;
    let l_steps = params.light_steps.clamp(1, 16);
    let l_dt = size.length() * 0.45 / (l_steps as f32);

    let to_uvw = |p: Vec3| -> [f32; 3] {
        [
            (p.x - params.bounds_min.x) / size.x,
            (p.y - params.bounds_min.y) / size.y,
            (p.z - params.bounds_min.z) / size.z,
        ]
    };

    let t_off = jitter.clamp(0.0, 0.95) * dt;
    for i in 0..steps {
        let t = t_start + (i as f32 + 0.5) * dt + t_off;
        if t > t_end {
            break;
        }
        let pos = ro + rd * t;
        let uvw = to_uvw(pos);
        let sample = field.sample_uv(uvw[0], uvw[1], uvw[2]);
        let dens = (sample[0] * params.density_scale).max(0.0);
        if dens > 1e-4 {
            // Short optical-depth march toward directional light for cloud self-shadowing
            let mut l_tau = 0.0f32;
            for ls in 0..l_steps {
                let lp = pos + ldir * ((ls as f32 + 0.5) * l_dt);
                let luvw = to_uvw(lp);
                if luvw[0] < 0.0
                    || luvw[0] > 1.0
                    || luvw[1] < 0.0
                    || luvw[1] > 1.0
                    || luvw[2] < 0.0
                    || luvw[2] > 1.0
                {
                    break;
                }
                let ld = field.sample_uv(luvw[0], luvw[1], luvw[2])[0] * params.density_scale;
                l_tau += ld.max(0.0) * l_dt;
            }
            let light_trans = crate::render::math::exp(-l_tau * params.absorption);
            // Beer-powder sugar term highlights sunlit ridges naturally
            let powder = 1.0 - crate::render::math::exp(-dens * dt * 2.5);
            let direct =
                params.light_color * (light_trans * phase * (0.4 + 0.6 * powder) * params.scatter);
            let lit = direct + params.ambient_color;

            let emit = if field.channels >= 4 {
                Vec3::new(sample[1], sample[2], sample[3])
            } else {
                Vec3::ZERO
            };

            let step_trans = crate::render::math::exp(-dens * params.absorption * dt);
            let integ = (lit + emit) * dens * dt;
            accum = accum + integ * transmittance;
            transmittance *= step_trans;
            if transmittance < 0.01 {
                transmittance = 0.0;
                break;
            }
        }
    }

    let alpha = clamp(1.0 - transmittance, 0.0, 1.0);
    [accum.x, accum.y, accum.z, alpha]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::budget::ResourceTracker;
    use crate::render::field::{Field, FieldAddress, FieldFilter};

    #[test]
    fn volume_march_3d_absorbs_and_scatters_across_cloud_field() {
        let tr = ResourceTracker::for_container("vol_test");
        let mut f = Field::new(
            16,
            16,
            16,
            1,
            FieldFilter::Trilinear,
            FieldAddress::Clamp,
            tr,
        )
        .unwrap();
        f.splat(0.5, 0.5, 0.5, [2.0, 0.0, 0.0, 0.0], 0.35, false);
        let snap = f.snapshot();

        let hit = volume_march_3d(
            Vec3::new(0.0, 0.0, 2.2),
            Vec3::new(0.0, 0.0, -1.0),
            &snap,
            VolumeMarchParams::default(),
            0.0,
        );
        assert!(hit[3] > 0.25 && hit[0] > 0.02);

        let miss = volume_march_3d(
            Vec3::new(3.0, 0.0, 2.2),
            Vec3::new(0.0, 0.0, -1.0),
            &snap,
            VolumeMarchParams::default(),
            0.0,
        );
        assert_eq!(miss[3], 0.0);
    }
}
