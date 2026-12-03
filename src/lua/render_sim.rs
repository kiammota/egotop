//! Lua bindings for Render Core v2 `Field` (2D/3D simulation grids) and `Points`
//! (high-throughput SoA particle buffers + GPU-like parallel `update` / `step` / `points` render).

use crate::lua::render_api::{
    LuaVec2, LuaVec3, LuaVec4, finite_f32, get_or_default_tracker, parse_render_color,
};
use crate::lua::render_kernel::{LuaKernel, parse_uniforms_and_fields};
use crate::lua::render_surface::get_or_default_budget;
use crate::render::color::Rgba;
use crate::render::field::{Field, FieldAddress, FieldFilter, FieldReduceOp};
use crate::render::math::Vec3;
use crate::render::points::{
    BoundsMode, PointCoordSpace, PointEmitSpec, PointShape, Points, PointsRenderOpts,
    PointsStepOpts,
};
use mlua::{
    FromLua, Lua, MultiValue, Result as LuaResult, Table, UserData, UserDataFields,
    UserDataMethods, Value,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct LuaField(pub Arc<Mutex<Field>>);

#[derive(Clone)]
pub struct LuaPoints(pub Arc<Mutex<Points>>);

impl FromLua for LuaField {
    fn from_lua(value: Value, _: &Lua) -> LuaResult<Self> {
        match value {
            Value::UserData(ud) => Ok(ud.borrow::<Self>()?.clone()),
            _ => Err(mlua::Error::FromLuaConversionError {
                from: value.type_name(),
                to: "Field".to_string(),
                message: Some("expected Field".to_string()),
            }),
        }
    }
}

impl FromLua for LuaPoints {
    fn from_lua(value: Value, _: &Lua) -> LuaResult<Self> {
        match value {
            Value::UserData(ud) => Ok(ud.borrow::<Self>()?.clone()),
            _ => Err(mlua::Error::FromLuaConversionError {
                from: value.type_name(),
                to: "Points".to_string(),
                message: Some("expected Points".to_string()),
            }),
        }
    }
}

fn read_vec3_default(v: &Value, default_z: f32, ctx: &str) -> LuaResult<Vec3> {
    match v {
        Value::UserData(ud) => {
            if let Ok(v3) = ud.borrow::<LuaVec3>() {
                return Ok(v3.0);
            }
            if let Ok(v2) = ud.borrow::<LuaVec2>() {
                return Ok(Vec3::new(v2.0.x, v2.0.y, default_z));
            }
            Err(mlua::Error::runtime(format!(
                "{ctx}: expected vec2 or vec3"
            )))
        }
        Value::Table(t) => {
            let x = t
                .get::<Option<f32>>("x")?
                .or_else(|| t.get::<Option<f32>>(1).ok().flatten())
                .unwrap_or(0.0);
            let y = t
                .get::<Option<f32>>("y")?
                .or_else(|| t.get::<Option<f32>>(2).ok().flatten())
                .unwrap_or(0.0);
            let z = t
                .get::<Option<f32>>("z")?
                .or_else(|| t.get::<Option<f32>>(3).ok().flatten())
                .unwrap_or(default_z);
            Ok(Vec3::new(
                finite_f32(x, ctx)?,
                finite_f32(y, ctx)?,
                finite_f32(z, ctx)?,
            ))
        }
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: expected vec or table"
        ))),
    }
}

fn read_f4_value(v: &Value, ctx: &str) -> LuaResult<[f32; 4]> {
    match v {
        Value::Nil => Ok([0.0; 4]),
        Value::Number(n) => {
            let f = finite_f32(*n as f32, ctx)?;
            Ok([f, 0.0, 0.0, 0.0])
        }
        Value::Integer(i) => Ok([*i as f32, 0.0, 0.0, 0.0]),
        Value::UserData(ud) => {
            if let Ok(v2) = ud.borrow::<LuaVec2>() {
                return Ok([v2.0.x, v2.0.y, 0.0, 0.0]);
            }
            if let Ok(v3) = ud.borrow::<LuaVec3>() {
                return Ok([v3.0.x, v3.0.y, v3.0.z, 0.0]);
            }
            if let Ok(v4) = ud.borrow::<LuaVec4>() {
                return Ok([v4.0.x, v4.0.y, v4.0.z, v4.0.w]);
            }
            Err(mlua::Error::runtime(format!(
                "{ctx}: expected scalar or vec"
            )))
        }
        Value::Table(t) => {
            let mut out = [0.0f32; 4];
            for (i, slot) in out.iter_mut().enumerate() {
                if let Some(fv) = t.get::<Option<f32>>(i + 1)? {
                    *slot = finite_f32(fv, ctx)?;
                }
            }
            if let Some(x) = t.get::<Option<f32>>("x")? {
                out[0] = finite_f32(x, ctx)?;
            }
            if let Some(y) = t.get::<Option<f32>>("y")? {
                out[1] = finite_f32(y, ctx)?;
            }
            if let Some(z) = t.get::<Option<f32>>("z")? {
                out[2] = finite_f32(z, ctx)?;
            }
            if let Some(w) = t.get::<Option<f32>>("w")? {
                out[3] = finite_f32(w, ctx)?;
            }
            Ok(out)
        }
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: expected number, vec, or table"
        ))),
    }
}

fn dispatch_field_run(
    lua: &Lua,
    target: &Arc<Mutex<Field>>,
    kernel: &LuaKernel,
    opts: Option<Table>,
) -> LuaResult<()> {
    let mut u_map = HashMap::new();
    let mut f_map = HashMap::new();
    if let Some(t) = opts.as_ref() {
        let (u, f) = parse_uniforms_and_fields(t)?;
        u_map = u;
        f_map = f;
    }
    let bound_u = kernel
        .0
        .bind_uniforms(&u_map)
        .map_err(mlua::Error::runtime)?;

    // Allow self-reference cleanly via snapshot if target field is absent from `inputs` or passed as input
    let mut snapshots = HashMap::new();
    let mut self_snap = None;
    for (name, field_ud) in &f_map {
        if Arc::ptr_eq(&field_ud.0, target) {
            let s = self_snap
                .get_or_insert_with(|| target.lock().unwrap().snapshot())
                .clone();
            snapshots.insert(name.clone(), s);
        } else {
            snapshots.insert(name.clone(), field_ud.0.lock().unwrap().snapshot());
        }
    }
    let bound_f = kernel
        .0
        .bind_fields(&snapshots)
        .map_err(mlua::Error::runtime)?;

    let budget_arc = get_or_default_budget(lua);
    let mut budget_g = budget_arc.lock().unwrap();
    let mut field_g = target.lock().unwrap();
    kernel
        .0
        .run_on_field(&mut field_g, &bound_u, &bound_f, Some(&mut budget_g))
        .map_err(mlua::Error::runtime)
}

impl UserData for LuaField {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("width", |_, this| Ok(this.0.lock().unwrap().width));
        fields.add_field_method_get("height", |_, this| Ok(this.0.lock().unwrap().height));
        fields.add_field_method_get("depth", |_, this| Ok(this.0.lock().unwrap().depth));
        fields.add_field_method_get("channels", |_, this| Ok(this.0.lock().unwrap().channels));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("size", |_, this, ()| {
            let g = this.0.lock().unwrap();
            Ok((g.width, g.height, g.depth))
        });
        methods.add_method("memory_bytes", |_, this, ()| {
            Ok(this.0.lock().unwrap().memory_bytes())
        });
        methods.add_method("clear", |_, this, val: Option<Value>| {
            let v = match val {
                Some(ref vv) => read_f4_value(vv, "field:clear")?,
                None => [0.0; 4],
            };
            this.0.lock().unwrap().clear(v);
            Ok(())
        });
        methods.add_method("swap", |_, this, other: LuaField| {
            if Arc::ptr_eq(&this.0, &other.0) {
                return Ok(());
            }
            let mut a = this.0.lock().unwrap();
            let mut b = other.0.lock().unwrap();
            a.swap(&mut b).map_err(mlua::Error::runtime)
        });
        let fill_fn = |lua: &Lua, this: &LuaField, (kernel, opts): (LuaKernel, Option<Table>)| {
            dispatch_field_run(lua, &this.0, &kernel, opts)
        };
        methods.add_method("run", fill_fn);
        methods.add_method("fill", fill_fn);

        methods.add_method(
            "splat",
            |_, this, (pos, val, radius, opts): (Value, Value, Option<f32>, Option<Table>)| {
                let p = read_vec3_default(&pos, 0.5, "field:splat.pos")?;
                let v = read_f4_value(&val, "field:splat.val")?;
                let r = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("radius").ok().flatten())
                    .or(radius)
                    .unwrap_or(0.06);
                let additive = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<bool>>("additive").ok().flatten())
                    .unwrap_or(true);
                this.0.lock().unwrap().splat(
                    p.x,
                    p.y,
                    p.z,
                    v,
                    finite_f32(r, "field:splat.radius")?,
                    additive,
                );
                Ok(())
            },
        );
        methods.add_method("sample", |_, this, (u, v, w): (f32, f32, Option<f32>)| {
            let out = this.0.lock().unwrap().sample(
                finite_f32(u, "field:sample.u")?,
                finite_f32(v, "field:sample.v")?,
                finite_f32(w.unwrap_or(0.5), "field:sample.w")?,
            );
            Ok(LuaVec4(crate::render::math::Vec4::new(
                out[0], out[1], out[2], out[3],
            )))
        });
        methods.add_method("reduce", |lua, this, op_str: String| {
            let op = FieldReduceOp::parse(&op_str).map_err(mlua::Error::runtime)?;
            let budget_arc = get_or_default_budget(lua);
            let mut b = budget_arc.lock().unwrap();
            let res = this
                .0
                .lock()
                .unwrap()
                .reduce(op, Some(&mut b))
                .map_err(mlua::Error::runtime)?;
            Ok(LuaVec4(crate::render::math::Vec4::new(
                res[0], res[1], res[2], res[3],
            )))
        });
    }
}

impl UserData for LuaPoints {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("capacity", |_, this| Ok(this.0.lock().unwrap().capacity));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("count", |_, this, ()| Ok(this.0.lock().unwrap().count()));
        methods.add_method("clear", |_, this, ()| {
            this.0.lock().unwrap().clear();
            Ok(())
        });
        methods.add_method("memory_bytes", |_, this, ()| {
            Ok(this.0.lock().unwrap().memory_bytes())
        });
        methods.add_method("impacts_count", |_, this, ()| {
            Ok(this.0.lock().unwrap().last_impacts.len())
        });

        methods.add_method("emit", |_, this, arg: Table| {
            if let Some(count) = arg.get::<Option<usize>>("count")? {
                let p_min = arg
                    .get::<Option<Value>>("pos_min")?
                    .map(|v| read_vec3_default(&v, 0.0, "emit.pos_min"))
                    .transpose()?
                    .unwrap_or(Vec3::new(0.0, 0.0, 0.0));
                let p_max = arg
                    .get::<Option<Value>>("pos_max")?
                    .map(|v| read_vec3_default(&v, 0.0, "emit.pos_max"))
                    .transpose()?
                    .unwrap_or(Vec3::new(1.0, 1.0, 0.0));
                let v_min = arg
                    .get::<Option<Value>>("vel_min")?
                    .map(|v| read_vec3_default(&v, 0.0, "emit.vel_min"))
                    .transpose()?
                    .unwrap_or(Vec3::ZERO);
                let v_max = arg
                    .get::<Option<Value>>("vel_max")?
                    .map(|v| read_vec3_default(&v, 0.0, "emit.vel_max"))
                    .transpose()?
                    .unwrap_or(Vec3::ZERO);
                let col_a = arg
                    .get::<Option<Value>>("color")?
                    .or_else(|| arg.get::<Option<Value>>("color_a").ok().flatten())
                    .map(|v| parse_render_color(&v))
                    .transpose()?
                    .unwrap_or(Rgba::WHITE);
                let col_b = arg
                    .get::<Option<Value>>("color_b")?
                    .map(|v| parse_render_color(&v))
                    .transpose()?
                    .unwrap_or(col_a);
                let sz = arg.get::<Option<f32>>("size")?.unwrap_or(1.2);
                let sz_max = arg.get::<Option<f32>>("size_max")?.unwrap_or(sz);
                let lf = arg.get::<Option<f32>>("life")?.unwrap_or(1.5);
                let lf_max = arg.get::<Option<f32>>("life_max")?.unwrap_or(lf);
                let glyph = arg
                    .get::<Option<String>>("glyph")?
                    .and_then(|s| s.chars().next())
                    .unwrap_or('.');
                let seed = arg.get::<Option<u64>>("seed")?.unwrap_or(1);
                let spawned = this.0.lock().unwrap().emit_seeded_box(
                    count,
                    p_min,
                    p_max,
                    v_min,
                    v_max,
                    col_a,
                    col_b,
                    (sz, sz_max),
                    (lf, lf_max),
                    glyph,
                    seed,
                );
                return Ok(spawned);
            }

            // Otherwise list of particle tables or single particle spec
            let mut g = this.0.lock().unwrap();
            let push_tbl = |pts: &mut Points, t: &Table| -> LuaResult<bool> {
                let pos = t
                    .get::<Option<Value>>("pos")?
                    .map(|v| read_vec3_default(&v, 0.0, "emit.pos"))
                    .transpose()?
                    .unwrap_or(Vec3::new(
                        t.get::<Option<f32>>("x")?.unwrap_or(0.0),
                        t.get::<Option<f32>>("y")?.unwrap_or(0.0),
                        t.get::<Option<f32>>("z")?.unwrap_or(0.0),
                    ));
                let vel = t
                    .get::<Option<Value>>("vel")?
                    .map(|v| read_vec3_default(&v, 0.0, "emit.vel"))
                    .transpose()?
                    .unwrap_or(Vec3::new(
                        t.get::<Option<f32>>("vx")?.unwrap_or(0.0),
                        t.get::<Option<f32>>("vy")?.unwrap_or(0.0),
                        t.get::<Option<f32>>("vz")?.unwrap_or(0.0),
                    ));
                let color = t
                    .get::<Option<Value>>("color")?
                    .map(|v| parse_render_color(&v))
                    .transpose()?
                    .unwrap_or(Rgba::WHITE);
                let size = t.get::<Option<f32>>("size")?.unwrap_or(1.0);
                let life = t.get::<Option<f32>>("life")?.unwrap_or(1.0);
                let seed = t.get::<Option<f32>>("seed")?.unwrap_or(0.0);
                let custom0 = t.get::<Option<f32>>("custom0")?.unwrap_or(0.0);
                let glyph = t
                    .get::<Option<String>>("glyph")?
                    .and_then(|s| s.chars().next())
                    .unwrap_or('.');
                Ok(pts.push(PointEmitSpec {
                    pos,
                    vel,
                    color,
                    size,
                    life,
                    seed,
                    custom0,
                    custom1: 0.0,
                    glyph,
                }))
            };

            let mut spawned = 0usize;
            if arg.raw_len() > 0 {
                for entry in arg.sequence_values::<Table>() {
                    if push_tbl(&mut g, &entry?)? {
                        spawned += 1;
                    }
                }
            } else if push_tbl(&mut g, &arg)? {
                spawned = 1;
            }
            Ok(spawned)
        });

        methods.add_method(
            "emit_from_impacts",
            |_, this, (src, opts): (LuaPoints, Option<Table>)| {
                let per_impact = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<usize>>("per_impact").ok().flatten())
                    .unwrap_or(3);
                let speed = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("speed").ok().flatten())
                    .unwrap_or(0.18);
                let spread = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("spread").ok().flatten())
                    .unwrap_or(0.8);
                let col = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<Value>>("color").ok().flatten())
                    .map(|v| parse_render_color(&v))
                    .transpose()?
                    .unwrap_or(Rgba::new(0.7, 0.85, 1.0, 0.7));
                let size = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("size").ok().flatten())
                    .unwrap_or(1.0);
                let life = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("life").ok().flatten())
                    .unwrap_or(0.25);
                let glyph = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<String>>("glyph").ok().flatten())
                    .and_then(|s| s.chars().next())
                    .unwrap_or('*');
                let seed = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<u64>>("seed").ok().flatten())
                    .unwrap_or(1);

                let impacts = src.0.lock().unwrap().last_impacts.clone();
                let count = this.0.lock().unwrap().emit_from_impacts(
                    &impacts, per_impact, speed, spread, col, size, life, glyph, seed,
                );
                Ok(count)
            },
        );

        methods.add_method(
            "update",
            |lua, this, (kernel, opts): (LuaKernel, Option<Table>)| {
                let (u_map, f_map) = if let Some(t) = opts.as_ref() {
                    parse_uniforms_and_fields(t)?
                } else {
                    (HashMap::new(), HashMap::new())
                };
                let bound_u = kernel
                    .0
                    .bind_uniforms(&u_map)
                    .map_err(mlua::Error::runtime)?;
                let mut snaps = HashMap::new();
                for (k, fld) in f_map {
                    snaps.insert(k, fld.0.lock().unwrap().snapshot());
                }
                let bound_f = kernel.0.bind_fields(&snaps).map_err(mlua::Error::runtime)?;
                let budget_arc = get_or_default_budget(lua);
                let mut budget_g = budget_arc.lock().unwrap();
                this.0
                    .lock()
                    .unwrap()
                    .update_with_kernel(&kernel.0, &bound_u, &bound_f, Some(&mut budget_g))
                    .map_err(mlua::Error::runtime)
            },
        );

        methods.add_method("step", |lua, this, (dt, opts): (f32, Option<Table>)| {
            let t_ref = opts.as_ref();
            let gravity = t_ref
                .and_then(|t| t.get::<Option<Value>>("gravity").ok().flatten())
                .map(|v| read_vec3_default(&v, 0.0, "step.gravity"))
                .transpose()?
                .unwrap_or(Vec3::ZERO);
            let drag = t_ref
                .and_then(|t| t.get::<Option<f32>>("drag").ok().flatten())
                .unwrap_or(0.0);
            let bounds = t_ref
                .and_then(|t| t.get::<Option<String>>("bounds").ok().flatten())
                .map(|s| BoundsMode::parse(&s))
                .transpose()
                .map_err(mlua::Error::runtime)?
                .unwrap_or(BoundsMode::None);
            let field_strength = t_ref
                .and_then(|t| t.get::<Option<f32>>("field_strength").ok().flatten())
                .unwrap_or(1.0);
            let age_life = t_ref
                .and_then(|t| t.get::<Option<bool>>("age_life").ok().flatten())
                .unwrap_or(true);
            let restitution = t_ref
                .and_then(|t| t.get::<Option<f32>>("restitution").ok().flatten())
                .unwrap_or(0.4);
            let kill_on_hit = t_ref
                .and_then(|t| t.get::<Option<bool>>("kill_on_hit").ok().flatten())
                .unwrap_or(false);

            let force_snap = t_ref
                .and_then(|t| t.get::<Option<LuaField>>("field").ok().flatten())
                .map(|f| f.0.lock().unwrap().snapshot());

            let sdf_k = t_ref.and_then(|t| t.get::<Option<LuaKernel>>("sdf").ok().flatten());
            let mut sdf_u = Vec::new();
            if let Some(ref k) = sdf_k {
                let u_map = t_ref
                    .and_then(|t| t.get::<Option<Table>>("sdf_uniforms").ok().flatten())
                    .map(|ut| parse_uniforms_and_fields(&ut))
                    .transpose()?
                    .map(|(u, _)| u)
                    .unwrap_or_default();
                sdf_u = k.0.bind_uniforms(&u_map).map_err(mlua::Error::runtime)?;
            }

            let step_opts = PointsStepOpts {
                dt: finite_f32(dt, "points:step.dt")?,
                gravity,
                drag,
                bounds,
                field_strength,
                age_life,
                restitution,
                kill_on_hit,
            };

            let budget_arc = get_or_default_budget(lua);
            let mut budget_g = budget_arc.lock().unwrap();
            let sdf_arg = sdf_k
                .as_ref()
                .map(|k| (k.0.as_ref(), sdf_u.as_slice(), &[][..]));
            this.0
                .lock()
                .unwrap()
                .step(step_opts, force_snap.as_ref(), sdf_arg, Some(&mut budget_g))
                .map_err(mlua::Error::runtime)
        });

        methods.add_method(
            "sort_by_depth",
            |_, this, (eye, desc): (Option<Value>, Option<bool>)| {
                let e = eye
                    .as_ref()
                    .map(|v| read_vec3_default(v, 0.0, "sort_by_depth.eye"))
                    .transpose()?
                    .unwrap_or(Vec3::ZERO);
                this.0
                    .lock()
                    .unwrap()
                    .sort_by_depth(e, desc.unwrap_or(true));
                Ok(())
            },
        );
    }
}

pub fn parse_points_render_opts(opts: Option<&Table>) -> LuaResult<PointsRenderOpts> {
    let mut o = PointsRenderOpts::default();
    let Some(t) = opts else {
        return Ok(o);
    };
    if let Some(sh) = t.get::<Option<String>>("shape")? {
        o.shape = PointShape::parse(&sh).map_err(mlua::Error::runtime)?;
    }
    if let Some(cs) = t
        .get::<Option<String>>("coord_space")?
        .or_else(|| t.get::<Option<String>>("space").ok().flatten())
    {
        o.coord_space = PointCoordSpace::parse(&cs).map_err(mlua::Error::runtime)?;
    }
    if let Some(bm) = t.get::<Option<String>>("blend")? {
        o.blend = crate::render::surface::BlendMode::parse(&bm).map_err(mlua::Error::runtime)?;
    }
    if let Some(op) = t.get::<Option<f32>>("opacity")? {
        o.opacity = op;
    }
    if let Some(ss) = t.get::<Option<f32>>("streak_scale")? {
        o.streak_scale = ss;
    }
    if let Some(sz) = t.get::<Option<f32>>("size_scale")? {
        o.size_scale = sz;
    }
    if let Some(ms) = t.get::<Option<f32>>("max_streak_px")? {
        o.max_streak_px = ms;
    }
    if let Some(fl) = t.get::<Option<bool>>("fade_with_life")? {
        o.fade_with_life = fl;
    }
    Ok(o)
}

pub fn register_sim_api(lua: &Lua, egotop: &Table) -> LuaResult<()> {
    // egotop.field({ width, height, depth?, channels?, filter?, address? }) or positional (w, h, opts?)
    egotop.set(
        "field",
        lua.create_function(|lua_inner, args: MultiValue| {
            let v: Vec<Value> = args.into_iter().collect();
            let (w, h, d, ch, filter, addr) = match v.first() {
                Some(Value::Table(t)) => (
                    t.get::<Option<u32>>("width")?
                        .or_else(|| t.get::<Option<u32>>("w").ok().flatten())
                        .unwrap_or(32),
                    t.get::<Option<u32>>("height")?
                        .or_else(|| t.get::<Option<u32>>("h").ok().flatten())
                        .unwrap_or(32),
                    t.get::<Option<u32>>("depth")?
                        .or_else(|| t.get::<Option<u32>>("d").ok().flatten())
                        .unwrap_or(1),
                    t.get::<Option<usize>>("channels")?.unwrap_or(1),
                    t.get::<Option<String>>("filter")?
                        .map(|s| FieldFilter::parse(&s))
                        .transpose()
                        .map_err(mlua::Error::runtime)?
                        .unwrap_or(FieldFilter::Bilinear),
                    t.get::<Option<String>>("address")?
                        .map(|s| FieldAddress::parse(&s))
                        .transpose()
                        .map_err(mlua::Error::runtime)?
                        .unwrap_or(FieldAddress::Clamp),
                ),
                Some(Value::Integer(wi)) => {
                    let hi = match v.get(1) {
                        Some(Value::Integer(h)) => (*h).max(1) as u32,
                        _ => 32,
                    };
                    let opts = v.get(2).and_then(|val| match val {
                        Value::Table(t) => Some(t),
                        _ => None,
                    });
                    (
                        (*wi).max(1) as u32,
                        hi,
                        opts.and_then(|t| t.get::<Option<u32>>("depth").ok().flatten())
                            .unwrap_or(1),
                        opts.and_then(|t| t.get::<Option<usize>>("channels").ok().flatten())
                            .unwrap_or(1),
                        FieldFilter::Bilinear,
                        FieldAddress::Clamp,
                    )
                }
                _ => {
                    return Err(mlua::Error::runtime(
                        "egotop.field expected opts table or (w, h, opts?)",
                    ));
                }
            };
            let tracker = get_or_default_tracker(lua_inner);
            let fld =
                Field::new(w, h, d, ch, filter, addr, tracker).map_err(mlua::Error::runtime)?;
            Ok(LuaField(Arc::new(Mutex::new(fld))))
        })?,
    )?;

    // egotop.points({ capacity }) or egotop.points(capacity)
    egotop.set(
        "points",
        lua.create_function(|lua_inner, arg: Value| {
            let cap = match arg {
                Value::Integer(i) => i.max(0) as usize,
                Value::Number(n) => n.max(0.0) as usize,
                Value::Table(t) => t.get::<Option<usize>>("capacity")?.unwrap_or(1024),
                _ => {
                    return Err(mlua::Error::runtime(
                        "egotop.points expected capacity or { capacity = ... }",
                    ));
                }
            };
            let tracker = get_or_default_tracker(lua_inner);
            let pts = Points::new(cap, tracker).map_err(mlua::Error::runtime)?;
            Ok(LuaPoints(Arc::new(Mutex::new(pts))))
        })?,
    )?;

    Ok(())
}
