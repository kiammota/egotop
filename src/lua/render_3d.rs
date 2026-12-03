//! Lua bindings for Render Core v2 3D CPU rasterization (`egotop.mesh` and `egotop.scene3d`).

use crate::lua::render_api::{
    LuaMat4, LuaVec2, LuaVec3, finite_f32, get_or_default_tracker, parse_render_color,
};
use crate::lua::render_kernel::{LuaKernel, parse_uniforms_and_fields};
use crate::lua::render_sim::LuaField;
use crate::lua::render_surface::{LuaSurface, get_or_default_budget};
use crate::render::color::Rgba;
use crate::render::field::FieldSnapshot;
use crate::render::kernel::UniformVal;
use crate::render::math::{Mat4, Vec2, Vec3, cos};
use crate::render::mesh::{Mesh, Vertex};
use crate::render::scene3d::{
    Camera3D, DrawCall3D, FogSpec, Light3D, LightKind, Material3D, ReflectionPlane, Scene3D,
};
use mlua::{FromLua, Lua, Result as LuaResult, Table, UserData, UserDataMethods, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct LuaMesh(pub Arc<Mutex<Arc<Mesh>>>);

fn wrap_mesh(m: Mesh) -> LuaMesh {
    LuaMesh(Arc::new(Mutex::new(Arc::new(m))))
}

fn with_mesh_mut<F, R>(arc_slot: &Arc<Mutex<Arc<Mesh>>>, f: F) -> Result<R, String>
where
    F: FnOnce(&mut Mesh) -> Result<R, String>,
{
    let mut guard = arc_slot.lock().unwrap();
    if Arc::get_mut(&mut *guard).is_none() {
        let copy = Mesh::from_raw(
            guard.vertices.clone(),
            guard.indices.clone(),
            false,
            guard.tracker().clone(),
        )?;
        *guard = Arc::new(copy);
    }
    let m_mut = Arc::get_mut(&mut *guard).expect("unique Arc<Mesh> after COW");
    f(m_mut)
}

#[derive(Clone)]
pub struct LuaScene3D(pub Arc<Mutex<Scene3D>>);

impl FromLua for LuaMesh {
    fn from_lua(value: Value, _: &Lua) -> LuaResult<Self> {
        match value {
            Value::UserData(ud) => Ok(ud.borrow::<Self>()?.clone()),
            _ => Err(mlua::Error::FromLuaConversionError {
                from: value.type_name(),
                to: "Mesh".to_string(),
                message: Some("expected Mesh userdata".to_string()),
            }),
        }
    }
}

impl FromLua for LuaScene3D {
    fn from_lua(value: Value, _: &Lua) -> LuaResult<Self> {
        match value {
            Value::UserData(ud) => Ok(ud.borrow::<Self>()?.clone()),
            _ => Err(mlua::Error::FromLuaConversionError {
                from: value.type_name(),
                to: "Scene3D".to_string(),
                message: Some("expected Scene3D userdata".to_string()),
            }),
        }
    }
}

fn read_vec2(val: &Value, ctx: &str) -> LuaResult<Vec2> {
    match val {
        Value::UserData(ud) => {
            if let Ok(v2) = ud.borrow::<LuaVec2>() {
                return Ok(v2.0);
            }
            if let Ok(v3) = ud.borrow::<LuaVec3>() {
                return Ok(Vec2::new(v3.0.x, v3.0.y));
            }
            Err(mlua::Error::runtime(format!("{ctx}: expected vec2")))
        }
        Value::Table(t) => {
            let x = t
                .get::<Option<f32>>("x")?
                .or_else(|| t.get::<Option<f32>>("u").ok().flatten())
                .or_else(|| t.get::<Option<f32>>(1).ok().flatten())
                .unwrap_or(0.0);
            let y = t
                .get::<Option<f32>>("y")?
                .or_else(|| t.get::<Option<f32>>("v").ok().flatten())
                .or_else(|| t.get::<Option<f32>>(2).ok().flatten())
                .unwrap_or(0.0);
            Ok(Vec2::new(finite_f32(x, ctx)?, finite_f32(y, ctx)?))
        }
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: expected vec2 or table, got {}",
            val.type_name()
        ))),
    }
}

fn read_vec3(val: &Value, default: Vec3, ctx: &str) -> LuaResult<Vec3> {
    match val {
        Value::Nil => Ok(default),
        Value::UserData(ud) => {
            if let Ok(v3) = ud.borrow::<LuaVec3>() {
                return Ok(v3.0);
            }
            if let Ok(v2) = ud.borrow::<LuaVec2>() {
                return Ok(Vec3::new(v2.0.x, v2.0.y, default.z));
            }
            Err(mlua::Error::runtime(format!("{ctx}: expected vec3")))
        }
        Value::Table(t) => {
            let x = t
                .get::<Option<f32>>("x")?
                .or_else(|| t.get::<Option<f32>>(1).ok().flatten())
                .unwrap_or(default.x);
            let y = t
                .get::<Option<f32>>("y")?
                .or_else(|| t.get::<Option<f32>>(2).ok().flatten())
                .unwrap_or(default.y);
            let z = t
                .get::<Option<f32>>("z")?
                .or_else(|| t.get::<Option<f32>>(3).ok().flatten())
                .unwrap_or(default.z);
            Ok(Vec3::new(
                finite_f32(x, ctx)?,
                finite_f32(y, ctx)?,
                finite_f32(z, ctx)?,
            ))
        }
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: expected vec3 or table, got {}",
            val.type_name()
        ))),
    }
}

fn read_mat4(val: &Value, ctx: &str) -> LuaResult<Mat4> {
    match val {
        Value::Nil => Ok(Mat4::IDENTITY),
        Value::UserData(ud) => Ok(ud.borrow::<LuaMat4>()?.0),
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: expected mat4, got {}",
            val.type_name()
        ))),
    }
}

fn parse_material_table(t: &Table, base: Material3D) -> LuaResult<Material3D> {
    let mut m = base;
    if let Some(c) = t
        .get::<Option<Value>>("albedo")?
        .or_else(|| t.get::<Option<Value>>("color").ok().flatten())
        && !matches!(c, Value::Nil)
    {
        m.albedo = parse_render_color(&c)?;
    }
    if let Some(e) = t.get::<Option<Value>>("emissive")?
        && !matches!(e, Value::Nil)
    {
        m.emissive = parse_render_color(&e)?;
    }
    if let Some(r) = t.get::<Option<f32>>("roughness")? {
        m.roughness = finite_f32(r, "material.roughness")?.clamp(0.04, 1.0);
    }
    if let Some(met) = t.get::<Option<f32>>("metallic")? {
        m.metallic = finite_f32(met, "material.metallic")?.clamp(0.0, 1.0);
    }
    if let Some(sp) = t.get::<Option<f32>>("specular")? {
        m.specular = finite_f32(sp, "material.specular")?.clamp(0.0, 4.0);
    }
    if let Some(cb) = t
        .get::<Option<bool>>("cull_backfaces")?
        .or_else(|| t.get::<Option<bool>>("cull").ok().flatten())
    {
        m.cull_backfaces = cb;
    }
    if let Some(u) = t.get::<Option<bool>>("unlit")? {
        m.unlit = u;
    }
    Ok(m)
}

fn apply_camera_opts(cam: &mut Camera3D, opts: &Table) -> LuaResult<()> {
    if let Some(eye) = opts.get::<Option<Value>>("eye")? {
        cam.eye = read_vec3(&eye, cam.eye, "camera.eye")?;
    }
    if let Some(target) = opts.get::<Option<Value>>("target")? {
        cam.target = read_vec3(&target, cam.target, "camera.target")?;
    }
    if let Some(up) = opts.get::<Option<Value>>("up")? {
        cam.up = read_vec3(&up, cam.up, "camera.up")?;
    }
    if let Some(fov) = opts
        .get::<Option<f32>>("fov_y_deg")?
        .or_else(|| opts.get::<Option<f32>>("fov_y").ok().flatten())
        .or_else(|| opts.get::<Option<f32>>("fov").ok().flatten())
    {
        cam.fov_y_deg = finite_f32(fov, "camera.fov")?.clamp(5.0, 165.0);
    }
    if let Some(near) = opts.get::<Option<f32>>("near")? {
        cam.near = finite_f32(near, "camera.near")?.max(1e-4);
    }
    if let Some(far) = opts.get::<Option<f32>>("far")? {
        cam.far = finite_f32(far, "camera.far")?.max(cam.near + 0.1);
    }
    match opts.get::<Value>("ortho_half_height")? {
        Value::Nil => {
            if let Ok(Some(hh)) = opts.get::<Option<f32>>("ortho") {
                cam.ortho_half_height = Some(finite_f32(hh, "camera.ortho")?);
            } else if let Ok(Some(false)) = opts.get::<Option<bool>>("ortho") {
                cam.ortho_half_height = None;
            }
        }
        Value::Boolean(false) => cam.ortho_half_height = None,
        Value::Number(n) => {
            cam.ortho_half_height = Some(finite_f32(n as f32, "camera.ortho_half_height")?);
        }
        Value::Integer(i) => {
            cam.ortho_half_height = Some(i as f32);
        }
        other => {
            return Err(mlua::Error::runtime(format!(
                "camera.ortho_half_height: expected number or false, got {}",
                other.type_name()
            )));
        }
    }
    Ok(())
}

impl UserData for LuaMesh {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("vertex_count", |_, this, ()| {
            Ok(this.0.lock().unwrap().vertex_count())
        });
        methods.add_method("triangle_count", |_, this, ()| {
            Ok(this.0.lock().unwrap().triangle_count())
        });
        methods.add_method("memory_bytes", |_, this, ()| {
            Ok(this.0.lock().unwrap().memory_bytes())
        });
        methods.add_method("compute_normals", |lua, this, ()| {
            with_mesh_mut(&this.0, |m| {
                m.compute_normals();
                Ok(())
            })
            .map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
        methods.add_method("transform", |lua, this, mat_val: Value| {
            let mat = read_mat4(&mat_val, "mesh:transform")?;
            with_mesh_mut(&this.0, |m| {
                m.transform(mat);
                Ok(())
            })
            .map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
        methods.add_method(
            "merge",
            |lua, this, (other, arg2, arg3): (LuaMesh, Option<Value>, Option<Value>)| {
                let mut tr: Option<Mat4> = None;
                let mut tint: Option<Rgba> = None;
                if let Some(a2) = arg2 {
                    match a2 {
                        Value::Table(opts) => {
                            if let Some(mv) = opts
                                .get::<Option<Value>>("transform")?
                                .or_else(|| opts.get::<Option<Value>>("model").ok().flatten())
                                && !matches!(mv, Value::Nil)
                            {
                                tr = Some(read_mat4(&mv, "mesh:merge.transform")?);
                            }
                            if let Some(cv) = opts
                                .get::<Option<Value>>("tint")?
                                .or_else(|| opts.get::<Option<Value>>("color").ok().flatten())
                                && !matches!(cv, Value::Nil)
                            {
                                tint = Some(parse_render_color(&cv)?);
                            }
                        }
                        Value::UserData(_) => {
                            tr = Some(read_mat4(&a2, "mesh:merge.transform")?);
                        }
                        Value::Nil => {}
                        other_v => {
                            return Err(mlua::Error::runtime(format!(
                                "mesh:merge: expected mat4 or options table, got {}",
                                other_v.type_name()
                            )));
                        }
                    }
                }
                if let Some(a3) = arg3
                    && !matches!(a3, Value::Nil)
                {
                    tint = Some(parse_render_color(&a3)?);
                }
                let src_arc = Arc::clone(&*other.0.lock().unwrap());
                with_mesh_mut(&this.0, |m| m.merge(&src_arc, tr, tint))
                    .map_err(mlua::Error::runtime)?;
                lua.pack(this.clone())
            },
        );
        methods.add_method("clone", |lua, this, ()| {
            let tracker = get_or_default_tracker(lua);
            let m = this.0.lock().unwrap();
            let cloned = Mesh::from_raw(m.vertices.clone(), m.indices.clone(), false, tracker)
                .map_err(mlua::Error::runtime)?;
            Ok(wrap_mesh(cloned))
        });
    }
}

impl UserData for LuaScene3D {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("clear", |lua, this, ()| {
            this.0.lock().unwrap().clear_draws();
            lua.pack(this.clone())
        });
        methods.add_method("clear_draws", |lua, this, ()| {
            this.0.lock().unwrap().draws.clear();
            lua.pack(this.clone())
        });
        methods.add_method("clear_lights", |lua, this, ()| {
            this.0.lock().unwrap().lights.clear();
            lua.pack(this.clone())
        });
        methods.add_method("set_camera", |lua, this, opts: Table| {
            let mut s = this.0.lock().unwrap();
            apply_camera_opts(&mut s.camera, &opts)?;
            lua.pack(this.clone())
        });
        methods.add_method("set_clear", |lua, this, col: Option<Value>| {
            let mut s = this.0.lock().unwrap();
            s.clear_color = match col {
                None | Some(Value::Nil) | Some(Value::Boolean(false)) => None,
                Some(v) => Some(parse_render_color(&v)?),
            };
            lua.pack(this.clone())
        });
        methods.add_method(
            "set_ambient",
            |lua, this, (sky, ground): (Value, Option<Value>)| {
                let mut s = this.0.lock().unwrap();
                s.ambient_sky = parse_render_color(&sky)?;
                if let Some(g) = ground
                    && !matches!(g, Value::Nil)
                {
                    s.ambient_ground = parse_render_color(&g)?;
                }
                lua.pack(this.clone())
            },
        );
        methods.add_method("set_msaa", |lua, this, samples: Value| {
            let mut s = this.0.lock().unwrap();
            s.msaa_samples = match samples {
                Value::Boolean(true) => 4,
                Value::Boolean(false) | Value::Nil => 1,
                Value::Integer(n) => {
                    if n >= 2 {
                        4
                    } else {
                        1
                    }
                }
                Value::Number(n) => {
                    if n >= 2.0 {
                        4
                    } else {
                        1
                    }
                }
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "set_msaa: expected number or bool, got {}",
                        other.type_name()
                    )));
                }
            };
            lua.pack(this.clone())
        });
        methods.add_method("set_shadow_size", |lua, this, sz: u32| {
            this.0.lock().unwrap().shadow_size = sz.clamp(64, 1024);
            lua.pack(this.clone())
        });
        methods.add_method("reflection_plane", |lua, this, arg: Option<Value>| {
            let mut s = this.0.lock().unwrap();
            match arg {
                None | Some(Value::Nil) | Some(Value::Boolean(false)) => {
                    s.reflection_plane = None;
                }
                Some(Value::Table(opts)) => {
                    let point = match opts.get::<Option<Value>>("point")? {
                        Some(v) => read_vec3(&v, Vec3::ZERO, "reflection_plane.point")?,
                        None => Vec3::ZERO,
                    };
                    let normal = match opts.get::<Option<Value>>("normal")? {
                        Some(v) => {
                            read_vec3(&v, Vec3::new(0.0, 1.0, 0.0), "reflection_plane.normal")?
                        }
                        None => Vec3::new(0.0, 1.0, 0.0),
                    };
                    let refl = finite_f32(
                        opts.get::<Option<f32>>("reflectivity")?.unwrap_or(0.35),
                        "reflection_plane.reflectivity",
                    )?
                    .clamp(0.0, 1.0);
                    s.reflection_plane = Some(ReflectionPlane {
                        point,
                        normal: if normal.length_sq() > 1e-12 {
                            normal.normalize()
                        } else {
                            Vec3::new(0.0, 1.0, 0.0)
                        },
                        reflectivity: refl,
                    });
                }
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "reflection_plane: expected table or nil, got {}",
                        other.type_name()
                    )));
                }
            }
            lua.pack(this.clone())
        });
        methods.add_method("fog", |lua, this, arg: Option<Value>| {
            let mut s = this.0.lock().unwrap();
            match arg {
                None | Some(Value::Nil) | Some(Value::Boolean(false)) => {
                    s.fog = None;
                }
                Some(Value::Table(opts)) => {
                    let color = match opts.get::<Option<Value>>("color")? {
                        Some(v) if !matches!(v, Value::Nil) => parse_render_color(&v)?,
                        _ => Rgba::new(0.05, 0.07, 0.12, 1.0),
                    };
                    let density = finite_f32(
                        opts.get::<Option<f32>>("density")?.unwrap_or(0.08),
                        "fog.density",
                    )?
                    .max(0.0);
                    let start = finite_f32(
                        opts.get::<Option<f32>>("start")?.unwrap_or(4.0),
                        "fog.start",
                    )?;
                    let end = finite_f32(
                        opts.get::<Option<f32>>("end_dist")?
                            .or_else(|| opts.get::<Option<f32>>("end").ok().flatten())
                            .unwrap_or(24.0),
                        "fog.end",
                    )?;
                    let exp_mode = opts
                        .get::<Option<bool>>("exp")?
                        .or_else(|| opts.get::<Option<bool>>("exp_mode").ok().flatten())
                        .unwrap_or(false);
                    s.fog = Some(FogSpec {
                        color,
                        density,
                        start,
                        end,
                        exp_mode,
                    });
                }
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "fog: expected table or nil, got {}",
                        other.type_name()
                    )));
                }
            }
            lua.pack(this.clone())
        });
        methods.add_method("light", |lua, this, opts: Table| {
            let kind_str = opts
                .get::<Option<String>>("kind")?
                .or_else(|| opts.get::<Option<String>>("type").ok().flatten())
                .unwrap_or_else(|| "directional".to_string());
            let color = match opts.get::<Option<Value>>("color")? {
                Some(v) if !matches!(v, Value::Nil) => parse_render_color(&v)?,
                _ => Rgba::WHITE,
            };
            let intensity = finite_f32(
                opts.get::<Option<f32>>("intensity")?.unwrap_or(1.0),
                "light.intensity",
            )?
            .max(0.0);

            let kind = match kind_str.as_str() {
                "directional" | "dir" => {
                    let dir = opts
                        .get::<Option<Value>>("dir")?
                        .or_else(|| opts.get::<Option<Value>>("direction").ok().flatten())
                        .map(|v| read_vec3(&v, Vec3::new(-0.4, -1.0, -0.5), "light.dir"))
                        .transpose()?
                        .unwrap_or(Vec3::new(-0.4, -1.0, -0.5));
                    let cast_shadow = opts
                        .get::<Option<bool>>("cast_shadow")?
                        .or_else(|| opts.get::<Option<bool>>("shadow").ok().flatten())
                        .unwrap_or(true);
                    LightKind::Directional { dir, cast_shadow }
                }
                "point" => {
                    let pos = opts
                        .get::<Option<Value>>("pos")?
                        .or_else(|| opts.get::<Option<Value>>("position").ok().flatten())
                        .map(|v| read_vec3(&v, Vec3::new(0.0, 2.0, 0.0), "light.pos"))
                        .transpose()?
                        .unwrap_or(Vec3::new(0.0, 2.0, 0.0));
                    let range = finite_f32(
                        opts.get::<Option<f32>>("range")?.unwrap_or(12.0),
                        "light.range",
                    )?
                    .max(0.1);
                    LightKind::Point { pos, range }
                }
                "spot" => {
                    let pos = opts
                        .get::<Option<Value>>("pos")?
                        .or_else(|| opts.get::<Option<Value>>("position").ok().flatten())
                        .map(|v| read_vec3(&v, Vec3::new(0.0, 3.0, 2.0), "light.pos"))
                        .transpose()?
                        .unwrap_or(Vec3::new(0.0, 3.0, 2.0));
                    let dir = opts
                        .get::<Option<Value>>("dir")?
                        .or_else(|| opts.get::<Option<Value>>("direction").ok().flatten())
                        .map(|v| read_vec3(&v, Vec3::new(0.0, -1.0, -0.5), "light.dir"))
                        .transpose()?
                        .unwrap_or(Vec3::new(0.0, -1.0, -0.5));
                    let range = finite_f32(
                        opts.get::<Option<f32>>("range")?.unwrap_or(16.0),
                        "light.range",
                    )?
                    .max(0.1);
                    let inner_cos = match opts.get::<Option<f32>>("inner_cos")? {
                        Some(c) => finite_f32(c, "light.inner_cos")?,
                        None => {
                            let deg = finite_f32(
                                opts.get::<Option<f32>>("inner_angle")?.unwrap_or(18.0),
                                "light.inner_angle",
                            )?;
                            cos(deg.to_radians())
                        }
                    };
                    let outer_cos = match opts.get::<Option<f32>>("outer_cos")? {
                        Some(c) => finite_f32(c, "light.outer_cos")?,
                        None => {
                            let deg = finite_f32(
                                opts.get::<Option<f32>>("outer_angle")?.unwrap_or(32.0),
                                "light.outer_angle",
                            )?;
                            cos(deg.to_radians())
                        }
                    };
                    LightKind::Spot {
                        pos,
                        dir,
                        range,
                        inner_cos: inner_cos.max(outer_cos + 1e-4).clamp(-1.0, 1.0),
                        outer_cos: outer_cos.clamp(-1.0, 1.0),
                    }
                }
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "light.kind: expected 'directional'|'point'|'spot', got '{other}'"
                    )));
                }
            };

            this.0
                .lock()
                .unwrap()
                .add_light(Light3D {
                    kind,
                    color,
                    intensity,
                })
                .map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
        methods.add_method("draw", |lua, this, (arg1, arg2): (Value, Option<Table>)| {
            let (mesh_ud, opts_tbl): (LuaMesh, Option<Table>) = match arg1 {
                Value::UserData(ud) => (ud.borrow::<LuaMesh>()?.clone(), arg2),
                Value::Table(t) => {
                    let m = t.get::<LuaMesh>("mesh")?;
                    (m, Some(t))
                }
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "scene3d:draw: expected Mesh or options table, got {}",
                        other.type_name()
                    )));
                }
            };

            let mesh_arc = Arc::clone(&*mesh_ud.0.lock().unwrap());
            let mut model = Mat4::IDENTITY;
            let mut material = Material3D::default();
            let mut kernel = None;
            let mut uniforms: Vec<UniformVal> = Vec::new();
            let mut fields: Vec<FieldSnapshot> = Vec::new();
            let mut instances: Vec<(Mat4, Option<Rgba>)> = Vec::new();

            if let Some(opts) = opts_tbl {
                if let Some(mv) = opts
                    .get::<Option<Value>>("model")?
                    .or_else(|| opts.get::<Option<Value>>("transform").ok().flatten())
                    && !matches!(mv, Value::Nil)
                {
                    model = read_mat4(&mv, "draw.model")?;
                }
                material = parse_material_table(&opts, material)?;
                if let Some(mat_tbl) = opts.get::<Option<Table>>("material")? {
                    material = parse_material_table(&mat_tbl, material)?;
                }
                if let Some(k) = opts.get::<Option<LuaKernel>>("kernel")? {
                    let (u_map, f_from_u) =
                        if let Some(ut) = opts.get::<Option<Table>>("uniforms")? {
                            parse_uniforms_and_fields(&ut)?
                        } else {
                            parse_uniforms_and_fields(&opts)?
                        };
                    let mut f_snaps: HashMap<String, FieldSnapshot> = HashMap::new();
                    for (name, lf) in f_from_u {
                        f_snaps.insert(name, lf.0.lock().unwrap().snapshot());
                    }
                    if let Some(ft) = opts.get::<Option<Table>>("fields")? {
                        for pair in ft.pairs::<String, Value>() {
                            let (name, val) = pair?;
                            if let Value::UserData(ud) = val
                                && let Ok(lf) = ud.borrow::<LuaField>()
                            {
                                f_snaps.insert(name, lf.0.lock().unwrap().snapshot());
                            }
                        }
                    }
                    uniforms = k.0.bind_uniforms(&u_map).map_err(mlua::Error::runtime)?;
                    fields = k.0.bind_fields(&f_snaps).map_err(mlua::Error::runtime)?;
                    kernel = Some(Arc::clone(&k.0));
                }
                if let Some(inst_tbl) = opts.get::<Option<Table>>("instances")? {
                    for entry in inst_tbl.sequence_values::<Value>() {
                        match entry? {
                            Value::UserData(ud) => {
                                instances.push((ud.borrow::<LuaMat4>()?.0, None));
                            }
                            Value::Table(it) => {
                                let im = it
                                    .get::<Option<Value>>("model")?
                                    .or_else(|| it.get::<Option<Value>>("transform").ok().flatten())
                                    .map(|v| read_mat4(&v, "draw.instance.model"))
                                    .transpose()?
                                    .unwrap_or(Mat4::IDENTITY);
                                let ic = it
                                    .get::<Option<Value>>("color")?
                                    .or_else(|| it.get::<Option<Value>>("tint").ok().flatten())
                                    .filter(|v| !matches!(v, Value::Nil))
                                    .map(|v| parse_render_color(&v))
                                    .transpose()?;
                                instances.push((im, ic));
                            }
                            other => {
                                return Err(mlua::Error::runtime(format!(
                                    "draw.instances entry: expected mat4 or table, got {}",
                                    other.type_name()
                                )));
                            }
                        }
                    }
                }
            }

            this.0.lock().unwrap().draw(DrawCall3D {
                mesh: mesh_arc,
                model,
                material,
                kernel,
                uniforms,
                fields,
                instances,
            });
            lua.pack(this.clone())
        });
        methods.add_method("render", |lua, this, surface_val: Value| {
            let surf_ud = match surface_val {
                Value::UserData(ud) => ud,
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "scene3d:render: expected Surface, got {}",
                        other.type_name()
                    )));
                }
            };
            let surf_lua = surf_ud.borrow::<LuaSurface>()?.clone();
            let budget_arc = get_or_default_budget(lua);
            let mut surf = surf_lua.0.lock().unwrap();
            let mut budget = budget_arc.lock().unwrap();
            let scene = this.0.lock().unwrap();
            scene
                .render(&mut surf, Some(&mut *budget))
                .map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
    }
}

pub fn register_3d_api(lua: &Lua, egotop: &Table) -> LuaResult<()> {
    let mesh_tbl = lua.create_table()?;

    mesh_tbl.set(
        "new",
        lua.create_function(|lua_inner, opts: Table| {
            let tracker = get_or_default_tracker(lua_inner);
            let verts_tbl: Table = opts.get("vertices")?;
            let inds_tbl: Table = opts.get("indices")?;
            let compute_normals = opts
                .get::<Option<bool>>("compute_normals")?
                .unwrap_or(false);
            let one_based = opts.get::<Option<bool>>("one_based")?.unwrap_or(false);

            let mut verts = Vec::with_capacity(verts_tbl.raw_len());
            for entry in verts_tbl.sequence_values::<Table>() {
                let vt = entry?;
                let pos_v: Value = vt
                    .get::<Option<Value>>("pos")?
                    .or_else(|| vt.get::<Option<Value>>(1).ok().flatten())
                    .ok_or_else(|| mlua::Error::runtime("mesh.new vertex missing 'pos'"))?;
                let pos = read_vec3(&pos_v, Vec3::ZERO, "mesh.new.pos")?;
                let normal = match vt.get::<Option<Value>>("normal")? {
                    Some(v) if !matches!(v, Value::Nil) => {
                        let n = read_vec3(&v, Vec3::new(0.0, 1.0, 0.0), "mesh.new.normal")?;
                        if n.length_sq() > 1e-12 {
                            n.normalize()
                        } else {
                            Vec3::new(0.0, 1.0, 0.0)
                        }
                    }
                    _ => Vec3::new(0.0, 1.0, 0.0),
                };
                let uv = match vt.get::<Option<Value>>("uv")? {
                    Some(v) if !matches!(v, Value::Nil) => read_vec2(&v, "mesh.new.uv")?,
                    _ => Vec2::ZERO,
                };
                let color = match vt.get::<Option<Value>>("color")? {
                    Some(v) if !matches!(v, Value::Nil) => parse_render_color(&v)?,
                    _ => Rgba::WHITE,
                };
                verts.push(Vertex {
                    pos,
                    normal,
                    uv,
                    color,
                });
            }

            let mut inds = Vec::with_capacity(inds_tbl.raw_len());
            for entry in inds_tbl.sequence_values::<i64>() {
                let raw = entry?;
                let adj = if one_based { raw - 1 } else { raw };
                if adj < 0 {
                    return Err(mlua::Error::runtime(format!(
                        "mesh.new: negative vertex index {raw}"
                    )));
                }
                inds.push(adj as u32);
            }

            let m = Mesh::from_raw(verts, inds, compute_normals, tracker)
                .map_err(mlua::Error::runtime)?;
            Ok(wrap_mesh(m))
        })?,
    )?;

    mesh_tbl.set(
        "box",
        lua.create_function(|lua_inner, (sx, sy, sz): (f32, Option<f32>, Option<f32>)| {
            let tracker = get_or_default_tracker(lua_inner);
            let sx = finite_f32(sx, "mesh.box.sx")?;
            let sy = finite_f32(sy.unwrap_or(sx), "mesh.box.sy")?;
            let sz = finite_f32(sz.unwrap_or(sx), "mesh.box.sz")?;
            let m = Mesh::box_mesh(sx, sy, sz, tracker).map_err(mlua::Error::runtime)?;
            Ok(wrap_mesh(m))
        })?,
    )?;

    mesh_tbl.set(
        "sphere",
        lua.create_function(
            |lua_inner, (r, rings, segs): (Option<f32>, Option<u32>, Option<u32>)| {
                let tracker = get_or_default_tracker(lua_inner);
                let r = finite_f32(r.unwrap_or(1.0), "mesh.sphere.radius")?;
                let m = Mesh::sphere(r, rings.unwrap_or(16), segs.unwrap_or(24), tracker)
                    .map_err(mlua::Error::runtime)?;
                Ok(wrap_mesh(m))
            },
        )?,
    )?;

    mesh_tbl.set(
        "cylinder",
        lua.create_function(
            |lua_inner,
             (r, h, segs, capped): (Option<f32>, Option<f32>, Option<u32>, Option<bool>)| {
                let tracker = get_or_default_tracker(lua_inner);
                let r = finite_f32(r.unwrap_or(0.5), "mesh.cylinder.radius")?;
                let h = finite_f32(h.unwrap_or(1.0), "mesh.cylinder.height")?;
                let m = Mesh::cylinder(r, h, segs.unwrap_or(20), capped.unwrap_or(true), tracker)
                    .map_err(mlua::Error::runtime)?;
                Ok(wrap_mesh(m))
            },
        )?,
    )?;

    mesh_tbl.set(
        "cone",
        lua.create_function(
            |lua_inner,
             (r, h, segs, capped): (Option<f32>, Option<f32>, Option<u32>, Option<bool>)| {
                let tracker = get_or_default_tracker(lua_inner);
                let r = finite_f32(r.unwrap_or(0.5), "mesh.cone.radius")?;
                let h = finite_f32(h.unwrap_or(1.0), "mesh.cone.height")?;
                let m = Mesh::cone(r, h, segs.unwrap_or(20), capped.unwrap_or(true), tracker)
                    .map_err(mlua::Error::runtime)?;
                Ok(wrap_mesh(m))
            },
        )?,
    )?;

    mesh_tbl.set(
        "plane",
        lua.create_function(
            |lua_inner, (w, d, sx, sz): (Option<f32>, Option<f32>, Option<u32>, Option<u32>)| {
                let tracker = get_or_default_tracker(lua_inner);
                let w = finite_f32(w.unwrap_or(2.0), "mesh.plane.width")?;
                let d = finite_f32(d.unwrap_or(w), "mesh.plane.depth")?;
                let m = Mesh::plane(w, d, sx.unwrap_or(1), sz.unwrap_or(1), tracker)
                    .map_err(mlua::Error::runtime)?;
                Ok(wrap_mesh(m))
            },
        )?,
    )?;

    mesh_tbl.set(
        "torus",
        lua.create_function(
            |lua_inner,
             (maj, min_r, mj, mn): (Option<f32>, Option<f32>, Option<u32>, Option<u32>)| {
                let tracker = get_or_default_tracker(lua_inner);
                let maj = finite_f32(maj.unwrap_or(0.75), "mesh.torus.major_r")?;
                let min_r = finite_f32(min_r.unwrap_or(0.25), "mesh.torus.minor_r")?;
                let m = Mesh::torus(maj, min_r, mj.unwrap_or(24), mn.unwrap_or(14), tracker)
                    .map_err(mlua::Error::runtime)?;
                Ok(wrap_mesh(m))
            },
        )?,
    )?;

    mesh_tbl.set(
        "revolve",
        lua.create_function(|lua_inner, (profile_tbl, segs): (Table, Option<u32>)| {
            let tracker = get_or_default_tracker(lua_inner);
            let mut pts = Vec::with_capacity(profile_tbl.raw_len());
            for entry in profile_tbl.sequence_values::<Value>() {
                pts.push(read_vec2(&entry?, "mesh.revolve.profile")?);
            }
            let m =
                Mesh::revolve(&pts, segs.unwrap_or(20), tracker).map_err(mlua::Error::runtime)?;
            Ok(wrap_mesh(m))
        })?,
    )?;

    mesh_tbl.set(
        "extrude",
        lua.create_function(|lua_inner, (poly_tbl, depth): (Table, Option<f32>)| {
            let tracker = get_or_default_tracker(lua_inner);
            let mut pts = Vec::with_capacity(poly_tbl.raw_len());
            for entry in poly_tbl.sequence_values::<Value>() {
                pts.push(read_vec2(&entry?, "mesh.extrude.polygon")?);
            }
            let d = finite_f32(depth.unwrap_or(1.0), "mesh.extrude.depth")?;
            let m = Mesh::extrude(&pts, d, tracker).map_err(mlua::Error::runtime)?;
            Ok(wrap_mesh(m))
        })?,
    )?;

    egotop.set("mesh", mesh_tbl)?;

    egotop.set(
        "scene3d",
        lua.create_function(|_, opts: Option<Table>| {
            let mut scene = Scene3D::default();
            if let Some(t) = opts {
                if let Some(cam) = t.get::<Option<Table>>("camera")? {
                    apply_camera_opts(&mut scene.camera, &cam)?;
                }
                if let Some(msaa) = t.get::<Option<u32>>("msaa")? {
                    scene.msaa_samples = if msaa >= 2 { 4 } else { 1 };
                }
                if let Some(ss) = t.get::<Option<u32>>("shadow_size")? {
                    scene.shadow_size = ss.clamp(64, 1024);
                }
                if let Some(cc) = t.get::<Option<Value>>("clear_color")? {
                    scene.clear_color = match cc {
                        Value::Nil | Value::Boolean(false) => None,
                        v => Some(parse_render_color(&v)?),
                    };
                }
                if let Some(sky) = t.get::<Option<Value>>("ambient_sky")?
                    && !matches!(sky, Value::Nil)
                {
                    scene.ambient_sky = parse_render_color(&sky)?;
                }
                if let Some(gnd) = t.get::<Option<Value>>("ambient_ground")?
                    && !matches!(gnd, Value::Nil)
                {
                    scene.ambient_ground = parse_render_color(&gnd)?;
                }
            }
            Ok(LuaScene3D(Arc::new(Mutex::new(scene))))
        })?,
    )?;

    Ok(())
}
