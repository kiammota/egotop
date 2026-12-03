//! Lua expression DSL (`egotop.kernel` / `egotop.K`) building compiled parallel VM kernels.

use crate::lua::render_api::{LuaMat3, LuaMat4, LuaVec2, LuaVec3, LuaVec4, finite_f32};
use crate::render::kernel::{
    BinaryOp, BuiltinInput, CompiledKernel, KernelBuilder, SurfaceSampleChannel, UnaryOp,
    UniformVal, ValType,
};
use crate::render::math::{Vec2, Vec3, Vec4};
use crate::render::volume::VolumeMarchParams;
use mlua::{
    FromLua, Function, Lua, MetaMethod, Result as LuaResult, Table, UserData, UserDataMethods,
    Value,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub enum KExprRef {
    Node {
        builder: Arc<Mutex<KernelBuilder>>,
        id: usize,
    },
    UnboundUniform {
        name: String,
        ty: ValType,
    },
}

#[derive(Clone)]
pub struct LuaKExpr(pub KExprRef);

#[derive(Clone)]
pub struct LuaKernel(pub Arc<CompiledKernel>);

impl FromLua for LuaKExpr {
    fn from_lua(value: Value, _: &Lua) -> LuaResult<Self> {
        match value {
            Value::UserData(ud) => Ok(ud.borrow::<Self>()?.clone()),
            _ => Err(mlua::Error::FromLuaConversionError {
                from: value.type_name(),
                to: "KExpr".to_string(),
                message: Some("expected KExpr".to_string()),
            }),
        }
    }
}

impl FromLua for LuaKernel {
    fn from_lua(value: Value, _: &Lua) -> LuaResult<Self> {
        match value {
            Value::UserData(ud) => Ok(ud.borrow::<Self>()?.clone()),
            _ => Err(mlua::Error::FromLuaConversionError {
                from: value.type_name(),
                to: "Kernel".to_string(),
                message: Some("expected compiled Kernel".to_string()),
            }),
        }
    }
}

#[derive(Default)]
struct ActiveBuilderStack {
    stack: Vec<Arc<Mutex<KernelBuilder>>>,
}

fn current_builder(lua: &Lua) -> Option<Arc<Mutex<KernelBuilder>>> {
    lua.app_data_ref::<Arc<Mutex<ActiveBuilderStack>>>()
        .and_then(|s| s.lock().unwrap().stack.last().cloned())
}

fn push_active_builder(lua: &Lua, b: Arc<Mutex<KernelBuilder>>) {
    let st = if let Some(s) = lua.app_data_ref::<Arc<Mutex<ActiveBuilderStack>>>() {
        s.clone()
    } else {
        let s = Arc::new(Mutex::new(ActiveBuilderStack::default()));
        lua.set_app_data(s.clone());
        s
    };
    st.lock().unwrap().stack.push(b);
}

fn pop_active_builder(lua: &Lua) {
    if let Some(s) = lua.app_data_ref::<Arc<Mutex<ActiveBuilderStack>>>() {
        s.lock().unwrap().stack.pop();
    }
}

fn mat3_flat(m: &crate::render::math::Mat3) -> [f32; 9] {
    [
        m.cols[0][0],
        m.cols[0][1],
        m.cols[0][2],
        m.cols[1][0],
        m.cols[1][1],
        m.cols[1][2],
        m.cols[2][0],
        m.cols[2][1],
        m.cols[2][2],
    ]
}

fn mat4_flat(m: &crate::render::math::Mat4) -> [f32; 16] {
    [
        m.cols[0][0],
        m.cols[0][1],
        m.cols[0][2],
        m.cols[0][3],
        m.cols[1][0],
        m.cols[1][1],
        m.cols[1][2],
        m.cols[1][3],
        m.cols[2][0],
        m.cols[2][1],
        m.cols[2][2],
        m.cols[2][3],
        m.cols[3][0],
        m.cols[3][1],
        m.cols[3][2],
        m.cols[3][3],
    ]
}

fn coerce_expr(
    lua: &Lua,
    hint_builder: Option<&Arc<Mutex<KernelBuilder>>>,
    val: &Value,
    ctx: &str,
) -> LuaResult<(Arc<Mutex<KernelBuilder>>, usize)> {
    match val {
        Value::UserData(ud) => {
            if let Ok(k) = ud.borrow::<LuaKExpr>() {
                match &k.0 {
                    KExprRef::Node { builder, id } => return Ok((builder.clone(), *id)),
                    KExprRef::UnboundUniform { name, ty } => {
                        let b = hint_builder
                            .cloned()
                            .or_else(|| current_builder(lua))
                            .ok_or_else(|| {
                                mlua::Error::runtime(format!(
                                    "{ctx}: K.uniform('{name}') must be used inside K.compile(...)"
                                ))
                            })?;
                        let id = b
                            .lock()
                            .unwrap()
                            .uniform(name, *ty)
                            .map_err(mlua::Error::runtime)?;
                        return Ok((b, id));
                    }
                }
            }
            if let Ok(v2) = ud.borrow::<LuaVec2>() {
                let b = resolve_builder_or_err(lua, hint_builder, ctx)?;
                let id = b
                    .lock()
                    .unwrap()
                    .const_vec2(v2.0)
                    .map_err(mlua::Error::runtime)?;
                return Ok((b, id));
            }
            if let Ok(v3) = ud.borrow::<LuaVec3>() {
                let b = resolve_builder_or_err(lua, hint_builder, ctx)?;
                let id = b
                    .lock()
                    .unwrap()
                    .const_vec3(v3.0)
                    .map_err(mlua::Error::runtime)?;
                return Ok((b, id));
            }
            if let Ok(v4) = ud.borrow::<LuaVec4>() {
                let b = resolve_builder_or_err(lua, hint_builder, ctx)?;
                let id = b
                    .lock()
                    .unwrap()
                    .const_vec4(v4.0)
                    .map_err(mlua::Error::runtime)?;
                return Ok((b, id));
            }
            if let Ok(m3) = ud.borrow::<LuaMat3>() {
                let b = resolve_builder_or_err(lua, hint_builder, ctx)?;
                let id = b
                    .lock()
                    .unwrap()
                    .const_mat3(mat3_flat(&m3.0))
                    .map_err(mlua::Error::runtime)?;
                return Ok((b, id));
            }
            if let Ok(m4) = ud.borrow::<LuaMat4>() {
                let b = resolve_builder_or_err(lua, hint_builder, ctx)?;
                let id = b
                    .lock()
                    .unwrap()
                    .const_mat4(mat4_flat(&m4.0))
                    .map_err(mlua::Error::runtime)?;
                return Ok((b, id));
            }
            Err(mlua::Error::runtime(format!(
                "{ctx}: unsupported userdata in kernel expression"
            )))
        }
        Value::Number(n) => {
            let b = resolve_builder_or_err(lua, hint_builder, ctx)?;
            let id = b
                .lock()
                .unwrap()
                .const_scalar(finite_f32(*n as f32, ctx)?)
                .map_err(mlua::Error::runtime)?;
            Ok((b, id))
        }
        Value::Integer(i) => {
            let b = resolve_builder_or_err(lua, hint_builder, ctx)?;
            let id = b
                .lock()
                .unwrap()
                .const_scalar(*i as f32)
                .map_err(mlua::Error::runtime)?;
            Ok((b, id))
        }
        Value::Boolean(bv) => {
            let b = resolve_builder_or_err(lua, hint_builder, ctx)?;
            let id = b
                .lock()
                .unwrap()
                .const_scalar(if *bv { 1.0 } else { 0.0 })
                .map_err(mlua::Error::runtime)?;
            Ok((b, id))
        }
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: expected KExpr, vector, or number"
        ))),
    }
}

fn resolve_builder_or_err(
    lua: &Lua,
    hint: Option<&Arc<Mutex<KernelBuilder>>>,
    ctx: &str,
) -> LuaResult<Arc<Mutex<KernelBuilder>>> {
    hint.cloned()
        .or_else(|| current_builder(lua))
        .ok_or_else(|| {
            mlua::Error::runtime(format!(
                "{ctx}: kernel expressions can only be built inside K.compile(function(p) ... end)"
            ))
        })
}

fn hint_of(lua: &Lua, v1: &Value, v2: &Value) -> Option<Arc<Mutex<KernelBuilder>>> {
    for v in [v1, v2] {
        if let Value::UserData(ud) = v
            && let Ok(k) = ud.borrow::<LuaKExpr>()
            && let KExprRef::Node { builder, .. } = &k.0
        {
            return Some(builder.clone());
        }
    }
    current_builder(lua)
}

fn coerce_pair(
    lua: &Lua,
    a: &Value,
    b: &Value,
    ctx: &str,
) -> LuaResult<(Arc<Mutex<KernelBuilder>>, usize, usize)> {
    let hint = hint_of(lua, a, b);
    let (builder, lhs) = coerce_expr(lua, hint.as_ref(), a, ctx)?;
    let (_, rhs) = coerce_expr(lua, Some(&builder), b, ctx)?;
    Ok((builder, lhs, rhs))
}

fn node_expr(builder: Arc<Mutex<KernelBuilder>>, id: usize) -> LuaKExpr {
    LuaKExpr(KExprRef::Node { builder, id })
}

impl UserData for LuaKExpr {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("ty", |lua, this, ()| {
            let b = match &this.0 {
                KExprRef::Node { builder, id } => builder.lock().unwrap().ty(*id).label(),
                KExprRef::UnboundUniform { ty, .. } => {
                    let _ = lua;
                    ty.label()
                }
            };
            Ok(b.to_string())
        });
        methods.add_method("dot", |lua, a, b: Value| {
            let (builder, la) = coerce_expr(lua, None, &lua.pack(a.clone())?, "dot")?;
            let (_, rb) = coerce_expr(lua, Some(&builder), &b, "dot")?;
            let id = builder
                .lock()
                .unwrap()
                .dot(la, rb)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        });
        methods.add_method("cross", |lua, a, b: Value| {
            let (builder, la) = coerce_expr(lua, None, &lua.pack(a.clone())?, "cross")?;
            let (_, rb) = coerce_expr(lua, Some(&builder), &b, "cross")?;
            let id = builder
                .lock()
                .unwrap()
                .cross(la, rb)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        });
        methods.add_method("length", |lua, a, ()| {
            let (builder, la) = coerce_expr(lua, None, &lua.pack(a.clone())?, "length")?;
            let id = builder
                .lock()
                .unwrap()
                .length(la)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        });
        methods.add_method("distance", |lua, a, b: Value| {
            let (builder, la) = coerce_expr(lua, None, &lua.pack(a.clone())?, "distance")?;
            let (_, rb) = coerce_expr(lua, Some(&builder), &b, "distance")?;
            let id = builder
                .lock()
                .unwrap()
                .distance(la, rb)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        });
        methods.add_method("normalize", |lua, a, ()| {
            let (builder, la) = coerce_expr(lua, None, &lua.pack(a.clone())?, "normalize")?;
            let id = builder
                .lock()
                .unwrap()
                .normalize(la)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        });
        methods.add_method("luma", |lua, a, ()| {
            let (builder, la) = coerce_expr(lua, None, &lua.pack(a.clone())?, "luma")?;
            let id = builder
                .lock()
                .unwrap()
                .luma(la)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        });
        methods.add_method("reflect", |lua, a, n: Value| {
            let (builder, la) = coerce_expr(lua, None, &lua.pack(a.clone())?, "reflect")?;
            let (_, rn) = coerce_expr(lua, Some(&builder), &n, "reflect")?;
            let id = builder
                .lock()
                .unwrap()
                .reflect(la, rn)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        });

        // Swizzles (.x, .y, .z, .w, .xy, .rgb, .xyz, .xyzw, etc.) + [1..4]
        methods.add_meta_method(MetaMethod::Index, |lua, this, key: Value| {
            let (builder, id) = match &this.0 {
                KExprRef::Node { builder, id } => (builder.clone(), *id),
                KExprRef::UnboundUniform { name, ty } => {
                    let b = current_builder(lua).ok_or_else(|| {
                        mlua::Error::runtime(format!(
                            "uniform '{name}' swizzle requires active K.compile context"
                        ))
                    })?;
                    let id = b
                        .lock()
                        .unwrap()
                        .uniform(name, *ty)
                        .map_err(mlua::Error::runtime)?;
                    (b, id)
                }
            };
            match key {
                Value::String(s) => {
                    let swiz = s.to_str()?;
                    let res = builder
                        .lock()
                        .unwrap()
                        .swizzle(id, &swiz)
                        .map_err(mlua::Error::runtime)?;
                    Ok(Value::UserData(
                        lua.create_userdata(node_expr(builder, res))?,
                    ))
                }
                Value::Integer(i) => {
                    let comp = match i {
                        1 => "x",
                        2 => "y",
                        3 => "z",
                        4 => "w",
                        _ => {
                            return Err(mlua::Error::runtime(format!(
                                "Vector component index {i} out of range 1..4"
                            )));
                        }
                    };
                    let res = builder
                        .lock()
                        .unwrap()
                        .swizzle(id, comp)
                        .map_err(mlua::Error::runtime)?;
                    Ok(Value::UserData(
                        lua.create_userdata(node_expr(builder, res))?,
                    ))
                }
                _ => Ok(Value::Nil),
            }
        });

        macro_rules! meta_bin {
            ($mm:ident, $op:expr, $ctx:expr) => {
                methods.add_meta_function(MetaMethod::$mm, |lua, (a, b): (Value, Value)| {
                    let (builder, la, rb) = coerce_pair(lua, &a, &b, $ctx)?;
                    let id = builder
                        .lock()
                        .unwrap()
                        .binary($op, la, rb, $ctx)
                        .map_err(mlua::Error::runtime)?;
                    Ok(node_expr(builder, id))
                });
            };
        }
        meta_bin!(Add, BinaryOp::Add, "op '+'");
        meta_bin!(Sub, BinaryOp::Sub, "op '-'");
        meta_bin!(Mul, BinaryOp::Mul, "op '*'");
        meta_bin!(Div, BinaryOp::Div, "op '/'");
        meta_bin!(Pow, BinaryOp::Pow, "op '^'");
        meta_bin!(Mod, BinaryOp::Mod, "op '%'");

        methods.add_meta_method(MetaMethod::Unm, |lua, a, ()| {
            let av = lua.pack(a.clone())?;
            let (builder, la) = coerce_expr(lua, None, &av, "op '-'")?;
            let id = builder
                .lock()
                .unwrap()
                .unary(UnaryOp::Neg, la, "op '-'")
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        });
    }
}

impl UserData for LuaKernel {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("instruction_count", |_, this, ()| {
            Ok(this.0.instruction_count())
        });
        methods.add_method("cost", |_, this, ()| Ok(this.0.op_cost_est));
        methods.add_method("uniforms", |lua, this, ()| {
            let t = lua.create_table()?;
            for u in &this.0.uniforms {
                t.set(u.name.as_str(), u.ty.label())?;
            }
            Ok(t)
        });
    }
}

#[derive(Clone)]
struct KernelSurfaceRef {
    builder: Arc<Mutex<KernelBuilder>>,
}

impl UserData for KernelSurfaceRef {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("sample", |lua, this, uv: Value| {
            let (_, uv_id) = coerce_expr(lua, Some(&this.builder), &uv, "p.surface:sample")?;
            let id = this
                .builder
                .lock()
                .unwrap()
                .sample_surface(SurfaceSampleChannel::Rgba, uv_id)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(this.builder.clone(), id))
        });
        methods.add_method("depth", |lua, this, uv: Value| {
            let (_, uv_id) = coerce_expr(lua, Some(&this.builder), &uv, "p.surface:depth")?;
            let id = this
                .builder
                .lock()
                .unwrap()
                .sample_surface(SurfaceSampleChannel::Depth, uv_id)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(this.builder.clone(), id))
        });
        methods.add_method("normal", |lua, this, uv: Value| {
            let (_, uv_id) = coerce_expr(lua, Some(&this.builder), &uv, "p.surface:normal")?;
            let id = this
                .builder
                .lock()
                .unwrap()
                .sample_surface(SurfaceSampleChannel::Normal, uv_id)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(this.builder.clone(), id))
        });
        methods.add_method("emissive", |lua, this, uv: Value| {
            let (_, uv_id) = coerce_expr(lua, Some(&this.builder), &uv, "p.surface:emissive")?;
            let id = this
                .builder
                .lock()
                .unwrap()
                .sample_surface(SurfaceSampleChannel::Emissive, uv_id)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(this.builder.clone(), id))
        });
        methods.add_method("offset", |lua, this, (dx, dy): (Value, Value)| {
            let (_, dx_id) = coerce_expr(lua, Some(&this.builder), &dx, "p.surface:offset.dx")?;
            let (_, dy_id) = coerce_expr(lua, Some(&this.builder), &dy, "p.surface:offset.dy")?;
            let id = this
                .builder
                .lock()
                .unwrap()
                .offset_surface(SurfaceSampleChannel::Rgba, dx_id, dy_id)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(this.builder.clone(), id))
        });
    }
}

#[derive(Clone)]
struct KernelFieldRef {
    builder: Arc<Mutex<KernelBuilder>>,
    name: String,
}

impl UserData for KernelFieldRef {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("sample", |lua, this, pos: Value| {
            let (_, pid) = coerce_expr(lua, Some(&this.builder), &pos, "p.field:sample")?;
            let id = this
                .builder
                .lock()
                .unwrap()
                .sample_field(&this.name, pid)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(this.builder.clone(), id))
        });
        methods.add_method(
            "offset",
            |lua, this, (dx, dy, dz): (Value, Value, Option<Value>)| {
                let (_, xid) = coerce_expr(lua, Some(&this.builder), &dx, "p.field:offset.dx")?;
                let (_, yid) = coerce_expr(lua, Some(&this.builder), &dy, "p.field:offset.dy")?;
                let off_id = if let Some(dzv) = dz {
                    let (_, zid) =
                        coerce_expr(lua, Some(&this.builder), &dzv, "p.field:offset.dz")?;
                    this.builder
                        .lock()
                        .unwrap()
                        .make_vec3(xid, yid, zid)
                        .map_err(mlua::Error::runtime)?
                } else {
                    this.builder
                        .lock()
                        .unwrap()
                        .make_vec2(xid, yid)
                        .map_err(mlua::Error::runtime)?
                };
                let id = this
                    .builder
                    .lock()
                    .unwrap()
                    .offset_field(&this.name, off_id)
                    .map_err(mlua::Error::runtime)?;
                Ok(node_expr(this.builder.clone(), id))
            },
        );
    }
}

pub fn parse_uniforms_and_fields(
    tbl: &Table,
) -> LuaResult<(
    HashMap<String, UniformVal>,
    HashMap<String, crate::lua::render_sim::LuaField>,
)> {
    let mut u_out = HashMap::new();
    let mut f_out = HashMap::new();

    if let Ok(Some(sub)) = tbl.get::<Option<Table>>("fields") {
        for pair in sub.pairs::<String, Value>() {
            let (k, v) = pair?;
            if let Value::UserData(ud) = v
                && let Ok(f) = ud.borrow::<crate::lua::render_sim::LuaField>()
            {
                f_out.insert(k, f.clone());
            }
        }
    }
    if let Ok(Some(sub)) = tbl.get::<Option<Table>>("inputs") {
        for pair in sub.pairs::<String, Value>() {
            let (k, v) = pair?;
            if let Value::UserData(ud) = v
                && let Ok(f) = ud.borrow::<crate::lua::render_sim::LuaField>()
            {
                f_out.insert(k, f.clone());
            }
        }
    }

    for pair in tbl.pairs::<String, Value>() {
        let (k, v) = pair?;
        if matches!(k.as_str(), "source" | "surface" | "fields" | "inputs") {
            continue;
        }
        if let Value::UserData(ref ud) = v
            && let Ok(f) = ud.borrow::<crate::lua::render_sim::LuaField>()
        {
            f_out.insert(k, f.clone());
            continue;
        }
        let uv = match v {
            Value::Number(n) => UniformVal::Scalar(finite_f32(n as f32, &k)?),
            Value::Integer(i) => UniformVal::Scalar(i as f32),
            Value::Boolean(b) => UniformVal::Scalar(if b { 1.0 } else { 0.0 }),
            Value::UserData(ud) => {
                if let Ok(v2) = ud.borrow::<LuaVec2>() {
                    UniformVal::Vec2(v2.0)
                } else if let Ok(v3) = ud.borrow::<LuaVec3>() {
                    UniformVal::Vec3(v3.0)
                } else if let Ok(v4) = ud.borrow::<LuaVec4>() {
                    UniformVal::Vec4(v4.0)
                } else if let Ok(m3) = ud.borrow::<LuaMat3>() {
                    UniformVal::Mat3(mat3_flat(&m3.0))
                } else if let Ok(m4) = ud.borrow::<LuaMat4>() {
                    UniformVal::Mat4(mat4_flat(&m4.0))
                } else {
                    return Err(mlua::Error::runtime(format!(
                        "uniform '{k}': unsupported userdata value"
                    )));
                }
            }
            Value::Table(t) => {
                let len = t.raw_len();
                if len == 2 {
                    UniformVal::Vec2(Vec2::new(t.get(1)?, t.get(2)?))
                } else if len == 3 {
                    UniformVal::Vec3(Vec3::new(t.get(1)?, t.get(2)?, t.get(3)?))
                } else if len == 4 {
                    UniformVal::Vec4(Vec4::new(t.get(1)?, t.get(2)?, t.get(3)?, t.get(4)?))
                } else {
                    return Err(mlua::Error::runtime(format!(
                        "uniform '{k}': table must have 2, 3, or 4 numeric elements"
                    )));
                }
            }
            _ => {
                return Err(mlua::Error::runtime(format!(
                    "uniform '{k}': expected number, vec2/3/4, mat3/4, or Field"
                )));
            }
        };
        u_out.insert(k, uv);
    }
    Ok((u_out, f_out))
}

pub fn parse_uniform_table(tbl: &Table) -> LuaResult<HashMap<String, UniformVal>> {
    Ok(parse_uniforms_and_fields(tbl)?.0)
}

fn build_input_context_table(lua: &Lua, builder: &Arc<Mutex<KernelBuilder>>) -> LuaResult<Table> {
    let p = lua.create_table()?;
    let reg_in = |name: &str, bi: BuiltinInput| -> LuaResult<()> {
        let id = builder
            .lock()
            .unwrap()
            .builtin(bi)
            .map_err(mlua::Error::runtime)?;
        p.set(name, node_expr(builder.clone(), id))
    };
    reg_in("uv", BuiltinInput::Uv)?;
    reg_in("xy", BuiltinInput::Xy)?;
    reg_in("pos", BuiltinInput::Pos)?;
    reg_in("size", BuiltinInput::Size)?;
    reg_in("aspect", BuiltinInput::Aspect)?;
    reg_in("pixel_aspect", BuiltinInput::PixelAspect)?;
    reg_in("cell", BuiltinInput::Cell)?;
    reg_in("normal", BuiltinInput::Normal)?;
    reg_in("depth", BuiltinInput::Depth)?;
    reg_in("emissive", BuiltinInput::Emissive)?;
    reg_in("color", BuiltinInput::Color)?;
    reg_in("value", BuiltinInput::Color)?;
    reg_in("vel", BuiltinInput::Vel)?;
    reg_in("life", BuiltinInput::Life)?;
    reg_in("seed", BuiltinInput::Seed)?;
    reg_in("id", BuiltinInput::Id)?;

    p.set(
        "surface",
        KernelSurfaceRef {
            builder: builder.clone(),
        },
    )?;

    let fb = builder.clone();
    p.set(
        "field",
        lua.create_function(move |_, name: String| {
            fb.lock().unwrap().field_slot(&name);
            Ok(KernelFieldRef {
                builder: fb.clone(),
                name,
            })
        })?,
    )?;

    let ub = builder.clone();
    p.set(
        "uniform",
        lua.create_function(move |_, (name, typ): (String, String)| {
            let vt = ValType::parse_uniform(&typ).map_err(mlua::Error::runtime)?;
            let id = ub
                .lock()
                .unwrap()
                .uniform(&name, vt)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(ub.clone(), id))
        })?,
    )?;

    Ok(p)
}

pub fn register_kernel_api(lua: &Lua, egotop: &Table) -> LuaResult<()> {
    let k_tbl = lua.create_table()?;

    // K.uniform(name, typ)
    k_tbl.set(
        "uniform",
        lua.create_function(|lua_inner, (name, typ): (String, String)| {
            let vt = ValType::parse_uniform(&typ).map_err(mlua::Error::runtime)?;
            if let Some(b) = current_builder(lua_inner) {
                let id = b
                    .lock()
                    .unwrap()
                    .uniform(&name, vt)
                    .map_err(mlua::Error::runtime)?;
                Ok(node_expr(b, id))
            } else {
                Ok(LuaKExpr(KExprRef::UnboundUniform { name, ty: vt }))
            }
        })?,
    )?;

    // Scalar & Vector Constructors
    k_tbl.set(
        "float",
        lua.create_function(|lua_inner, x: Value| {
            let (b, id) = coerce_expr(lua_inner, None, &x, "K.float")?;
            Ok(node_expr(b, id))
        })?,
    )?;
    k_tbl.set(
        "vec2",
        lua.create_function(|lua_inner, (x, y): (Value, Option<Value>)| {
            let b = current_builder(lua_inner).ok_or_else(|| {
                mlua::Error::runtime("K.vec2 must be called inside K.compile(...) trace")
            })?;
            let (_, x_id) = coerce_expr(lua_inner, Some(&b), &x, "K.vec2.x")?;
            let y_id = if let Some(yv) = y {
                coerce_expr(lua_inner, Some(&b), &yv, "K.vec2.y")?.1
            } else {
                x_id
            };
            let id = b
                .lock()
                .unwrap()
                .make_vec2(x_id, y_id)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(b, id))
        })?,
    )?;
    k_tbl.set(
        "vec3",
        lua.create_function(
            |lua_inner, (a, b_opt, c_opt): (Value, Option<Value>, Option<Value>)| {
                let builder = current_builder(lua_inner).ok_or_else(|| {
                    mlua::Error::runtime("K.vec3 must be called inside K.compile(...) trace")
                })?;
                let (_, id0) = coerce_expr(lua_inner, Some(&builder), &a, "K.vec3[1]")?;
                let ty0 = builder.lock().unwrap().ty(id0);
                let out_id = match (ty0, b_opt, c_opt) {
                    (ValType::Vec2, Some(zv), None) => {
                        let (_, zid) = coerce_expr(lua_inner, Some(&builder), &zv, "K.vec3.z")?;
                        let mut g = builder.lock().unwrap();
                        let x = g.swizzle(id0, "x").map_err(mlua::Error::runtime)?;
                        let y = g.swizzle(id0, "y").map_err(mlua::Error::runtime)?;
                        g.make_vec3(x, y, zid).map_err(mlua::Error::runtime)?
                    }
                    (ValType::Scalar, None, None) => builder
                        .lock()
                        .unwrap()
                        .make_vec3(id0, id0, id0)
                        .map_err(mlua::Error::runtime)?,
                    (ValType::Scalar, Some(yv), Some(zv)) => {
                        let (_, yid) = coerce_expr(lua_inner, Some(&builder), &yv, "K.vec3.y")?;
                        let (_, zid) = coerce_expr(lua_inner, Some(&builder), &zv, "K.vec3.z")?;
                        builder
                            .lock()
                            .unwrap()
                            .make_vec3(id0, yid, zid)
                            .map_err(mlua::Error::runtime)?
                    }
                    _ => {
                        return Err(mlua::Error::runtime(
                            "K.vec3: expected (s), (x, y, z), or (vec2, z)",
                        ));
                    }
                };
                Ok(node_expr(builder, out_id))
            },
        )?,
    )?;
    k_tbl.set(
        "vec4",
        lua.create_function(
            |lua_inner, (a, b_opt, c_opt, d_opt): (Value, Option<Value>, Option<Value>, Option<Value>)| {
                let builder = current_builder(lua_inner).ok_or_else(|| {
                    mlua::Error::runtime("K.vec4 must be called inside K.compile(...) trace")
                })?;
                let (_, id0) = coerce_expr(lua_inner, Some(&builder), &a, "K.vec4[1]")?;
                let ty0 = builder.lock().unwrap().ty(id0);
                let out_id = match (ty0, b_opt, c_opt, d_opt) {
                    (ValType::Vec3, Some(wv), None, None) => {
                        let (_, wid) = coerce_expr(lua_inner, Some(&builder), &wv, "K.vec4.w")?;
                        let mut g = builder.lock().unwrap();
                        let x = g.swizzle(id0, "x").map_err(mlua::Error::runtime)?;
                        let y = g.swizzle(id0, "y").map_err(mlua::Error::runtime)?;
                        let z = g.swizzle(id0, "z").map_err(mlua::Error::runtime)?;
                        g.make_vec4(x, y, z, wid).map_err(mlua::Error::runtime)?
                    }
                    (ValType::Vec2, Some(bv), None, None) => {
                        let (_, id1) = coerce_expr(lua_inner, Some(&builder), &bv, "K.vec4[2]")?;
                        let mut g = builder.lock().unwrap();
                        if g.ty(id1) != ValType::Vec2 {
                            return Err(mlua::Error::runtime("K.vec4(vec2, vec2) expected Vec2"));
                        }
                        let x = g.swizzle(id0, "x").map_err(mlua::Error::runtime)?;
                        let y = g.swizzle(id0, "y").map_err(mlua::Error::runtime)?;
                        let z = g.swizzle(id1, "x").map_err(mlua::Error::runtime)?;
                        let w = g.swizzle(id1, "y").map_err(mlua::Error::runtime)?;
                        g.make_vec4(x, y, z, w).map_err(mlua::Error::runtime)?
                    }
                    (ValType::Vec2, Some(zv), Some(wv), None) => {
                        let (_, zid) = coerce_expr(lua_inner, Some(&builder), &zv, "K.vec4.z")?;
                        let (_, wid) = coerce_expr(lua_inner, Some(&builder), &wv, "K.vec4.w")?;
                        let mut g = builder.lock().unwrap();
                        let x = g.swizzle(id0, "x").map_err(mlua::Error::runtime)?;
                        let y = g.swizzle(id0, "y").map_err(mlua::Error::runtime)?;
                        g.make_vec4(x, y, zid, wid).map_err(mlua::Error::runtime)?
                    }
                    (ValType::Scalar, None, None, None) => builder
                        .lock()
                        .unwrap()
                        .make_vec4(id0, id0, id0, id0)
                        .map_err(mlua::Error::runtime)?,
                    (ValType::Scalar, Some(yv), Some(zv), Some(wv)) => {
                        let (_, yid) = coerce_expr(lua_inner, Some(&builder), &yv, "K.vec4.y")?;
                        let (_, zid) = coerce_expr(lua_inner, Some(&builder), &zv, "K.vec4.z")?;
                        let (_, wid) = coerce_expr(lua_inner, Some(&builder), &wv, "K.vec4.w")?;
                        builder
                            .lock()
                            .unwrap()
                            .make_vec4(id0, yid, zid, wid)
                            .map_err(mlua::Error::runtime)?
                    }
                    _ => {
                        return Err(mlua::Error::runtime(
                            "K.vec4: expected (s), (x,y,z,w), (vec3,w), (vec2,z,w), or (vec2,vec2)",
                        ));
                    }
                };
                Ok(node_expr(builder, out_id))
            },
        )?,
    )?;

    // Unary ops
    macro_rules! reg_unary {
        ($name:expr, $op:expr) => {
            k_tbl.set(
                $name,
                lua.create_function(|lua_inner, x: Value| {
                    let (b, id) = coerce_expr(lua_inner, None, &x, $name)?;
                    let out = b
                        .lock()
                        .unwrap()
                        .unary($op, id, $name)
                        .map_err(mlua::Error::runtime)?;
                    Ok(node_expr(b, out))
                })?,
            )?;
        };
    }
    reg_unary!("sin", UnaryOp::Sin);
    reg_unary!("cos", UnaryOp::Cos);
    reg_unary!("tan", UnaryOp::Tan);
    reg_unary!("asin", UnaryOp::Asin);
    reg_unary!("acos", UnaryOp::Acos);
    reg_unary!("atan", UnaryOp::Atan);
    reg_unary!("exp", UnaryOp::Exp);
    reg_unary!("log", UnaryOp::Log);
    reg_unary!("sqrt", UnaryOp::Sqrt);
    reg_unary!("abs", UnaryOp::Abs);
    reg_unary!("floor", UnaryOp::Floor);
    reg_unary!("ceil", UnaryOp::Ceil);
    reg_unary!("fract", UnaryOp::Fract);
    reg_unary!("sign", UnaryOp::Sign);
    reg_unary!("saturate", UnaryOp::Saturate);
    reg_unary!("srgb_to_linear", UnaryOp::SrgbToLinear);
    reg_unary!("linear_to_srgb", UnaryOp::LinearToSrgb);
    reg_unary!("oklab_to_linear", UnaryOp::OklabToLinear);
    reg_unary!("linear_to_oklab", UnaryOp::LinearToOklab);
    reg_unary!("not_", UnaryOp::Not);

    // Binary ops
    macro_rules! reg_binary {
        ($name:expr, $op:expr) => {
            k_tbl.set(
                $name,
                lua.create_function(|lua_inner, (a, b): (Value, Value)| {
                    let (builder, la, rb) = coerce_pair(lua_inner, &a, &b, $name)?;
                    let id = builder
                        .lock()
                        .unwrap()
                        .binary($op, la, rb, $name)
                        .map_err(mlua::Error::runtime)?;
                    Ok(node_expr(builder, id))
                })?,
            )?;
        };
    }
    reg_binary!("pow", BinaryOp::Pow);
    reg_binary!("mod", BinaryOp::Mod);
    reg_binary!("min", BinaryOp::Min);
    reg_binary!("max", BinaryOp::Max);
    reg_binary!("atan2", BinaryOp::Atan2);
    reg_binary!("step", BinaryOp::Step);
    reg_binary!("lt", BinaryOp::Lt);
    reg_binary!("le", BinaryOp::Le);
    reg_binary!("gt", BinaryOp::Gt);
    reg_binary!("ge", BinaryOp::Ge);
    reg_binary!("eq", BinaryOp::Eq);
    reg_binary!("and_", BinaryOp::And);
    reg_binary!("or_", BinaryOp::Or);

    // Ternary & vector helpers
    let mix_fn = lua.create_function(|lua_inner, (a, b, t): (Value, Value, Value)| {
        let hint = hint_of(lua_inner, &a, &b);
        let (builder, ia) = coerce_expr(lua_inner, hint.as_ref(), &a, "mix")?;
        let (_, ib) = coerce_expr(lua_inner, Some(&builder), &b, "mix")?;
        let (_, it) = coerce_expr(lua_inner, Some(&builder), &t, "mix")?;
        let id = builder
            .lock()
            .unwrap()
            .mix(ia, ib, it)
            .map_err(mlua::Error::runtime)?;
        Ok(node_expr(builder, id))
    })?;
    k_tbl.set("mix", mix_fn.clone())?;
    k_tbl.set("lerp", mix_fn)?;

    k_tbl.set(
        "clamp",
        lua.create_function(|lua_inner, (x, lo, hi): (Value, Value, Value)| {
            let (builder, ix) = coerce_expr(lua_inner, None, &x, "clamp")?;
            let (_, ilo) = coerce_expr(lua_inner, Some(&builder), &lo, "clamp")?;
            let (_, ihi) = coerce_expr(lua_inner, Some(&builder), &hi, "clamp")?;
            let id = builder
                .lock()
                .unwrap()
                .clamp(ix, ilo, ihi)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "smoothstep",
        lua.create_function(|lua_inner, (e0, e1, x): (Value, Value, Value)| {
            let (builder, ix) = coerce_expr(lua_inner, None, &x, "smoothstep")?;
            let (_, ie0) = coerce_expr(lua_inner, Some(&builder), &e0, "smoothstep")?;
            let (_, ie1) = coerce_expr(lua_inner, Some(&builder), &e1, "smoothstep")?;
            let id = builder
                .lock()
                .unwrap()
                .smoothstep(ie0, ie1, ix)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "select",
        lua.create_function(|lua_inner, (cond, a, b): (Value, Value, Value)| {
            let hint = hint_of(lua_inner, &a, &b).or_else(|| hint_of(lua_inner, &cond, &cond));
            let (builder, ic) = coerce_expr(lua_inner, hint.as_ref(), &cond, "select")?;
            let (_, ia) = coerce_expr(lua_inner, Some(&builder), &a, "select")?;
            let (_, ib) = coerce_expr(lua_inner, Some(&builder), &b, "select")?;
            let id = builder
                .lock()
                .unwrap()
                .select(ic, ia, ib)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;

    k_tbl.set(
        "dot",
        lua.create_function(|lua_inner, (a, b): (Value, Value)| {
            let (builder, la, rb) = coerce_pair(lua_inner, &a, &b, "dot")?;
            let id = builder
                .lock()
                .unwrap()
                .dot(la, rb)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "cross",
        lua.create_function(|lua_inner, (a, b): (Value, Value)| {
            let (builder, la, rb) = coerce_pair(lua_inner, &a, &b, "cross")?;
            let id = builder
                .lock()
                .unwrap()
                .cross(la, rb)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "length",
        lua.create_function(|lua_inner, a: Value| {
            let (builder, la) = coerce_expr(lua_inner, None, &a, "length")?;
            let id = builder
                .lock()
                .unwrap()
                .length(la)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "distance",
        lua.create_function(|lua_inner, (a, b): (Value, Value)| {
            let (builder, la, rb) = coerce_pair(lua_inner, &a, &b, "distance")?;
            let id = builder
                .lock()
                .unwrap()
                .distance(la, rb)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "normalize",
        lua.create_function(|lua_inner, a: Value| {
            let (builder, la) = coerce_expr(lua_inner, None, &a, "normalize")?;
            let id = builder
                .lock()
                .unwrap()
                .normalize(la)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "luma",
        lua.create_function(|lua_inner, a: Value| {
            let (builder, la) = coerce_expr(lua_inner, None, &a, "luma")?;
            let id = builder
                .lock()
                .unwrap()
                .luma(la)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "reflect",
        lua.create_function(|lua_inner, (i, n): (Value, Value)| {
            let (builder, li, rn) = coerce_pair(lua_inner, &i, &n, "reflect")?;
            let id = builder
                .lock()
                .unwrap()
                .reflect(li, rn)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;

    // Noise primitives inside kernels
    k_tbl.set(
        "hash",
        lua.create_function(|lua_inner, p: Value| {
            let (builder, ip) = coerce_expr(lua_inner, None, &p, "hash")?;
            let id = builder
                .lock()
                .unwrap()
                .hash(ip)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "value_noise",
        lua.create_function(|lua_inner, (p, seed): (Value, Option<Value>)| {
            let (builder, ip) = coerce_expr(lua_inner, None, &p, "value_noise")?;
            let seed_v = seed.unwrap_or(Value::Integer(0));
            let (_, is) = coerce_expr(lua_inner, Some(&builder), &seed_v, "value_noise.seed")?;
            let id = builder
                .lock()
                .unwrap()
                .noise_value(ip, is)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    let gnoise_fn = lua.create_function(|lua_inner, (p, seed): (Value, Option<Value>)| {
        let (builder, ip) = coerce_expr(lua_inner, None, &p, "gradient_noise")?;
        let seed_v = seed.unwrap_or(Value::Integer(0));
        let (_, is) = coerce_expr(lua_inner, Some(&builder), &seed_v, "gradient_noise.seed")?;
        let id = builder
            .lock()
            .unwrap()
            .noise_gradient(ip, is)
            .map_err(mlua::Error::runtime)?;
        Ok(node_expr(builder, id))
    })?;
    k_tbl.set("gradient_noise", gnoise_fn.clone())?;
    k_tbl.set("noise", gnoise_fn)?;
    k_tbl.set(
        "simplex",
        lua.create_function(|lua_inner, (p, seed): (Value, Option<Value>)| {
            let (builder, ip) = coerce_expr(lua_inner, None, &p, "simplex")?;
            let seed_v = seed.unwrap_or(Value::Integer(0));
            let (_, is) = coerce_expr(lua_inner, Some(&builder), &seed_v, "simplex.seed")?;
            let id = builder
                .lock()
                .unwrap()
                .noise_simplex(ip, is)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, id))
        })?,
    )?;
    k_tbl.set(
        "fbm",
        lua.create_function(
            |lua_inner,
             (p, oct, lac, gain, seed): (
                Value,
                Option<Value>,
                Option<Value>,
                Option<Value>,
                Option<Value>,
            )| {
                let (builder, ip) = coerce_expr(lua_inner, None, &p, "fbm")?;
                let (_, io) = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &oct.unwrap_or(Value::Integer(4)),
                    "fbm.octaves",
                )?;
                let (_, il) = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &lac.unwrap_or(Value::Number(2.0)),
                    "fbm.lacunarity",
                )?;
                let (_, ig) = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &gain.unwrap_or(Value::Number(0.5)),
                    "fbm.gain",
                )?;
                let (_, is) = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &seed.unwrap_or(Value::Integer(0)),
                    "fbm.seed",
                )?;
                let id = builder
                    .lock()
                    .unwrap()
                    .noise_fbm(ip, io, il, ig, is)
                    .map_err(mlua::Error::runtime)?;
                Ok(node_expr(builder, id))
            },
        )?,
    )?;
    k_tbl.set(
        "curl2",
        lua.create_function(
            |lua_inner, (p, eps, seed): (Value, Option<Value>, Option<Value>)| {
                let (builder, ip) = coerce_expr(lua_inner, None, &p, "curl2")?;
                let (_, ie) = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &eps.unwrap_or(Value::Number(0.01)),
                    "curl2.eps",
                )?;
                let (_, is) = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &seed.unwrap_or(Value::Integer(0)),
                    "curl2.seed",
                )?;
                let id = builder
                    .lock()
                    .unwrap()
                    .noise_curl2(ip, ie, is)
                    .map_err(mlua::Error::runtime)?;
                Ok(node_expr(builder, id))
            },
        )?,
    )?;
    k_tbl.set(
        "curl3",
        lua.create_function(
            |lua_inner, (p, eps, seed): (Value, Option<Value>, Option<Value>)| {
                let (builder, ip) = coerce_expr(lua_inner, None, &p, "curl3")?;
                let (_, ie) = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &eps.unwrap_or(Value::Number(0.01)),
                    "curl3.eps",
                )?;
                let (_, is) = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &seed.unwrap_or(Value::Integer(0)),
                    "curl3.seed",
                )?;
                let id = builder
                    .lock()
                    .unwrap()
                    .noise_curl3(ip, ie, is)
                    .map_err(mlua::Error::runtime)?;
                Ok(node_expr(builder, id))
            },
        )?,
    )?;

    // Bounded compile-time loop(n, init, function(acc, i) ... end) (aliased as fold / ["repeat"])
    let loop_fn = lua.create_function(
        |lua_inner, (count, init, step_fn): (i64, Value, Function)| {
            let (builder, init_id) = coerce_expr(lua_inner, None, &init, "K.loop")?;
            let (loop_id, acc_id, iter_id, start_idx) = builder
                .lock()
                .unwrap()
                .begin_repeat(count, init_id)
                .map_err(mlua::Error::runtime)?;
            let acc_expr = node_expr(builder.clone(), acc_id);
            let iter_expr = node_expr(builder.clone(), iter_id);
            let next_val: Value = step_fn.call((acc_expr, iter_expr))?;
            let (_, next_id) = coerce_expr(lua_inner, Some(&builder), &next_val, "K.loop.step")?;
            let out_id = builder
                .lock()
                .unwrap()
                .end_repeat(loop_id, count as usize, init_id, next_id, start_idx)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder, out_id))
        },
    )?;
    k_tbl.set("loop", loop_fn.clone())?;
    k_tbl.set("fold", loop_fn.clone())?;
    k_tbl.set("repeat", loop_fn)?;

    // SDF 2D & 3D libraries composed cleanly from traced DAG primitives
    register_sdf_tables(lua, &k_tbl)?;

    let parse_vec3_opt = |t: &Table, key: &str, default: Vec3| -> LuaResult<Vec3> {
        let val: Value = t.get(key)?;
        match val {
            Value::Nil => Ok(default),
            Value::UserData(ud) => Ok(ud.borrow::<LuaVec3>()?.0),
            Value::Table(vt) => {
                let x = vt
                    .get::<Option<f32>>("x")?
                    .or_else(|| vt.get::<Option<f32>>("r").ok().flatten())
                    .or_else(|| vt.get::<Option<f32>>(1).ok().flatten())
                    .unwrap_or(default.x);
                let y = vt
                    .get::<Option<f32>>("y")?
                    .or_else(|| vt.get::<Option<f32>>("g").ok().flatten())
                    .or_else(|| vt.get::<Option<f32>>(2).ok().flatten())
                    .unwrap_or(default.y);
                let z = vt
                    .get::<Option<f32>>("z")?
                    .or_else(|| vt.get::<Option<f32>>("b").ok().flatten())
                    .or_else(|| vt.get::<Option<f32>>(3).ok().flatten())
                    .unwrap_or(default.z);
                Ok(Vec3::new(
                    finite_f32(x, key)?,
                    finite_f32(y, key)?,
                    finite_f32(z, key)?,
                ))
            }
            other => Err(mlua::Error::runtime(format!(
                "{key}: expected Vec3 or table, got {}",
                other.type_name()
            ))),
        }
    };

    // K.raymarch({ ro, rd, sdf, steps?, max_dist?, eps?, light_dir?, k_shadow?, ... })
    k_tbl.set(
        "raymarch",
        lua.create_function(|lua_inner, opts: Table| {
            let b = current_builder(lua_inner).ok_or_else(|| {
                mlua::Error::runtime("K.raymarch must be called inside K.compile(...)")
            })?;
            let ro_val: Value = opts.get("ro")?;
            let rd_val: Value = opts.get("rd")?;
            let (_, ro_id) = coerce_expr(lua_inner, Some(&b), &ro_val, "K.raymarch.ro")?;
            let (_, rd_id) = coerce_expr(lua_inner, Some(&b), &rd_val, "K.raymarch.rd")?;
            let ld_id = match opts.get::<Option<Value>>("light_dir")? {
                Some(v) if !matches!(v, Value::Nil) => {
                    coerce_expr(lua_inner, Some(&b), &v, "K.raymarch.light_dir")?.1
                }
                _ => b
                    .lock()
                    .unwrap()
                    .const_vec3(Vec3::new(0.4, 0.8, 0.5).normalize())
                    .map_err(mlua::Error::runtime)?,
            };
            let steps = opts.get::<Option<u32>>("steps")?.unwrap_or(48);
            let max_dist = finite_f32(
                opts.get::<Option<f32>>("max_dist")?.unwrap_or(24.0),
                "K.raymarch.max_dist",
            )?;
            let eps = finite_f32(
                opts.get::<Option<f32>>("eps")?.unwrap_or(0.002),
                "K.raymarch.eps",
            )?;
            let k_shadow = finite_f32(
                opts.get::<Option<f32>>("k_shadow")?.unwrap_or(10.0),
                "K.raymarch.k_shadow",
            )?;
            let compute_normal = opts.get::<Option<bool>>("compute_normal")?.unwrap_or(true);
            let compute_shadow = opts.get::<Option<bool>>("compute_shadow")?.unwrap_or(true);
            let compute_ao = opts.get::<Option<bool>>("compute_ao")?.unwrap_or(true);

            let sdf_arc: Arc<CompiledKernel> = match opts.get::<Value>("sdf")? {
                Value::Function(sdf_fn) => {
                    let sub_raw = b
                        .lock()
                        .unwrap()
                        .fork_for_subkernel()
                        .map_err(mlua::Error::runtime)?;
                    let sub_b = Arc::new(Mutex::new(sub_raw));
                    let sub_p = build_input_context_table(lua_inner, &sub_b)?;
                    let pos_id = sub_b
                        .lock()
                        .unwrap()
                        .builtin(BuiltinInput::Pos)
                        .map_err(mlua::Error::runtime)?;
                    let pos_expr = node_expr(sub_b.clone(), pos_id);
                    push_active_builder(lua_inner, sub_b.clone());
                    let call_res = sdf_fn.call::<Value>((pos_expr, sub_p));
                    pop_active_builder(lua_inner);
                    let dist_val = call_res?;
                    let (_, dist_id) =
                        coerce_expr(lua_inner, Some(&sub_b), &dist_val, "K.raymarch.sdf")?;
                    let compiled = sub_b
                        .lock()
                        .unwrap()
                        .compile(dist_id, None, None, None, None, None)
                        .map_err(mlua::Error::runtime)?;
                    Arc::new(compiled)
                }
                Value::UserData(ud) => Arc::clone(&ud.borrow::<LuaKernel>()?.0),
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "K.raymarch: 'sdf' must be a function(pos, p) or compiled Kernel, got {}",
                        other.type_name()
                    )));
                }
            };

            let mut g = b.lock().unwrap();
            let rm_id = g
                .raymarch(
                    ro_id,
                    rd_id,
                    ld_id,
                    steps,
                    max_dist,
                    eps,
                    k_shadow,
                    compute_normal,
                    compute_shadow,
                    compute_ao,
                    sdf_arc,
                )
                .map_err(mlua::Error::runtime)?;
            let dist_id = g.swizzle(rm_id, "x").map_err(mlua::Error::runtime)?;
            let hit_id = g.swizzle(rm_id, "y").map_err(mlua::Error::runtime)?;
            let ao_id = g.swizzle(rm_id, "z").map_err(mlua::Error::runtime)?;
            let shadow_id = g.swizzle(rm_id, "w").map_err(mlua::Error::runtime)?;
            let pos_id = g
                .raymarch_vec3(rm_id, false)
                .map_err(mlua::Error::runtime)?;
            let norm_id = g.raymarch_vec3(rm_id, true).map_err(mlua::Error::runtime)?;
            drop(g);

            let res = lua_inner.create_table()?;
            res.set("dist", node_expr(b.clone(), dist_id))?;
            res.set("hit", node_expr(b.clone(), hit_id))?;
            res.set("ao", node_expr(b.clone(), ao_id))?;
            res.set("shadow", node_expr(b.clone(), shadow_id))?;
            res.set("pos", node_expr(b.clone(), pos_id))?;
            res.set("normal", node_expr(b.clone(), norm_id))?;
            Ok(res)
        })?,
    )?;

    // K.volume_march({ ro, rd, field, steps?, light_steps?, absorption?, scatter?, phase_g?, ... })
    k_tbl.set(
        "volume_march",
        lua.create_function(move |lua_inner, opts: Table| {
            let b = current_builder(lua_inner).ok_or_else(|| {
                mlua::Error::runtime("K.volume_march must be called inside K.compile(...)")
            })?;
            let ro_val: Value = opts.get("ro")?;
            let rd_val: Value = opts.get("rd")?;
            let (_, ro_id) = coerce_expr(lua_inner, Some(&b), &ro_val, "K.volume_march.ro")?;
            let (_, rd_id) = coerce_expr(lua_inner, Some(&b), &rd_val, "K.volume_march.rd")?;
            let ld_id = match opts.get::<Option<Value>>("light_dir")? {
                Some(v) if !matches!(v, Value::Nil) => {
                    coerce_expr(lua_inner, Some(&b), &v, "K.volume_march.light_dir")?.1
                }
                _ => b
                    .lock()
                    .unwrap()
                    .const_vec3(Vec3::new(0.4, 0.8, 0.4).normalize())
                    .map_err(mlua::Error::runtime)?,
            };
            let field_name = match opts.get::<Value>("field")? {
                Value::String(s) => s.to_str()?.to_string(),
                Value::UserData(ud) => ud.borrow::<KernelFieldRef>()?.name.clone(),
                other => {
                    return Err(mlua::Error::runtime(format!(
                        "K.volume_march: expected string or p.field(...) for 'field', got {}",
                        other.type_name()
                    )));
                }
            };
            let def = VolumeMarchParams::default();
            let params = VolumeMarchParams {
                steps: opts.get::<Option<u32>>("steps")?.unwrap_or(def.steps),
                light_steps: opts
                    .get::<Option<u32>>("light_steps")?
                    .unwrap_or(def.light_steps),
                max_dist: finite_f32(
                    opts.get::<Option<f32>>("max_dist")?.unwrap_or(def.max_dist),
                    "K.volume_march.max_dist",
                )?,
                absorption: finite_f32(
                    opts.get::<Option<f32>>("absorption")?
                        .unwrap_or(def.absorption),
                    "K.volume_march.absorption",
                )?,
                scatter: finite_f32(
                    opts.get::<Option<f32>>("scatter")?.unwrap_or(def.scatter),
                    "K.volume_march.scatter",
                )?,
                phase_g: finite_f32(
                    opts.get::<Option<f32>>("phase_g")?.unwrap_or(def.phase_g),
                    "K.volume_march.phase_g",
                )?,
                density_scale: finite_f32(
                    opts.get::<Option<f32>>("density_scale")?
                        .unwrap_or(def.density_scale),
                    "K.volume_march.density_scale",
                )?,
                light_dir: def.light_dir,
                light_color: parse_vec3_opt(&opts, "light_color", def.light_color)?,
                ambient_color: parse_vec3_opt(&opts, "ambient_color", def.ambient_color)?,
                bounds_min: parse_vec3_opt(&opts, "bounds_min", def.bounds_min)?,
                bounds_max: parse_vec3_opt(&opts, "bounds_max", def.bounds_max)?,
            };
            let id = b
                .lock()
                .unwrap()
                .volume_march(ro_id, rd_id, ld_id, &field_name, params)
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(b, id))
        })?,
    )?;

    // K.compile(function(p) ... end, opts?)
    k_tbl.set(
        "compile",
        lua.create_function(|lua_inner, build_fn: Function| {
            let builder = Arc::new(Mutex::new(KernelBuilder::default()));
            let p_tbl = build_input_context_table(lua_inner, &builder)?;
            push_active_builder(lua_inner, builder.clone());
            let res: LuaResult<mlua::MultiValue> = build_fn.call(p_tbl);
            pop_active_builder(lua_inner);
            let vals: Vec<Value> = res?.into_iter().collect();
            if vals.is_empty() {
                return Err(mlua::Error::runtime(
                    "K.compile: shader function must return color or output table",
                ));
            }
            let (c_id, d_id, n_id, e_id, i_id, c0_id) = if vals.len() == 1
                && let Value::Table(out_t) = &vals[0]
            {
                let c = coerce_expr(
                    lua_inner,
                    Some(&builder),
                    &out_t.get::<Value>("color")?,
                    "kernel.color",
                )?
                .1;
                let opt_ch = |name: &str| -> LuaResult<Option<usize>> {
                    let v = out_t.get::<Value>(name)?;
                    if matches!(v, Value::Nil) {
                        Ok(None)
                    } else {
                        Ok(Some(coerce_expr(lua_inner, Some(&builder), &v, name)?.1))
                    }
                };
                (
                    c,
                    opt_ch("depth")?,
                    opt_ch("normal")?,
                    opt_ch("emissive")?,
                    opt_ch("id")?,
                    opt_ch("custom0")?,
                )
            } else {
                let c = coerce_expr(lua_inner, Some(&builder), &vals[0], "kernel.color")?.1;
                let d = vals
                    .get(1)
                    .filter(|v| !matches!(v, Value::Nil))
                    .map(|v| coerce_expr(lua_inner, Some(&builder), v, "kernel.depth").map(|x| x.1))
                    .transpose()?;
                let n = vals
                    .get(2)
                    .filter(|v| !matches!(v, Value::Nil))
                    .map(|v| {
                        coerce_expr(lua_inner, Some(&builder), v, "kernel.normal").map(|x| x.1)
                    })
                    .transpose()?;
                let e = vals
                    .get(3)
                    .filter(|v| !matches!(v, Value::Nil))
                    .map(|v| {
                        coerce_expr(lua_inner, Some(&builder), v, "kernel.emissive").map(|x| x.1)
                    })
                    .transpose()?;
                (c, d, n, e, None, None)
            };

            let compiled = builder
                .lock()
                .unwrap()
                .compile(c_id, d_id, n_id, e_id, i_id, c0_id)
                .map_err(mlua::Error::runtime)?;
            Ok(LuaKernel(Arc::new(compiled)))
        })?,
    )?;

    egotop.set("kernel", k_tbl.clone())?;
    egotop.set("K", k_tbl)?;
    Ok(())
}

fn register_sdf_tables(lua: &Lua, k_tbl: &Table) -> LuaResult<()> {
    let sdf2 = lua.create_table()?;
    let sdf3 = lua.create_table()?;

    sdf2.set(
        "circle",
        lua.create_function(|lua_inner, (p, r): (Value, Value)| {
            let (b, ip, ir) = coerce_pair(lua_inner, &p, &r, "sdf2.circle")?;
            let mut g = b.lock().unwrap();
            let len = g.length(ip).map_err(mlua::Error::runtime)?;
            let out = g
                .binary(BinaryOp::Sub, len, ir, "sdf2.circle")
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(b.clone(), out))
        })?,
    )?;

    let box2_fn = lua.create_function(|lua_inner, (p, half): (Value, Value)| {
        let (b, ip, ih) = coerce_pair(lua_inner, &p, &half, "sdf2.box")?;
        let mut g = b.lock().unwrap();
        let ap = g
            .unary(UnaryOp::Abs, ip, "sdf2.box")
            .map_err(mlua::Error::runtime)?;
        let q = g
            .binary(BinaryOp::Sub, ap, ih, "sdf2.box")
            .map_err(mlua::Error::runtime)?;
        let z = g.const_scalar(0.0).map_err(mlua::Error::runtime)?;
        let qpos = g
            .binary(BinaryOp::Max, q, z, "sdf2.box")
            .map_err(mlua::Error::runtime)?;
        let outside = g.length(qpos).map_err(mlua::Error::runtime)?;
        let qx = g.swizzle(q, "x").map_err(mlua::Error::runtime)?;
        let qy = g.swizzle(q, "y").map_err(mlua::Error::runtime)?;
        let qmax = g
            .binary(BinaryOp::Max, qx, qy, "sdf2.box")
            .map_err(mlua::Error::runtime)?;
        let inside = g
            .binary(BinaryOp::Min, qmax, z, "sdf2.box")
            .map_err(mlua::Error::runtime)?;
        let out = g
            .binary(BinaryOp::Add, outside, inside, "sdf2.box")
            .map_err(mlua::Error::runtime)?;
        Ok(node_expr(b.clone(), out))
    })?;
    sdf2.set("box", box2_fn.clone())?;
    sdf2.set("rect", box2_fn)?;

    sdf2.set(
        "rounded_box",
        lua.create_function(|lua_inner, (p, half, r): (Value, Value, Value)| {
            let (b, ip, ih) = coerce_pair(lua_inner, &p, &half, "sdf2.rounded_box")?;
            let (_, ir) = coerce_expr(lua_inner, Some(&b), &r, "sdf2.rounded_box")?;
            let mut g = b.lock().unwrap();
            let shr = g
                .binary(BinaryOp::Sub, ih, ir, "sdf2.rounded_box")
                .map_err(mlua::Error::runtime)?;
            let ap = g
                .unary(UnaryOp::Abs, ip, "sdf2.rounded_box")
                .map_err(mlua::Error::runtime)?;
            let q = g
                .binary(BinaryOp::Sub, ap, shr, "sdf2.rounded_box")
                .map_err(mlua::Error::runtime)?;
            let z = g.const_scalar(0.0).map_err(mlua::Error::runtime)?;
            let qpos = g
                .binary(BinaryOp::Max, q, z, "sdf2.rounded_box")
                .map_err(mlua::Error::runtime)?;
            let outside = g.length(qpos).map_err(mlua::Error::runtime)?;
            let qx = g.swizzle(q, "x").map_err(mlua::Error::runtime)?;
            let qy = g.swizzle(q, "y").map_err(mlua::Error::runtime)?;
            let qmax = g
                .binary(BinaryOp::Max, qx, qy, "sdf2.rounded_box")
                .map_err(mlua::Error::runtime)?;
            let inside = g
                .binary(BinaryOp::Min, qmax, z, "sdf2.rounded_box")
                .map_err(mlua::Error::runtime)?;
            let bd = g
                .binary(BinaryOp::Add, outside, inside, "sdf2.rounded_box")
                .map_err(mlua::Error::runtime)?;
            let out = g
                .binary(BinaryOp::Sub, bd, ir, "sdf2.rounded_box")
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(b.clone(), out))
        })?,
    )?;

    sdf2.set(
        "segment",
        lua.create_function(|lua_inner, (p, a, b_val): (Value, Value, Value)| {
            let (builder, ip, ia) = coerce_pair(lua_inner, &p, &a, "sdf2.segment")?;
            let (_, ib) = coerce_expr(lua_inner, Some(&builder), &b_val, "sdf2.segment")?;
            let mut g = builder.lock().unwrap();
            let pa = g
                .binary(BinaryOp::Sub, ip, ia, "sdf2.segment")
                .map_err(mlua::Error::runtime)?;
            let ba = g
                .binary(BinaryOp::Sub, ib, ia, "sdf2.segment")
                .map_err(mlua::Error::runtime)?;
            let pba = g.dot(pa, ba).map_err(mlua::Error::runtime)?;
            let baba = g.dot(ba, ba).map_err(mlua::Error::runtime)?;
            let eps = g.const_scalar(1e-7).map_err(mlua::Error::runtime)?;
            let denom = g
                .binary(BinaryOp::Max, baba, eps, "sdf2.segment")
                .map_err(mlua::Error::runtime)?;
            let ratio = g
                .binary(BinaryOp::Div, pba, denom, "sdf2.segment")
                .map_err(mlua::Error::runtime)?;
            let z = g.const_scalar(0.0).map_err(mlua::Error::runtime)?;
            let one = g.const_scalar(1.0).map_err(mlua::Error::runtime)?;
            let h = g.clamp(ratio, z, one).map_err(mlua::Error::runtime)?;
            let proj = g
                .binary(BinaryOp::Mul, ba, h, "sdf2.segment")
                .map_err(mlua::Error::runtime)?;
            let diff = g
                .binary(BinaryOp::Sub, pa, proj, "sdf2.segment")
                .map_err(mlua::Error::runtime)?;
            let out = g.length(diff).map_err(mlua::Error::runtime)?;
            Ok(node_expr(builder.clone(), out))
        })?,
    )?;

    sdf2.set(
        "capsule",
        lua.create_function(
            |lua_inner, (p, a, b_val, r): (Value, Value, Value, Value)| {
                let (builder, ip, ia) = coerce_pair(lua_inner, &p, &a, "sdf2.capsule")?;
                let (_, ib) = coerce_expr(lua_inner, Some(&builder), &b_val, "sdf2.capsule")?;
                let (_, ir) = coerce_expr(lua_inner, Some(&builder), &r, "sdf2.capsule")?;
                let mut g = builder.lock().unwrap();
                let pa = g
                    .binary(BinaryOp::Sub, ip, ia, "sdf2.capsule")
                    .map_err(mlua::Error::runtime)?;
                let ba = g
                    .binary(BinaryOp::Sub, ib, ia, "sdf2.capsule")
                    .map_err(mlua::Error::runtime)?;
                let pba = g.dot(pa, ba).map_err(mlua::Error::runtime)?;
                let baba = g.dot(ba, ba).map_err(mlua::Error::runtime)?;
                let eps = g.const_scalar(1e-7).map_err(mlua::Error::runtime)?;
                let denom = g
                    .binary(BinaryOp::Max, baba, eps, "sdf2.capsule")
                    .map_err(mlua::Error::runtime)?;
                let ratio = g
                    .binary(BinaryOp::Div, pba, denom, "sdf2.capsule")
                    .map_err(mlua::Error::runtime)?;
                let z = g.const_scalar(0.0).map_err(mlua::Error::runtime)?;
                let one = g.const_scalar(1.0).map_err(mlua::Error::runtime)?;
                let h = g.clamp(ratio, z, one).map_err(mlua::Error::runtime)?;
                let proj = g
                    .binary(BinaryOp::Mul, ba, h, "sdf2.capsule")
                    .map_err(mlua::Error::runtime)?;
                let diff = g
                    .binary(BinaryOp::Sub, pa, proj, "sdf2.capsule")
                    .map_err(mlua::Error::runtime)?;
                let seg = g.length(diff).map_err(mlua::Error::runtime)?;
                let out = g
                    .binary(BinaryOp::Sub, seg, ir, "sdf2.capsule")
                    .map_err(mlua::Error::runtime)?;
                Ok(node_expr(builder.clone(), out))
            },
        )?,
    )?;

    sdf2.set(
        "rotate",
        lua.create_function(|lua_inner, (p, ang): (Value, Value)| {
            let (b, ip, ia) = coerce_pair(lua_inner, &p, &ang, "sdf2.rotate")?;
            let mut g = b.lock().unwrap();
            let c = g
                .unary(UnaryOp::Cos, ia, "sdf2.rotate")
                .map_err(mlua::Error::runtime)?;
            let s = g
                .unary(UnaryOp::Sin, ia, "sdf2.rotate")
                .map_err(mlua::Error::runtime)?;
            let px = g.swizzle(ip, "x").map_err(mlua::Error::runtime)?;
            let py = g.swizzle(ip, "y").map_err(mlua::Error::runtime)?;
            let cx = g
                .binary(BinaryOp::Mul, c, px, "sdf2.rotate")
                .map_err(mlua::Error::runtime)?;
            let sy = g
                .binary(BinaryOp::Mul, s, py, "sdf2.rotate")
                .map_err(mlua::Error::runtime)?;
            let nx = g
                .binary(BinaryOp::Sub, cx, sy, "sdf2.rotate")
                .map_err(mlua::Error::runtime)?;
            let sx = g
                .binary(BinaryOp::Mul, s, px, "sdf2.rotate")
                .map_err(mlua::Error::runtime)?;
            let cy = g
                .binary(BinaryOp::Mul, c, py, "sdf2.rotate")
                .map_err(mlua::Error::runtime)?;
            let ny = g
                .binary(BinaryOp::Add, sx, cy, "sdf2.rotate")
                .map_err(mlua::Error::runtime)?;
            let out = g.make_vec2(nx, ny).map_err(mlua::Error::runtime)?;
            Ok(node_expr(b.clone(), out))
        })?,
    )?;

    let smin_fn = lua.create_function(|lua_inner, (a, b, k): (Value, Value, Value)| {
        let (builder, ia, ib) = coerce_pair(lua_inner, &a, &b, "smin")?;
        let (_, ik) = coerce_expr(lua_inner, Some(&builder), &k, "smin.k")?;
        let mut g = builder.lock().unwrap();
        let half = g.const_scalar(0.5).map_err(mlua::Error::runtime)?;
        let z = g.const_scalar(0.0).map_err(mlua::Error::runtime)?;
        let one = g.const_scalar(1.0).map_err(mlua::Error::runtime)?;
        let eps = g.const_scalar(1e-6).map_err(mlua::Error::runtime)?;
        let kk = g
            .binary(BinaryOp::Max, ik, eps, "smin")
            .map_err(mlua::Error::runtime)?;
        let diff = g
            .binary(BinaryOp::Sub, ib, ia, "smin")
            .map_err(mlua::Error::runtime)?;
        let term = g
            .binary(BinaryOp::Div, diff, kk, "smin")
            .map_err(mlua::Error::runtime)?;
        let ht = g
            .binary(BinaryOp::Mul, term, half, "smin")
            .map_err(mlua::Error::runtime)?;
        let raw_h = g
            .binary(BinaryOp::Add, half, ht, "smin")
            .map_err(mlua::Error::runtime)?;
        let h = g.clamp(raw_h, z, one).map_err(mlua::Error::runtime)?;
        let m = g.mix(ib, ia, h).map_err(mlua::Error::runtime)?;
        let omh = g
            .binary(BinaryOp::Sub, one, h, "smin")
            .map_err(mlua::Error::runtime)?;
        let h_omh = g
            .binary(BinaryOp::Mul, h, omh, "smin")
            .map_err(mlua::Error::runtime)?;
        let corr = g
            .binary(BinaryOp::Mul, kk, h_omh, "smin")
            .map_err(mlua::Error::runtime)?;
        let out = g
            .binary(BinaryOp::Sub, m, corr, "smin")
            .map_err(mlua::Error::runtime)?;
        Ok(node_expr(builder.clone(), out))
    })?;
    let smax_fn = lua.create_function(|lua_inner, (a, b, k): (Value, Value, Value)| {
        let (builder, ia, ib) = coerce_pair(lua_inner, &a, &b, "smax")?;
        let (_, ik) = coerce_expr(lua_inner, Some(&builder), &k, "smax.k")?;
        let mut g = builder.lock().unwrap();
        let na = g
            .unary(UnaryOp::Neg, ia, "smax")
            .map_err(mlua::Error::runtime)?;
        let nb = g
            .unary(UnaryOp::Neg, ib, "smax")
            .map_err(mlua::Error::runtime)?;
        let half = g.const_scalar(0.5).map_err(mlua::Error::runtime)?;
        let z = g.const_scalar(0.0).map_err(mlua::Error::runtime)?;
        let one = g.const_scalar(1.0).map_err(mlua::Error::runtime)?;
        let eps = g.const_scalar(1e-6).map_err(mlua::Error::runtime)?;
        let kk = g
            .binary(BinaryOp::Max, ik, eps, "smax")
            .map_err(mlua::Error::runtime)?;
        let diff = g
            .binary(BinaryOp::Sub, nb, na, "smax")
            .map_err(mlua::Error::runtime)?;
        let term = g
            .binary(BinaryOp::Div, diff, kk, "smax")
            .map_err(mlua::Error::runtime)?;
        let ht = g
            .binary(BinaryOp::Mul, term, half, "smax")
            .map_err(mlua::Error::runtime)?;
        let raw_h = g
            .binary(BinaryOp::Add, half, ht, "smax")
            .map_err(mlua::Error::runtime)?;
        let h = g.clamp(raw_h, z, one).map_err(mlua::Error::runtime)?;
        let m = g.mix(nb, na, h).map_err(mlua::Error::runtime)?;
        let omh = g
            .binary(BinaryOp::Sub, one, h, "smax")
            .map_err(mlua::Error::runtime)?;
        let h_omh = g
            .binary(BinaryOp::Mul, h, omh, "smax")
            .map_err(mlua::Error::runtime)?;
        let corr = g
            .binary(BinaryOp::Mul, kk, h_omh, "smax")
            .map_err(mlua::Error::runtime)?;
        let sm = g
            .binary(BinaryOp::Sub, m, corr, "smax")
            .map_err(mlua::Error::runtime)?;
        let out = g
            .unary(UnaryOp::Neg, sm, "smax")
            .map_err(mlua::Error::runtime)?;
        Ok(node_expr(builder.clone(), out))
    })?;
    let op_repeat_fn = lua.create_function(|lua_inner, (p, period): (Value, Value)| {
        let (builder, ip, ic) = coerce_pair(lua_inner, &p, &period, "op_repeat")?;
        let mut g = builder.lock().unwrap();
        let half = g.const_scalar(0.5).map_err(mlua::Error::runtime)?;
        let hc = g
            .binary(BinaryOp::Mul, ic, half, "op_repeat")
            .map_err(mlua::Error::runtime)?;
        let sh = g
            .binary(BinaryOp::Add, ip, hc, "op_repeat")
            .map_err(mlua::Error::runtime)?;
        let md = g
            .binary(BinaryOp::Mod, sh, ic, "op_repeat")
            .map_err(mlua::Error::runtime)?;
        let out = g
            .binary(BinaryOp::Sub, md, hc, "op_repeat")
            .map_err(mlua::Error::runtime)?;
        Ok(node_expr(builder.clone(), out))
    })?;

    sdf2.set("smin", smin_fn.clone())?;
    sdf2.set("smax", smax_fn.clone())?;
    sdf2.set("op_repeat", op_repeat_fn.clone())?;

    // 3D SDF primitives
    sdf3.set(
        "sphere",
        lua.create_function(|lua_inner, (p, r): (Value, Value)| {
            let (b, ip, ir) = coerce_pair(lua_inner, &p, &r, "sdf3.sphere")?;
            let mut g = b.lock().unwrap();
            let len = g.length(ip).map_err(mlua::Error::runtime)?;
            let out = g
                .binary(BinaryOp::Sub, len, ir, "sdf3.sphere")
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(b.clone(), out))
        })?,
    )?;
    sdf3.set(
        "box",
        lua.create_function(|lua_inner, (p, half): (Value, Value)| {
            let (b, ip, ih) = coerce_pair(lua_inner, &p, &half, "sdf3.box")?;
            let mut g = b.lock().unwrap();
            let ap = g
                .unary(UnaryOp::Abs, ip, "sdf3.box")
                .map_err(mlua::Error::runtime)?;
            let q = g
                .binary(BinaryOp::Sub, ap, ih, "sdf3.box")
                .map_err(mlua::Error::runtime)?;
            let z = g.const_scalar(0.0).map_err(mlua::Error::runtime)?;
            let qpos = g
                .binary(BinaryOp::Max, q, z, "sdf3.box")
                .map_err(mlua::Error::runtime)?;
            let outside = g.length(qpos).map_err(mlua::Error::runtime)?;
            let qx = g.swizzle(q, "x").map_err(mlua::Error::runtime)?;
            let qy = g.swizzle(q, "y").map_err(mlua::Error::runtime)?;
            let qz = g.swizzle(q, "z").map_err(mlua::Error::runtime)?;
            let qyz = g
                .binary(BinaryOp::Max, qy, qz, "sdf3.box")
                .map_err(mlua::Error::runtime)?;
            let qmax = g
                .binary(BinaryOp::Max, qx, qyz, "sdf3.box")
                .map_err(mlua::Error::runtime)?;
            let inside = g
                .binary(BinaryOp::Min, qmax, z, "sdf3.box")
                .map_err(mlua::Error::runtime)?;
            let out = g
                .binary(BinaryOp::Add, outside, inside, "sdf3.box")
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(b.clone(), out))
        })?,
    )?;
    sdf3.set(
        "torus",
        lua.create_function(|lua_inner, (p, maj, min_r): (Value, Value, Value)| {
            let (b, ip, imaj) = coerce_pair(lua_inner, &p, &maj, "sdf3.torus")?;
            let (_, imin) = coerce_expr(lua_inner, Some(&b), &min_r, "sdf3.torus")?;
            let mut g = b.lock().unwrap();
            let xz = g.swizzle(ip, "xz").map_err(mlua::Error::runtime)?;
            let lxz = g.length(xz).map_err(mlua::Error::runtime)?;
            let qx = g
                .binary(BinaryOp::Sub, lxz, imaj, "sdf3.torus")
                .map_err(mlua::Error::runtime)?;
            let qy = g.swizzle(ip, "y").map_err(mlua::Error::runtime)?;
            let q = g.make_vec2(qx, qy).map_err(mlua::Error::runtime)?;
            let lq = g.length(q).map_err(mlua::Error::runtime)?;
            let out = g
                .binary(BinaryOp::Sub, lq, imin, "sdf3.torus")
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(b.clone(), out))
        })?,
    )?;
    sdf3.set(
        "cylinder",
        lua.create_function(|lua_inner, (p, r, h): (Value, Value, Value)| {
            let (b, ip, ir) = coerce_pair(lua_inner, &p, &r, "sdf3.cylinder")?;
            let (_, ih) = coerce_expr(lua_inner, Some(&b), &h, "sdf3.cylinder")?;
            let mut g = b.lock().unwrap();
            let xz = g.swizzle(ip, "xz").map_err(mlua::Error::runtime)?;
            let lxz = g.length(xz).map_err(mlua::Error::runtime)?;
            let py = g.swizzle(ip, "y").map_err(mlua::Error::runtime)?;
            let apy = g
                .unary(UnaryOp::Abs, py, "sdf3.cylinder")
                .map_err(mlua::Error::runtime)?;
            let dx = g
                .binary(BinaryOp::Sub, lxz, ir, "sdf3.cylinder")
                .map_err(mlua::Error::runtime)?;
            let dy = g
                .binary(BinaryOp::Sub, apy, ih, "sdf3.cylinder")
                .map_err(mlua::Error::runtime)?;
            let d = g.make_vec2(dx, dy).map_err(mlua::Error::runtime)?;
            let z = g.const_scalar(0.0).map_err(mlua::Error::runtime)?;
            let dmax = g
                .binary(BinaryOp::Max, dx, dy, "sdf3.cylinder")
                .map_err(mlua::Error::runtime)?;
            let inside = g
                .binary(BinaryOp::Min, dmax, z, "sdf3.cylinder")
                .map_err(mlua::Error::runtime)?;
            let dpos = g
                .binary(BinaryOp::Max, d, z, "sdf3.cylinder")
                .map_err(mlua::Error::runtime)?;
            let outside = g.length(dpos).map_err(mlua::Error::runtime)?;
            let out = g
                .binary(BinaryOp::Add, inside, outside, "sdf3.cylinder")
                .map_err(mlua::Error::runtime)?;
            Ok(node_expr(b.clone(), out))
        })?,
    )?;
    sdf3.set(
        "twist",
        lua.create_function(|lua_inner, (p, k): (Value, Value)| {
            let (b, ip, ik) = coerce_pair(lua_inner, &p, &k, "sdf3.twist")?;
            let mut g = b.lock().unwrap();
            let py = g.swizzle(ip, "y").map_err(mlua::Error::runtime)?;
            let ang = g
                .binary(BinaryOp::Mul, ik, py, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let c = g
                .unary(UnaryOp::Cos, ang, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let s = g
                .unary(UnaryOp::Sin, ang, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let px = g.swizzle(ip, "x").map_err(mlua::Error::runtime)?;
            let pz = g.swizzle(ip, "z").map_err(mlua::Error::runtime)?;
            let cx = g
                .binary(BinaryOp::Mul, c, px, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let sz = g
                .binary(BinaryOp::Mul, s, pz, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let qx = g
                .binary(BinaryOp::Sub, cx, sz, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let sx = g
                .binary(BinaryOp::Mul, s, px, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let cz = g
                .binary(BinaryOp::Mul, c, pz, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let qz = g
                .binary(BinaryOp::Add, sx, cz, "sdf3.twist")
                .map_err(mlua::Error::runtime)?;
            let out = g.make_vec3(qx, py, qz).map_err(mlua::Error::runtime)?;
            Ok(node_expr(b.clone(), out))
        })?,
    )?;
    sdf3.set("smin", smin_fn)?;
    sdf3.set("smax", smax_fn)?;
    sdf3.set("op_repeat", op_repeat_fn)?;

    k_tbl.set("sdf2", sdf2)?;
    k_tbl.set("sdf3", sdf3)?;
    Ok(())
}
