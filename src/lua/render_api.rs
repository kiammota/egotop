//! Lua bindings for Render Core v2 base math types, OKLab colors, seeded RNG,
//! deterministic noise, and container-scoped resource allocation tracking.

use crate::render::budget::{AutoQualityController, PhotosensitiveGuard, QualityLevel};
use crate::render::color::{
    ColorRamp, Oklab, Oklch, Rgba, hsv_to_linear_rgba, linear_rgba_to_hsv, linear_to_srgb,
    srgb_to_linear,
};
use crate::render::math::{
    Mat3, Mat4, Quat, Vec2, Vec3, Vec4, acos, asin, atan, atan2, ceil, clamp, cos, exp, floor,
    fmod, fract, log, mix, pow, sin, smoothstep, sqrt, step, tan,
};
use crate::render::noise::{
    Pcg32, curl_2d, curl_3d, fbm_3d, gradient_noise_3d, hash_01, simplex_noise_2d,
    simplex_noise_3d, value_noise_3d,
};
use crate::render::{RENDER_API_VERSION, ResourceTracker};
use mlua::{
    AnyUserData, Lua, MetaMethod, Result as LuaResult, Table, UserData, UserDataFields,
    UserDataMethods, Value,
};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub(crate) fn finite_f32(v: f32, ctx: &str) -> LuaResult<f32> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(mlua::Error::runtime(format!(
            "{ctx}: non-finite number (NaN or Inf)"
        )))
    }
}

pub fn get_or_default_tracker(lua: &Lua) -> ResourceTracker {
    if let Some(t) = lua.app_data_ref::<ResourceTracker>() {
        t.clone()
    } else {
        let t = ResourceTracker::for_container("lua_vm");
        lua.set_app_data(t.clone());
        t
    }
}

pub fn get_or_default_quality(lua: &Lua) -> Arc<Mutex<AutoQualityController>> {
    if let Some(q) = lua.app_data_ref::<Arc<Mutex<AutoQualityController>>>() {
        q.clone()
    } else {
        let q = Arc::new(Mutex::new(AutoQualityController::new(QualityLevel::Auto)));
        lua.set_app_data(q.clone());
        q
    }
}

pub fn get_or_default_photosensitive(lua: &Lua) -> Arc<Mutex<PhotosensitiveGuard>> {
    if let Some(g) = lua.app_data_ref::<Arc<Mutex<PhotosensitiveGuard>>>() {
        g.clone()
    } else {
        let g = Arc::new(Mutex::new(PhotosensitiveGuard::default()));
        lua.set_app_data(g.clone());
        g
    }
}

pub fn session_elapsed_secs(lua: &Lua) -> f64 {
    if let Some(t0) = lua.app_data_ref::<Instant>() {
        t0.elapsed().as_secs_f64()
    } else {
        let now = Instant::now();
        lua.set_app_data(now);
        0.0
    }
}

/// Coerces Lua color value (`#RRGGBB`, `#RRGGBBAA`, `{r, g, b, a?}`, `{1, 2, 3, 4?}`, `Vec3`, `Vec4`)
/// into linear `Rgba`. Strings & integer `0..255` tables are treated as sRGB;
/// fractional `0.0..=1.0` float-flagged or `Vec3/Vec4` tables/userdata accept linear float channels.
pub fn parse_render_color(val: &Value) -> LuaResult<Rgba> {
    match val {
        Value::String(s) => {
            let st = s.to_str()?;
            if let Some(hex) = Rgba::from_hex(&st) {
                return Ok(hex);
            }
            if let ratatui::style::Color::Rgb(r, g, b) =
                crate::ui::theme::parse_color(&st, ratatui::style::Color::Magenta)
                && !st.eq_ignore_ascii_case("magenta")
            {
                return Ok(Rgba::from_srgb_u8(r, g, b, 255));
            }
            if st.eq_ignore_ascii_case("magenta") {
                return Ok(Rgba::from_srgb_u8(255, 0, 255, 255));
            }
            Err(mlua::Error::runtime(format!(
                "Invalid color '{st}' (expected '#RRGGBB', '#RRGGBBAA', or named color)"
            )))
        }
        Value::UserData(ud) => {
            if let Ok(v3) = ud.borrow::<LuaVec3>() {
                return Ok(Rgba::new(v3.0.x, v3.0.y, v3.0.z, 1.0));
            }
            if let Ok(v4) = ud.borrow::<LuaVec4>() {
                return Ok(Rgba::new(v4.0.x, v4.0.y, v4.0.z, v4.0.w));
            }
            Err(mlua::Error::runtime(
                "Expected hex string, color table, Vec3, or Vec4",
            ))
        }
        Value::Table(tbl) => {
            if let Ok(true) = tbl.get::<bool>("linear") {
                let r = tbl
                    .get::<Option<f32>>("r")?
                    .or_else(|| tbl.get::<Option<f32>>(1).ok().flatten())
                    .unwrap_or(0.0);
                let g = tbl
                    .get::<Option<f32>>("g")?
                    .or_else(|| tbl.get::<Option<f32>>(2).ok().flatten())
                    .unwrap_or(0.0);
                let b = tbl
                    .get::<Option<f32>>("b")?
                    .or_else(|| tbl.get::<Option<f32>>(3).ok().flatten())
                    .unwrap_or(0.0);
                let a = tbl
                    .get::<Option<f32>>("a")?
                    .or_else(|| tbl.get::<Option<f32>>(4).ok().flatten())
                    .unwrap_or(1.0);
                return Ok(Rgba::new(
                    finite_f32(r, "color.r")?,
                    finite_f32(g, "color.g")?,
                    finite_f32(b, "color.b")?,
                    clamp(finite_f32(a, "color.a")?, 0.0, 1.0),
                ));
            }
            let r = tbl
                .get::<Option<f32>>("r")?
                .or_else(|| tbl.get::<Option<f32>>(1).ok().flatten())
                .ok_or_else(|| mlua::Error::runtime("Color table missing 'r' / [1]"))?;
            let g = tbl
                .get::<Option<f32>>("g")?
                .or_else(|| tbl.get::<Option<f32>>(2).ok().flatten())
                .ok_or_else(|| mlua::Error::runtime("Color table missing 'g' / [2]"))?;
            let b = tbl
                .get::<Option<f32>>("b")?
                .or_else(|| tbl.get::<Option<f32>>(3).ok().flatten())
                .ok_or_else(|| mlua::Error::runtime("Color table missing 'b' / [3]"))?;
            let a = tbl
                .get::<Option<f32>>("a")?
                .or_else(|| tbl.get::<Option<f32>>(4).ok().flatten())
                .unwrap_or(if r > 1.0 || g > 1.0 || b > 1.0 {
                    255.0
                } else {
                    1.0
                });

            // Heuristic: if any RGB channel > 1.0, treat as 0..255 sRGB integers.
            if r > 1.0 || g > 1.0 || b > 1.0 {
                Ok(Rgba::new(
                    srgb_to_linear((r / 255.0).clamp(0.0, 1.0)),
                    srgb_to_linear((g / 255.0).clamp(0.0, 1.0)),
                    srgb_to_linear((b / 255.0).clamp(0.0, 1.0)),
                    clamp(if a > 1.0 { a / 255.0 } else { a }, 0.0, 1.0),
                ))
            } else {
                Ok(Rgba::new(
                    srgb_to_linear(finite_f32(r, "color.r")?.max(0.0)),
                    srgb_to_linear(finite_f32(g, "color.g")?.max(0.0)),
                    srgb_to_linear(finite_f32(b, "color.b")?.max(0.0)),
                    clamp(finite_f32(a, "color.a")?, 0.0, 1.0),
                ))
            }
        }
        _ => Err(mlua::Error::runtime(
            "Invalid color (expected '#RRGGBB', table, Vec3, or Vec4)",
        )),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LuaVec2(pub Vec2);

#[derive(Debug, Clone, Copy)]
pub struct LuaVec3(pub Vec3);

#[derive(Debug, Clone, Copy)]
pub struct LuaVec4(pub Vec4);

#[derive(Debug, Clone, Copy)]
pub struct LuaMat3(pub Mat3);

#[derive(Debug, Clone, Copy)]
pub struct LuaMat4(pub Mat4);

#[derive(Debug, Clone, Copy)]
pub struct LuaQuat(pub Quat);

pub struct LuaRng(pub Pcg32);

pub struct LuaColorRamp(pub ColorRamp);

impl UserData for LuaVec2 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("x", |_, this| Ok(this.0.x));
        fields.add_field_method_get("y", |_, this| Ok(this.0.y));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Index, |_, this, k: Value| match k {
            Value::Integer(1) => Ok(Value::Number(this.0.x as f64)),
            Value::Integer(2) => Ok(Value::Number(this.0.y as f64)),
            _ => Ok(Value::Nil),
        });
        methods.add_meta_method(MetaMethod::Add, |_, a, b: AnyUserData| {
            let b = b.borrow::<Self>()?;
            Ok(Self(a.0 + b.0))
        });
        methods.add_meta_method(MetaMethod::Sub, |_, a, b: AnyUserData| {
            let b = b.borrow::<Self>()?;
            Ok(Self(a.0 - b.0))
        });
        methods.add_meta_method(MetaMethod::Mul, |_, a, rhs: Value| match rhs {
            Value::Number(n) => Ok(Self(a.0 * finite_f32(n as f32, "vec2 * s")?)),
            Value::Integer(i) => Ok(Self(a.0 * (i as f32))),
            Value::UserData(ud) => Ok(Self(a.0 * ud.borrow::<Self>()?.0)),
            _ => Err(mlua::Error::runtime("vec2 * expected number or vec2")),
        });
        methods.add_meta_method(MetaMethod::Div, |_, a, rhs: Value| match rhs {
            Value::Number(n) => Ok(Self(a.0 / finite_f32(n as f32, "vec2 / s")?)),
            Value::Integer(i) => Ok(Self(a.0 / (i as f32))),
            Value::UserData(ud) => Ok(Self(a.0 / ud.borrow::<Self>()?.0)),
            _ => Err(mlua::Error::runtime("vec2 / expected number or vec2")),
        });
        methods.add_meta_method(MetaMethod::Unm, |_, a, ()| Ok(Self(-a.0)));
        methods.add_meta_method(MetaMethod::Eq, |_, a, b: AnyUserData| {
            Ok(b.borrow::<Self>().map(|r| a.0 == r.0).unwrap_or(false))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, a, ()| {
            Ok(format!("vec2({:.4}, {:.4})", a.0.x, a.0.y))
        });

        methods.add_method("dot", |_, a, b: AnyUserData| {
            Ok(a.0.dot(b.borrow::<Self>()?.0))
        });
        methods.add_method("length", |_, a, ()| Ok(a.0.length()));
        methods.add_method("length_sq", |_, a, ()| Ok(a.0.length_sq()));
        methods.add_method("normalize", |_, a, ()| Ok(Self(a.0.normalize())));
        methods.add_method("perp", |_, a, ()| Ok(Self(a.0.perp())));
        methods.add_method("lerp", |_, a, (b, t): (AnyUserData, f32)| {
            Ok(Self(a.0.lerp(b.borrow::<Self>()?.0, t)))
        });
        methods.add_method("reflect", |_, a, n: AnyUserData| {
            Ok(Self(a.0.reflect(n.borrow::<Self>()?.0)))
        });
        methods.add_method("unpack", |_, a, ()| Ok((a.0.x, a.0.y)));
    }
}

impl UserData for LuaVec3 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("x", |_, this| Ok(this.0.x));
        fields.add_field_method_get("y", |_, this| Ok(this.0.y));
        fields.add_field_method_get("z", |_, this| Ok(this.0.z));
        fields.add_field_method_get("r", |_, this| Ok(this.0.x));
        fields.add_field_method_get("g", |_, this| Ok(this.0.y));
        fields.add_field_method_get("b", |_, this| Ok(this.0.z));
        fields.add_field_method_get("xy", |_, this| Ok(LuaVec2(this.0.xy())));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Index, |_, this, k: Value| match k {
            Value::Integer(1) => Ok(Value::Number(this.0.x as f64)),
            Value::Integer(2) => Ok(Value::Number(this.0.y as f64)),
            Value::Integer(3) => Ok(Value::Number(this.0.z as f64)),
            _ => Ok(Value::Nil),
        });
        methods.add_meta_method(MetaMethod::Add, |_, a, b: AnyUserData| {
            Ok(Self(a.0 + b.borrow::<Self>()?.0))
        });
        methods.add_meta_method(MetaMethod::Sub, |_, a, b: AnyUserData| {
            Ok(Self(a.0 - b.borrow::<Self>()?.0))
        });
        methods.add_meta_method(MetaMethod::Mul, |_, a, rhs: Value| match rhs {
            Value::Number(n) => Ok(Self(a.0 * finite_f32(n as f32, "vec3 * s")?)),
            Value::Integer(i) => Ok(Self(a.0 * (i as f32))),
            Value::UserData(ud) => Ok(Self(a.0 * ud.borrow::<Self>()?.0)),
            _ => Err(mlua::Error::runtime("vec3 * expected number or vec3")),
        });
        methods.add_meta_method(MetaMethod::Div, |_, a, rhs: Value| match rhs {
            Value::Number(n) => Ok(Self(a.0 / finite_f32(n as f32, "vec3 / s")?)),
            Value::Integer(i) => Ok(Self(a.0 / (i as f32))),
            Value::UserData(ud) => Ok(Self(a.0 / ud.borrow::<Self>()?.0)),
            _ => Err(mlua::Error::runtime("vec3 / expected number or vec3")),
        });
        methods.add_meta_method(MetaMethod::Unm, |_, a, ()| Ok(Self(-a.0)));
        methods.add_meta_method(MetaMethod::Eq, |_, a, b: AnyUserData| {
            Ok(b.borrow::<Self>().map(|r| a.0 == r.0).unwrap_or(false))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, a, ()| {
            Ok(format!("vec3({:.4}, {:.4}, {:.4})", a.0.x, a.0.y, a.0.z))
        });

        methods.add_method("dot", |_, a, b: AnyUserData| {
            Ok(a.0.dot(b.borrow::<Self>()?.0))
        });
        methods.add_method("cross", |_, a, b: AnyUserData| {
            Ok(Self(a.0.cross(b.borrow::<Self>()?.0)))
        });
        methods.add_method("length", |_, a, ()| Ok(a.0.length()));
        methods.add_method("length_sq", |_, a, ()| Ok(a.0.length_sq()));
        methods.add_method("normalize", |_, a, ()| Ok(Self(a.0.normalize())));
        methods.add_method("lerp", |_, a, (b, t): (AnyUserData, f32)| {
            Ok(Self(a.0.lerp(b.borrow::<Self>()?.0, t)))
        });
        methods.add_method("reflect", |_, a, n: AnyUserData| {
            Ok(Self(a.0.reflect(n.borrow::<Self>()?.0)))
        });
        methods.add_method("extend", |_, a, w: f32| Ok(LuaVec4(a.0.extend(w))));
        methods.add_method("unpack", |_, a, ()| Ok((a.0.x, a.0.y, a.0.z)));
    }
}

impl UserData for LuaVec4 {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("x", |_, this| Ok(this.0.x));
        fields.add_field_method_get("y", |_, this| Ok(this.0.y));
        fields.add_field_method_get("z", |_, this| Ok(this.0.z));
        fields.add_field_method_get("w", |_, this| Ok(this.0.w));
        fields.add_field_method_get("r", |_, this| Ok(this.0.x));
        fields.add_field_method_get("g", |_, this| Ok(this.0.y));
        fields.add_field_method_get("b", |_, this| Ok(this.0.z));
        fields.add_field_method_get("a", |_, this| Ok(this.0.w));
        fields.add_field_method_get("xyz", |_, this| Ok(LuaVec3(this.0.xyz())));
        fields.add_field_method_get("rgb", |_, this| Ok(LuaVec3(this.0.xyz())));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Index, |_, this, k: Value| match k {
            Value::Integer(1) => Ok(Value::Number(this.0.x as f64)),
            Value::Integer(2) => Ok(Value::Number(this.0.y as f64)),
            Value::Integer(3) => Ok(Value::Number(this.0.z as f64)),
            Value::Integer(4) => Ok(Value::Number(this.0.w as f64)),
            _ => Ok(Value::Nil),
        });
        methods.add_meta_method(MetaMethod::Add, |_, a, b: AnyUserData| {
            Ok(Self(a.0 + b.borrow::<Self>()?.0))
        });
        methods.add_meta_method(MetaMethod::Sub, |_, a, b: AnyUserData| {
            Ok(Self(a.0 - b.borrow::<Self>()?.0))
        });
        methods.add_meta_method(MetaMethod::Mul, |_, a, rhs: Value| match rhs {
            Value::Number(n) => Ok(Self(a.0 * finite_f32(n as f32, "vec4 * s")?)),
            Value::Integer(i) => Ok(Self(a.0 * (i as f32))),
            Value::UserData(ud) => Ok(Self(a.0 * ud.borrow::<Self>()?.0)),
            _ => Err(mlua::Error::runtime("vec4 * expected number or vec4")),
        });
        methods.add_meta_method(MetaMethod::Div, |_, a, rhs: Value| match rhs {
            Value::Number(n) => Ok(Self(a.0 / finite_f32(n as f32, "vec4 / s")?)),
            Value::Integer(i) => Ok(Self(a.0 / (i as f32))),
            Value::UserData(ud) => Ok(Self(a.0 / ud.borrow::<Self>()?.0)),
            _ => Err(mlua::Error::runtime("vec4 / expected number or vec4")),
        });
        methods.add_meta_method(MetaMethod::Unm, |_, a, ()| Ok(Self(-a.0)));
        methods.add_meta_method(MetaMethod::Eq, |_, a, b: AnyUserData| {
            Ok(b.borrow::<Self>().map(|r| a.0 == r.0).unwrap_or(false))
        });
        methods.add_meta_method(MetaMethod::ToString, |_, a, ()| {
            Ok(format!(
                "vec4({:.4}, {:.4}, {:.4}, {:.4})",
                a.0.x, a.0.y, a.0.z, a.0.w
            ))
        });

        methods.add_method("dot", |_, a, b: AnyUserData| {
            Ok(a.0.dot(b.borrow::<Self>()?.0))
        });
        methods.add_method("length", |_, a, ()| Ok(a.0.length()));
        methods.add_method("normalize", |_, a, ()| Ok(Self(a.0.normalize())));
        methods.add_method("lerp", |_, a, (b, t): (AnyUserData, f32)| {
            Ok(Self(a.0.lerp(b.borrow::<Self>()?.0, t)))
        });
        methods.add_method("unpack", |_, a, ()| Ok((a.0.x, a.0.y, a.0.z, a.0.w)));
    }
}

impl UserData for LuaMat3 {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Mul, |lua, a, rhs: Value| match rhs {
            Value::UserData(ud) => {
                if let Ok(m) = ud.borrow::<Self>() {
                    return mlua::IntoLua::into_lua(Self(a.0.mul_mat3(m.0)), lua);
                }
                if let Ok(v) = ud.borrow::<LuaVec3>() {
                    return mlua::IntoLua::into_lua(LuaVec3(a.0.mul_vec3(v.0)), lua);
                }
                Err(mlua::Error::runtime("mat3 * expected mat3 or vec3"))
            }
            _ => Err(mlua::Error::runtime("mat3 * expected mat3 or vec3")),
        });
        methods.add_method("transpose", |_, a, ()| Ok(Self(a.0.transpose())));
        methods.add_method("determinant", |_, a, ()| Ok(a.0.determinant()));
    }
}

impl UserData for LuaMat4 {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Mul, |lua, a, rhs: Value| match rhs {
            Value::UserData(ud) => {
                if let Ok(m) = ud.borrow::<Self>() {
                    return mlua::IntoLua::into_lua(Self(a.0.mul_mat4(m.0)), lua);
                }
                if let Ok(v) = ud.borrow::<LuaVec4>() {
                    return mlua::IntoLua::into_lua(LuaVec4(a.0.mul_vec4(v.0)), lua);
                }
                if let Ok(v) = ud.borrow::<LuaVec3>() {
                    return mlua::IntoLua::into_lua(LuaVec3(a.0.transform_point(v.0)), lua);
                }
                Err(mlua::Error::runtime("mat4 * expected mat4, vec4, or vec3"))
            }
            _ => Err(mlua::Error::runtime("mat4 * expected mat4, vec4, or vec3")),
        });
        methods.add_method("transform_point", |_, a, v: AnyUserData| {
            Ok(LuaVec3(a.0.transform_point(v.borrow::<LuaVec3>()?.0)))
        });
        methods.add_method("transform_vector", |_, a, v: AnyUserData| {
            Ok(LuaVec3(a.0.transform_vector(v.borrow::<LuaVec3>()?.0)))
        });
        methods.add_method("transpose", |_, a, ()| Ok(Self(a.0.transpose())));
        methods.add_method("upper_mat3", |_, a, ()| Ok(LuaMat3(a.0.upper_mat3())));
    }
}

impl UserData for LuaQuat {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("x", |_, this| Ok(this.0.x));
        fields.add_field_method_get("y", |_, this| Ok(this.0.y));
        fields.add_field_method_get("z", |_, this| Ok(this.0.z));
        fields.add_field_method_get("w", |_, this| Ok(this.0.w));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Mul, |lua, a, rhs: AnyUserData| {
            if let Ok(q) = rhs.borrow::<Self>() {
                return mlua::IntoLua::into_lua(Self(a.0.mul_quat(q.0)), lua);
            }
            if let Ok(v) = rhs.borrow::<LuaVec3>() {
                return mlua::IntoLua::into_lua(LuaVec3(a.0.rotate_vec3(v.0)), lua);
            }
            Err(mlua::Error::runtime("quat * expected quat or vec3"))
        });
        methods.add_method("normalize", |_, a, ()| Ok(Self(a.0.normalize())));
        methods.add_method("slerp", |_, a, (b, t): (AnyUserData, f32)| {
            Ok(Self(a.0.slerp(b.borrow::<Self>()?.0, t)))
        });
        methods.add_method("to_mat4", |_, a, ()| Ok(LuaMat4(a.0.to_mat4())));
    }
}

impl UserData for LuaRng {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("next_f32", |_, this, ()| Ok(this.0.next_f32()));
        methods.add_method_mut("next_u32", |_, this, ()| Ok(this.0.next_u32()));
        methods.add_method_mut("range", |_, this, (lo, hi): (f32, f32)| {
            Ok(this.0.range(
                finite_f32(lo, "rng:range lo")?,
                finite_f32(hi, "rng:range hi")?,
            ))
        });
        methods.add_method_mut("int", |_, this, (lo, hi): (i64, i64)| {
            Ok(this.0.int(lo, hi))
        });
        methods.add_method_mut("vec2", |_, this, ()| Ok(LuaVec2(this.0.vec2())));
        methods.add_method_mut("vec3", |_, this, ()| Ok(LuaVec3(this.0.vec3())));
        methods.add_method("fork", |_, this, salt: i64| {
            Ok(Self(this.0.fork(salt as u64)))
        });
    }
}

impl UserData for LuaColorRamp {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("sample", |_, this, t: f32| {
            let c = this.0.sample(t);
            Ok(LuaVec4(Vec4::new(c.r, c.g, c.b, c.a)))
        });
        methods.add_method("sample_hex", |_, this, t: f32| {
            Ok(this.0.sample(t).to_hex())
        });
        methods.add_method("len", |_, this, ()| Ok(this.0.len()));
    }
}

fn read_vec3_arg(v: Value, ctx: &str) -> LuaResult<Vec3> {
    match v {
        Value::UserData(ud) => Ok(ud.borrow::<LuaVec3>()?.0),
        Value::Table(t) => Ok(Vec3::new(
            finite_f32(t.get::<f32>(1).or_else(|_| t.get::<f32>("x"))?, ctx)?,
            finite_f32(t.get::<f32>(2).or_else(|_| t.get::<f32>("y"))?, ctx)?,
            finite_f32(t.get::<f32>(3).or_else(|_| t.get::<f32>("z"))?, ctx)?,
        )),
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: expected vec3 or {{x, y, z}}"
        ))),
    }
}

pub fn build_color_table(lua: &Lua) -> LuaResult<Table> {
    let color = lua.create_table()?;

    color.set(
        "srgb_to_linear",
        lua.create_function(|lua_inner, val: Value| {
            if let Value::Number(n) = val {
                return Ok(Value::Number(srgb_to_linear(n as f32) as f64));
            }
            let c = parse_render_color(&val)?;
            let ud = lua_inner.create_userdata(LuaVec4(Vec4::new(c.r, c.g, c.b, c.a)))?;
            Ok(Value::UserData(ud))
        })?,
    )?;
    color.set(
        "linear_to_srgb",
        lua.create_function(|lua_inner, val: Value| match val {
            Value::Number(n) => Ok(Value::Number(linear_to_srgb(n as f32) as f64)),
            Value::UserData(ud) => {
                if let Ok(v3) = ud.borrow::<LuaVec3>() {
                    return Ok(Value::UserData(lua_inner.create_userdata(LuaVec3(
                        Vec3::new(
                            linear_to_srgb(v3.0.x),
                            linear_to_srgb(v3.0.y),
                            linear_to_srgb(v3.0.z),
                        ),
                    ))?));
                }
                if let Ok(v4) = ud.borrow::<LuaVec4>() {
                    return Ok(Value::UserData(lua_inner.create_userdata(LuaVec4(
                        Vec4::new(
                            linear_to_srgb(v4.0.x),
                            linear_to_srgb(v4.0.y),
                            linear_to_srgb(v4.0.z),
                            v4.0.w,
                        ),
                    ))?));
                }
                Err(mlua::Error::runtime(
                    "linear_to_srgb expected scalar, vec3, or vec4",
                ))
            }
            _ => Err(mlua::Error::runtime(
                "linear_to_srgb expected scalar, vec3, or vec4",
            )),
        })?,
    )?;
    color.set(
        "rgb_to_oklab",
        lua.create_function(|_, c: Value| {
            let rgba = parse_render_color(&c)?;
            let lab = Oklab::from_linear(rgba);
            Ok(LuaVec4(Vec4::new(lab.l, lab.a, lab.b, lab.alpha)))
        })?,
    )?;
    color.set(
        "oklab_to_rgb",
        lua.create_function(|_, (l, a, b, alpha): (f32, f32, f32, Option<f32>)| {
            let rgba = Oklab::new(l, a, b, alpha.unwrap_or(1.0)).to_linear();
            Ok(LuaVec4(Vec4::new(rgba.r, rgba.g, rgba.b, rgba.a)))
        })?,
    )?;
    color.set(
        "rgb_to_oklch",
        lua.create_function(|_, c: Value| {
            let rgba = parse_render_color(&c)?;
            let lch = Oklch::from_oklab(Oklab::from_linear(rgba));
            Ok(LuaVec4(Vec4::new(lch.l, lch.c, lch.h, lch.alpha)))
        })?,
    )?;
    color.set(
        "oklch_to_rgb",
        lua.create_function(|_, (l, c, h, alpha): (f32, f32, f32, Option<f32>)| {
            let rgba = Oklch::new(l, c, h, alpha.unwrap_or(1.0))
                .to_oklab()
                .to_linear();
            Ok(LuaVec4(Vec4::new(rgba.r, rgba.g, rgba.b, rgba.a)))
        })?,
    )?;
    color.set(
        "hsv_to_rgb",
        lua.create_function(|_, (h, s, v, a): (f32, f32, f32, Option<f32>)| {
            let rgba = hsv_to_linear_rgba(h, s, v, a.unwrap_or(1.0));
            Ok(LuaVec4(Vec4::new(rgba.r, rgba.g, rgba.b, rgba.a)))
        })?,
    )?;
    color.set(
        "rgb_to_hsv",
        lua.create_function(|_, col: Value| {
            let rgba = parse_render_color(&col)?;
            let (h, s, v) = linear_rgba_to_hsv(rgba);
            Ok((h, s, v))
        })?,
    )?;
    color.set(
        "mix_oklab",
        lua.create_function(|_, (c1, c2, t): (Value, Value, f32)| {
            let a = parse_render_color(&c1)?;
            let b = parse_render_color(&c2)?;
            let out = a.mix_oklab(b, finite_f32(t, "mix_oklab t")?);
            Ok(LuaVec4(Vec4::new(out.r, out.g, out.b, out.a)))
        })?,
    )?;
    color.set(
        "to_hex",
        lua.create_function(|_, c: Value| Ok(parse_render_color(&c)?.to_hex()))?,
    )?;
    color.set(
        "luminance",
        lua.create_function(|_, c: Value| Ok(parse_render_color(&c)?.luminance()))?,
    )?;
    color.set(
        "contrast_ratio",
        lua.create_function(|_, (c1, c2): (Value, Value)| {
            let a = parse_render_color(&c1)?;
            let b = parse_render_color(&c2)?;
            Ok(a.contrast_ratio(b))
        })?,
    )?;
    color.set(
        "ramp",
        lua.create_function(|_, stops_tbl: Table| {
            let mut stops = Vec::new();
            for entry in stops_tbl.sequence_values::<Table>() {
                let entry = entry?;
                let t = entry
                    .get::<Option<f32>>("t")?
                    .or_else(|| entry.get::<Option<f32>>(1).ok().flatten())
                    .ok_or_else(|| mlua::Error::runtime("ramp stop missing 't' / [1]"))?;
                let c_val = entry
                    .get::<Option<Value>>("color")?
                    .or_else(|| entry.get::<Option<Value>>(2).ok().flatten())
                    .ok_or_else(|| mlua::Error::runtime("ramp stop missing 'color' / [2]"))?;
                stops.push((finite_f32(t, "ramp stop t")?, parse_render_color(&c_val)?));
            }
            let ramp = ColorRamp::new(stops).map_err(mlua::Error::runtime)?;
            Ok(LuaColorRamp(ramp))
        })?,
    )?;

    Ok(color)
}

/// Populates Render Core v2 math extensions onto `math_tbl` cleanly alongside existing helpers.
pub fn extend_math_table(lua: &Lua, math_tbl: &Table) -> LuaResult<()> {
    // Vectors & Quat constructors
    math_tbl.set(
        "vec2",
        lua.create_function(|_, (x, y): (Option<f32>, Option<f32>)| {
            Ok(LuaVec2(Vec2::new(
                finite_f32(x.unwrap_or(0.0), "vec2.x")?,
                finite_f32(y.unwrap_or_else(|| x.unwrap_or(0.0)), "vec2.y")?,
            )))
        })?,
    )?;
    math_tbl.set(
        "vec3",
        lua.create_function(|_, (x, y, z): (Option<f32>, Option<f32>, Option<f32>)| {
            let xv = finite_f32(x.unwrap_or(0.0), "vec3.x")?;
            let yv = finite_f32(
                y.unwrap_or(if y.is_none() && z.is_none() { xv } else { 0.0 }),
                "vec3.y",
            )?;
            let zv = finite_f32(
                z.unwrap_or(if y.is_none() && z.is_none() { xv } else { 0.0 }),
                "vec3.z",
            )?;
            Ok(LuaVec3(Vec3::new(xv, yv, zv)))
        })?,
    )?;
    math_tbl.set(
        "vec4",
        lua.create_function(
            |_, (x, y, z, w): (Option<f32>, Option<f32>, Option<f32>, Option<f32>)| {
                let xv = finite_f32(x.unwrap_or(0.0), "vec4.x")?;
                let yv = finite_f32(
                    y.unwrap_or(if y.is_none() && z.is_none() && w.is_none() {
                        xv
                    } else {
                        0.0
                    }),
                    "vec4.y",
                )?;
                let zv = finite_f32(
                    z.unwrap_or(if y.is_none() && z.is_none() && w.is_none() {
                        xv
                    } else {
                        0.0
                    }),
                    "vec4.z",
                )?;
                let wv = finite_f32(
                    w.unwrap_or(if y.is_none() && z.is_none() && w.is_none() {
                        xv
                    } else {
                        1.0
                    }),
                    "vec4.w",
                )?;
                Ok(LuaVec4(Vec4::new(xv, yv, zv, wv)))
            },
        )?,
    )?;

    // Mat3 subtable + callable constructor
    let mat3_tbl = lua.create_table()?;
    mat3_tbl.set(
        "identity",
        lua.create_function(|_, ()| Ok(LuaMat3(Mat3::IDENTITY)))?,
    )?;
    math_tbl.set("mat3", mat3_tbl)?;

    // Mat4 subtable + transform constructors
    let mat4_tbl = lua.create_table()?;
    mat4_tbl.set(
        "identity",
        lua.create_function(|_, ()| Ok(LuaMat4(Mat4::IDENTITY)))?,
    )?;
    mat4_tbl.set(
        "translation",
        lua.create_function(|_, (x, y, z): (f32, f32, f32)| {
            Ok(LuaMat4(Mat4::translation(
                finite_f32(x, "mat4.translation")?,
                finite_f32(y, "mat4.translation")?,
                finite_f32(z, "mat4.translation")?,
            )))
        })?,
    )?;
    mat4_tbl.set(
        "scale",
        lua.create_function(|_, (x, y, z): (f32, Option<f32>, Option<f32>)| {
            let sx = finite_f32(x, "mat4.scale")?;
            let sy = finite_f32(y.unwrap_or(sx), "mat4.scale")?;
            let sz = finite_f32(z.unwrap_or(sx), "mat4.scale")?;
            Ok(LuaMat4(Mat4::scale(sx, sy, sz)))
        })?,
    )?;
    mat4_tbl.set(
        "rotation_x",
        lua.create_function(|_, rad: f32| {
            Ok(LuaMat4(Mat4::rotation_x(finite_f32(rad, "rotation_x")?)))
        })?,
    )?;
    mat4_tbl.set(
        "rotation_y",
        lua.create_function(|_, rad: f32| {
            Ok(LuaMat4(Mat4::rotation_y(finite_f32(rad, "rotation_y")?)))
        })?,
    )?;
    mat4_tbl.set(
        "rotation_z",
        lua.create_function(|_, rad: f32| {
            Ok(LuaMat4(Mat4::rotation_z(finite_f32(rad, "rotation_z")?)))
        })?,
    )?;
    mat4_tbl.set(
        "rotation_axis",
        lua.create_function(|_, (axis, rad): (Value, f32)| {
            Ok(LuaMat4(Mat4::rotation_axis(
                read_vec3_arg(axis, "rotation_axis")?,
                finite_f32(rad, "rotation_axis rad")?,
            )))
        })?,
    )?;
    mat4_tbl.set(
        "perspective",
        lua.create_function(|_, (fov_y, aspect, near, far): (f32, f32, f32, f32)| {
            Ok(LuaMat4(Mat4::perspective(
                finite_f32(fov_y, "perspective")?,
                finite_f32(aspect, "perspective")?,
                finite_f32(near, "perspective")?,
                finite_f32(far, "perspective")?,
            )))
        })?,
    )?;
    mat4_tbl.set(
        "ortho",
        lua.create_function(|_, (l, r, b, t, n, f): (f32, f32, f32, f32, f32, f32)| {
            Ok(LuaMat4(Mat4::ortho(l, r, b, t, n, f)))
        })?,
    )?;
    mat4_tbl.set(
        "look_at",
        lua.create_function(|_, (eye, target, up): (Value, Value, Option<Value>)| {
            let e = read_vec3_arg(eye, "look_at eye")?;
            let tg = read_vec3_arg(target, "look_at target")?;
            let u = match up {
                Some(val) => read_vec3_arg(val, "look_at up")?,
                None => Vec3::UP,
            };
            Ok(LuaMat4(Mat4::look_at(e, tg, u)))
        })?,
    )?;
    math_tbl.set("mat4", mat4_tbl)?;

    // Quat subtable (callable: M.quat(x, y, z, w) -> Quat)
    let quat_tbl = lua.create_table()?;
    quat_tbl.set(
        "identity",
        lua.create_function(|_, ()| Ok(LuaQuat(Quat::IDENTITY)))?,
    )?;
    quat_tbl.set(
        "from_axis_angle",
        lua.create_function(|_, (axis, rad): (Value, f32)| {
            Ok(LuaQuat(Quat::from_axis_angle(
                read_vec3_arg(axis, "quat.from_axis_angle")?,
                finite_f32(rad, "quat rad")?,
            )))
        })?,
    )?;
    quat_tbl.set(
        "slerp",
        lua.create_function(|_, (a, b, t): (AnyUserData, AnyUserData, f32)| {
            let qa = a.borrow::<LuaQuat>()?.0;
            let qb = b.borrow::<LuaQuat>()?.0;
            Ok(LuaQuat(qa.slerp(qb, finite_f32(t, "slerp t")?)))
        })?,
    )?;
    let quat_mt = lua.create_table()?;
    quat_mt.set(
        "__call",
        lua.create_function(
            |_, (_self, x, y, z, w): (Value, Option<f32>, Option<f32>, Option<f32>, Option<f32>)| {
                Ok(LuaQuat(
                    Quat::new(
                        finite_f32(x.unwrap_or(0.0), "quat.x")?,
                        finite_f32(y.unwrap_or(0.0), "quat.y")?,
                        finite_f32(z.unwrap_or(0.0), "quat.z")?,
                        finite_f32(w.unwrap_or(1.0), "quat.w")?,
                    )
                    .normalize(),
                ))
            },
        )?,
    )?;
    let _ = quat_tbl.set_metatable(Some(quat_mt));
    math_tbl.set("quat", quat_tbl)?;

    // Deterministic scalar math (libm)
    macro_rules! set_f1 {
        ($name:expr, $f:expr) => {
            math_tbl.set(
                $name,
                lua.create_function(|_, x: f32| Ok($f(finite_f32(x, $name)?)))?,
            )?;
        };
    }
    set_f1!("sin", sin);
    set_f1!("cos", cos);
    set_f1!("tan", tan);
    set_f1!("asin", asin);
    set_f1!("acos", acos);
    set_f1!("atan", atan);
    set_f1!("exp", exp);
    set_f1!("log", log);
    set_f1!("sqrt", sqrt);
    set_f1!("floor", floor);
    set_f1!("ceil", ceil);
    set_f1!("fract", fract);
    set_f1!("abs", f32::abs);

    math_tbl.set(
        "atan2",
        lua.create_function(|_, (y, x): (f32, f32)| Ok(atan2(y, x)))?,
    )?;
    math_tbl.set(
        "pow",
        lua.create_function(|_, (x, y): (f32, f32)| Ok(pow(x, y)))?,
    )?;
    math_tbl.set(
        "mod",
        lua.create_function(|_, (a, b): (f32, f32)| Ok(fmod(a, b)))?,
    )?;
    math_tbl.set(
        "min",
        lua.create_function(|_, (a, b): (f32, f32)| Ok(a.min(b)))?,
    )?;
    math_tbl.set(
        "max",
        lua.create_function(|_, (a, b): (f32, f32)| Ok(a.max(b)))?,
    )?;
    math_tbl.set(
        "clamp",
        lua.create_function(|_, (x, lo, hi): (f32, f32, f32)| Ok(clamp(x, lo, hi)))?,
    )?;
    math_tbl.set(
        "lerp",
        lua.create_function(|_, (a, b, t): (f32, f32, f32)| Ok(mix(a, b, t)))?,
    )?;
    math_tbl.set(
        "mix",
        lua.create_function(|_, (a, b, t): (f32, f32, f32)| Ok(mix(a, b, t)))?,
    )?;
    math_tbl.set(
        "step",
        lua.create_function(|_, (edge, x): (f32, f32)| Ok(step(edge, x)))?,
    )?;
    math_tbl.set(
        "smoothstep",
        lua.create_function(|_, (e0, e1, x): (f32, f32, f32)| Ok(smoothstep(e0, e1, x)))?,
    )?;

    // Seeded deterministic PRNG & multi-dimensional noise
    math_tbl.set(
        "rng",
        lua.create_function(|_, seed: Option<i64>| {
            Ok(LuaRng(Pcg32::seed(seed.unwrap_or(1) as u64)))
        })?,
    )?;
    math_tbl.set(
        "hash",
        lua.create_function(
            |_, (x, y, z, seed): (i32, Option<i32>, Option<i32>, Option<u32>)| {
                Ok(hash_01(
                    x,
                    y.unwrap_or(0),
                    z.unwrap_or(0),
                    seed.unwrap_or(0),
                ))
            },
        )?,
    )?;
    math_tbl.set(
        "value_noise",
        lua.create_function(
            |_, (x, y, z, seed): (f32, Option<f32>, Option<f32>, Option<u32>)| {
                Ok(value_noise_3d(
                    x,
                    y.unwrap_or(0.0),
                    z.unwrap_or(0.0),
                    seed.unwrap_or(0),
                ))
            },
        )?,
    )?;
    math_tbl.set(
        "gradient_noise",
        lua.create_function(
            |_, (x, y, z, seed): (f32, Option<f32>, Option<f32>, Option<u32>)| {
                Ok(gradient_noise_3d(
                    x,
                    y.unwrap_or(0.0),
                    z.unwrap_or(0.0),
                    seed.unwrap_or(0),
                ))
            },
        )?,
    )?;
    math_tbl.set(
        "simplex_noise",
        lua.create_function(
            |_, (x, y, z, seed): (f32, Option<f32>, Option<f32>, Option<u32>)| {
                let s = seed.unwrap_or(0);
                if let Some(zv) = z {
                    Ok(simplex_noise_3d(x, y.unwrap_or(0.0), zv, s))
                } else {
                    Ok(simplex_noise_2d(x, y.unwrap_or(0.0), s))
                }
            },
        )?,
    )?;
    math_tbl.set(
        "fbm",
        lua.create_function(
            |_, (x, y, z, opts): (f32, Option<f32>, Option<f32>, Option<Table>)| {
                let (oct, lac, gain, seed) = if let Some(t) = opts {
                    (
                        t.get::<Option<u32>>("octaves")?.unwrap_or(4),
                        t.get::<Option<f32>>("lacunarity")?.unwrap_or(2.0),
                        t.get::<Option<f32>>("gain")?.unwrap_or(0.5),
                        t.get::<Option<u32>>("seed")?.unwrap_or(0),
                    )
                } else {
                    (4, 2.0, 0.5, 0)
                };
                Ok(fbm_3d(
                    x,
                    y.unwrap_or(0.0),
                    z.unwrap_or(0.0),
                    oct,
                    lac,
                    gain,
                    seed,
                ))
            },
        )?,
    )?;
    math_tbl.set(
        "curl2",
        lua.create_function(
            |_, (x, y, eps, seed): (f32, f32, Option<f32>, Option<u32>)| {
                Ok(LuaVec2(curl_2d(
                    x,
                    y,
                    eps.unwrap_or(0.01),
                    seed.unwrap_or(0),
                )))
            },
        )?,
    )?;
    math_tbl.set(
        "curl3",
        lua.create_function(
            |_, (x, y, z, eps, seed): (f32, f32, f32, Option<f32>, Option<u32>)| {
                Ok(LuaVec3(curl_3d(
                    x,
                    y,
                    z,
                    eps.unwrap_or(0.01),
                    seed.unwrap_or(0),
                )))
            },
        )?,
    )?;

    Ok(())
}

/// Registers Render Core v2 namespaces onto the `egotop` table.
pub fn register_render_v2_api(lua: &Lua, egotop: &Table) -> LuaResult<()> {
    egotop.set("api_version", RENDER_API_VERSION)?;
    egotop.set("color", build_color_table(lua)?)?;

    // Quality controller & photosensitive safety guard API
    egotop.set(
        "quality",
        lua.create_function(|lua_inner, ()| {
            let aq = get_or_default_quality(lua_inner);
            let g = aq.lock().unwrap();
            let t = lua_inner.create_table()?;
            t.set("mode", g.mode.label())?;
            t.set("scale", g.scale)?;
            t.set("iter_scale", g.iter_scale)?;
            Ok(t)
        })?,
    )?;
    egotop.set(
        "set_quality",
        lua.create_function(|lua_inner, mode_str: String| {
            let mode = QualityLevel::parse(&mode_str).map_err(mlua::Error::runtime)?;
            let aq = get_or_default_quality(lua_inner);
            let mut g = aq.lock().unwrap();
            g.set_mode(mode);
            let t = lua_inner.create_table()?;
            t.set("mode", g.mode.label())?;
            t.set("scale", g.scale)?;
            t.set("iter_scale", g.iter_scale)?;
            Ok(t)
        })?,
    )?;
    egotop.set(
        "record_frame_ms",
        lua.create_function(|lua_inner, (frame_ms, target_ms): (f64, Option<f64>)| {
            let aq = get_or_default_quality(lua_inner);
            let mut g = aq.lock().unwrap();
            g.record_frame(frame_ms.max(0.0), target_ms.unwrap_or(16.67).max(1.0));
            let t = lua_inner.create_table()?;
            t.set("mode", g.mode.label())?;
            t.set("scale", g.scale)?;
            t.set("iter_scale", g.iter_scale)?;
            Ok(t)
        })?,
    )?;
    egotop.set(
        "reduce_motion",
        lua.create_function(|lua_inner, ()| {
            Ok(get_or_default_photosensitive(lua_inner)
                .lock()
                .unwrap()
                .reduce_motion)
        })?,
    )?;
    egotop.set(
        "set_reduce_motion",
        lua.create_function(|lua_inner, enabled: bool| {
            get_or_default_photosensitive(lua_inner)
                .lock()
                .unwrap()
                .reduce_motion = enabled;
            Ok(())
        })?,
    )?;
    egotop.set(
        "photosensitive_stats",
        lua.create_function(|lua_inner, ()| {
            let pg = get_or_default_photosensitive(lua_inner);
            let g = pg.lock().unwrap();
            let t = lua_inner.create_table()?;
            t.set("reduce_motion", g.reduce_motion)?;
            t.set("suppressed_frames", g.suppressed_frames)?;
            t.set("max_flashes_per_sec", g.max_flashes_per_sec)?;
            Ok(t)
        })?,
    )?;

    crate::lua::render_surface::register_surface_api(lua, egotop)?;
    crate::lua::render_kernel::register_kernel_api(lua, egotop)?;
    crate::lua::render_sim::register_sim_api(lua, egotop)?;
    crate::lua::render_3d::register_3d_api(lua, egotop)?;
    Ok(())
}
