//! Lua bindings for Render Core v2 `Surface`, `CellLayer`, `Encoder`, `egotop.glyph`,
//! per-frame `WorkBudget` management, and `canvas:present(...)` telemetry.

use crate::lua::canvas::{CanvasBuffer, CanvasRenderMetrics, LuaCanvasHandle};
use crate::lua::render_api::{
    LuaColorRamp, LuaVec2, LuaVec4, finite_f32, get_or_default_photosensitive,
    get_or_default_quality, get_or_default_tracker, parse_render_color, session_elapsed_secs,
};
use crate::render::budget::{RenderCaps, WorkBudget};
use crate::render::cells::{CellBlend, CellLayer, GlyphSet, glyph_for_angle, glyph_for_density};
use crate::render::color::{ColorRamp, Rgba};
use crate::render::encoder::{
    ColorMode, DitherMode, EncodeMetrics, EncodeMode, Encoder, EncoderOptions,
};
use crate::render::math::{Vec2, Vec4};
use crate::render::post::{
    ColorGradeOpts, EdgeSource, PostDitherMode, ToneMapMode, bloom, blur, chromatic_aberration,
    color_grade, dither, dog, sobel, temporal_feedback, tone_map, vignette,
};
use crate::render::surface::{BlendMode, GradientFillKind, Surface, SurfaceChannelsSpec};
use mlua::{
    FromLua, Lua, MultiValue, Result as LuaResult, Table, UserData, UserDataFields,
    UserDataMethods, Value,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone)]
pub struct LuaSurface(pub Arc<Mutex<Surface>>);

#[derive(Clone)]
pub struct LuaCellLayer(pub Arc<Mutex<CellLayer>>);

#[derive(Clone)]
pub struct LuaEncoder(pub Arc<Mutex<Encoder>>);

macro_rules! impl_from_lua_userdata {
    ($($ty:ident => $label:expr),* $(,)?) => {
        $(
            impl FromLua for $ty {
                fn from_lua(value: Value, _: &Lua) -> LuaResult<Self> {
                    match value {
                        Value::UserData(ud) => Ok(ud.borrow::<Self>()?.clone()),
                        _ => Err(mlua::Error::FromLuaConversionError {
                            from: value.type_name(),
                            to: $label.to_string(),
                            message: Some(concat!("expected ", $label).to_string()),
                        }),
                    }
                }
            }
        )*
    };
}

impl_from_lua_userdata!(
    LuaSurface => "Surface",
    LuaCellLayer => "CellLayer",
    LuaEncoder => "Encoder",
);

#[derive(Default)]
struct PerCanvasEncoders {
    by_ptr: HashMap<usize, Encoder>,
}

pub fn get_or_default_budget(lua: &Lua) -> Arc<Mutex<WorkBudget>> {
    if let Some(b) = lua.app_data_ref::<Arc<Mutex<WorkBudget>>>() {
        b.clone()
    } else {
        let b = Arc::new(Mutex::new(WorkBudget::default()));
        lua.set_app_data(b.clone());
        b
    }
}

pub fn begin_frame_budget(lua: &Lua) {
    let b = get_or_default_budget(lua);
    if let Ok(mut g) = b.lock() {
        g.begin_frame(RenderCaps::default().max_frame_work_units);
    }
}

pub fn sync_budget_metrics(lua: &Lua, buf: &Arc<Mutex<CanvasBuffer>>, elapsed_ms: f64) {
    let spent = get_or_default_budget(lua)
        .lock()
        .map(|g| g.spent)
        .unwrap_or(0);
    if let Ok(mut cb) = buf.lock() {
        cb.render_metrics.work_units = spent;
        if cb.render_metrics.ms_cpu <= 0.0 {
            cb.render_metrics.ms_cpu = elapsed_ms;
        }
    }
}

pub fn metrics_to_table(lua: &Lua, m: &CanvasRenderMetrics) -> LuaResult<Table> {
    let t = lua.create_table()?;
    t.set("ms_cpu", m.ms_cpu)?;
    t.set("work_units", m.work_units)?;
    t.set("scale", m.scale)?;
    t.set("quality", m.quality.as_str())?;
    t.set("bytes_cold", m.bytes_cold)?;
    t.set("bytes_diff", m.bytes_diff)?;
    t.set("cells_changed", m.cells_changed)?;
    t.set("mean_luma", m.mean_luma)?;
    t.set("suppressed_flashes", m.suppressed_flashes)?;
    t.set("flash_scale", m.flash_scale)?;
    Ok(t)
}

fn read_vec2_arg(val: &Value, ctx: &str) -> LuaResult<Vec2> {
    match val {
        Value::UserData(ud) => Ok(ud.borrow::<LuaVec2>()?.0),
        Value::Table(t) => {
            let x = t
                .get::<Option<f32>>("x")?
                .or_else(|| t.get::<Option<f32>>(1).ok().flatten())
                .ok_or_else(|| mlua::Error::runtime(format!("{ctx}: missing x / [1]")))?;
            let y = t
                .get::<Option<f32>>("y")?
                .or_else(|| t.get::<Option<f32>>(2).ok().flatten())
                .ok_or_else(|| mlua::Error::runtime(format!("{ctx}: missing y / [2]")))?;
            Ok(Vec2::new(finite_f32(x, ctx)?, finite_f32(y, ctx)?))
        }
        _ => Err(mlua::Error::runtime(format!(
            "{ctx}: expected vec2 or {{x, y}}"
        ))),
    }
}

fn read_point_list(tbl: &Table, ctx: &str) -> LuaResult<Vec<Vec2>> {
    let mut pts = Vec::new();
    for v in tbl.sequence_values::<Value>() {
        pts.push(read_vec2_arg(&v?, ctx)?);
    }
    Ok(pts)
}

fn read_ramp_arg(val: &Value) -> LuaResult<ColorRamp> {
    match val {
        Value::UserData(ud) => Ok(ud.borrow::<LuaColorRamp>()?.0.clone()),
        Value::Table(tbl) => {
            let mut stops = Vec::new();
            let raw_vals: Vec<Value> = tbl.sequence_values::<Value>().collect::<LuaResult<_>>()?;
            if raw_vals.is_empty() {
                return Err(mlua::Error::runtime("ramp requires at least one stop"));
            }
            for (idx, item) in raw_vals.iter().enumerate() {
                match item {
                    Value::Table(st) => {
                        if let Some(t) = st
                            .get::<Option<f32>>("t")?
                            .or_else(|| st.get::<Option<f32>>(1).ok().flatten())
                        {
                            let c_val = st
                                .get::<Option<Value>>("color")?
                                .or_else(|| st.get::<Option<Value>>(2).ok().flatten())
                                .ok_or_else(|| {
                                    mlua::Error::runtime("ramp stop missing 'color' / [2]")
                                })?;
                            stops.push((finite_f32(t, "ramp.t")?, parse_render_color(&c_val)?));
                        } else {
                            let c = parse_render_color(item)?;
                            let t = if raw_vals.len() <= 1 {
                                0.0
                            } else {
                                idx as f32 / (raw_vals.len() - 1) as f32
                            };
                            stops.push((t, c));
                        }
                    }
                    _ => {
                        let c = parse_render_color(item)?;
                        let t = if raw_vals.len() <= 1 {
                            0.0
                        } else {
                            idx as f32 / (raw_vals.len() - 1) as f32
                        };
                        stops.push((t, c));
                    }
                }
            }
            ColorRamp::new(stops).map_err(mlua::Error::runtime)
        }
        _ => Err(mlua::Error::runtime(
            "Expected egotop.color.ramp(...) or list of color stops",
        )),
    }
}

fn parse_blend_opt(opts: Option<&Table>) -> LuaResult<BlendMode> {
    let Some(t) = opts else {
        return Ok(BlendMode::Alpha);
    };
    if let Some(s) = t.get::<Option<String>>("blend")? {
        BlendMode::parse(&s).map_err(mlua::Error::runtime)
    } else {
        Ok(BlendMode::Alpha)
    }
}

fn apply_encoder_opts(base: &EncoderOptions, t: &Table) -> LuaResult<EncoderOptions> {
    let mut o = base.clone();
    if let Some(m) = t.get::<Option<String>>("mode")? {
        o.mode = EncodeMode::parse(&m).map_err(mlua::Error::runtime)?;
        if o.mode == EncodeMode::Octant {
            o.octant_enabled = true;
        }
    }
    if let Some(c) = t.get::<Option<String>>("color_mode")? {
        o.color_mode = ColorMode::parse(&c).map_err(mlua::Error::runtime)?;
    }
    if let Some(d) = t.get::<Option<String>>("dither")? {
        o.dither = DitherMode::parse(&d).map_err(mlua::Error::runtime)?;
    }
    if let Some(ds) = t.get::<Option<f32>>("dither_strength")? {
        o.dither_strength = finite_f32(ds, "encoder.dither_strength")?.clamp(0.0, 1.0);
    }
    if let Some(ca) = t.get::<Option<f32>>("cell_aspect")? {
        o.cell_aspect = finite_f32(ca, "encoder.cell_aspect")?.clamp(0.2, 1.0);
    }
    if let Some(exp) = t.get::<Option<f32>>("exposure")? {
        o.exposure = finite_f32(exp, "encoder.exposure")?.clamp(0.0, 16.0);
    }
    if let Some(h) = t.get::<Option<f32>>("hysteresis")? {
        o.hysteresis = finite_f32(h, "encoder.hysteresis")?.clamp(0.0, 0.5);
    }
    if let Some(et) = t.get::<Option<f32>>("edge_threshold")? {
        o.edge_threshold = finite_f32(et, "encoder.edge_threshold")?.clamp(0.01, 2.0);
    }
    if let Some(gs) = t.get::<Option<String>>("glyph_set")? {
        o.glyph_set = GlyphSet::parse(&gs).map_err(mlua::Error::runtime)?;
    }
    if let Some(ramp) = t.get::<Option<String>>("luma_ramp")?
        && !ramp.is_empty()
    {
        o.luma_ramp = ramp;
    }
    if let Some(he) = t.get::<Option<bool>>("hybrid_edges")? {
        o.hybrid_edges = he;
    }
    if let Some(oct) = t.get::<Option<bool>>("octant")? {
        o.octant_enabled = oct;
    }
    if let Some(bt) = t.get::<Option<f32>>("braille_threshold")? {
        o.braille_threshold = finite_f32(bt, "encoder.braille_threshold")?.clamp(0.0, 1.0);
    }
    Ok(o)
}

fn is_point_arg(val: &Value) -> bool {
    match val {
        Value::UserData(ud) => ud.is::<LuaVec2>(),
        Value::Table(t) => {
            (t.contains_key("x").unwrap_or(false) && t.contains_key("y").unwrap_or(false))
                || (!t.contains_key(3).unwrap_or(false)
                    && !t.contains_key("r").unwrap_or(false)
                    && !t.contains_key("linear").unwrap_or(false)
                    && t.contains_key(1).unwrap_or(false)
                    && t.contains_key(2).unwrap_or(false))
        }
        _ => false,
    }
}

fn surface_dims_for_canvas(
    cw: u16,
    ch: u16,
    mode_str: Option<&str>,
    scale: f32,
) -> Result<(u32, u32), String> {
    let mode = if let Some(m) = mode_str {
        EncodeMode::parse(m)?
    } else {
        EncodeMode::HalfBlock
    };
    let (sw, sh) = mode.subcell_dims();
    let sc = scale.clamp(0.25, 2.0);
    let pw = ((cw as f32 * sw as f32 * sc).round() as u32).max(1);
    let ph = ((ch as f32 * sh as f32 * sc).round() as u32).max(1);
    Ok((pw, ph))
}

impl UserData for LuaSurface {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("width", |_, this| Ok(this.0.lock().unwrap().width));
        fields.add_field_method_get("height", |_, this| Ok(this.0.lock().unwrap().height));
        fields.add_field_method_get("scale", |_, this| Ok(this.0.lock().unwrap().scale));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("size", |_, this, ()| {
            let s = this.0.lock().unwrap();
            Ok((s.width, s.height))
        });
        methods.add_method("memory_bytes", |_, this, ()| {
            Ok(this.0.lock().unwrap().memory_bytes())
        });
        methods.add_method("clear", |_, this, col: Option<Value>| {
            let c = match col {
                Some(v) => parse_render_color(&v)?,
                None => Rgba::TRANSPARENT,
            };
            this.0.lock().unwrap().clear(c);
            Ok(())
        });
        methods.add_method("resize", |_, this, (w, h): (u32, u32)| {
            this.0
                .lock()
                .unwrap()
                .resize(w, h)
                .map_err(mlua::Error::runtime)
        });
        methods.add_method(
            "resize_for",
            |_, this, (canvas_or_w, mode_or_h, scale): (Value, Option<Value>, Option<f32>)| {
                let (w, h) = match canvas_or_w {
                    Value::UserData(ud) => {
                        let ch = ud.borrow::<LuaCanvasHandle>()?;
                        let b = ch.buffer_arc();
                        let guard = b.lock().unwrap();
                        let mode_s = match mode_or_h {
                            Some(Value::String(st)) => Some(st.to_str()?.to_string()),
                            _ => None,
                        };
                        let sc = scale.unwrap_or_else(|| this.0.lock().unwrap().scale);
                        surface_dims_for_canvas(guard.width, guard.height, mode_s.as_deref(), sc)
                            .map_err(mlua::Error::runtime)?
                    }
                    Value::Integer(wi) => {
                        let hi = match mode_or_h {
                            Some(Value::Integer(h)) => h as u32,
                            Some(Value::Number(h)) => h as u32,
                            _ => {
                                return Err(mlua::Error::runtime(
                                    "resize_for(w, h): missing height",
                                ));
                            }
                        };
                        (wi.max(1) as u32, hi.max(1))
                    }
                    Value::Number(wn) => {
                        let hi = match mode_or_h {
                            Some(Value::Integer(h)) => h as u32,
                            Some(Value::Number(h)) => h as u32,
                            _ => {
                                return Err(mlua::Error::runtime(
                                    "resize_for(w, h): missing height",
                                ));
                            }
                        };
                        (wn.max(1.0) as u32, hi.max(1))
                    }
                    _ => {
                        return Err(mlua::Error::runtime(
                            "resize_for expected (canvas, mode?, scale?) or (w, h)",
                        ));
                    }
                };
                let mut s = this.0.lock().unwrap();
                if let Some(sc) = scale
                    && sc.is_finite()
                {
                    s.scale = sc.clamp(0.25, 2.0);
                }
                s.resize(w, h).map_err(mlua::Error::runtime)
            },
        );
        methods.add_method("swap", |_, this, other: Option<LuaSurface>| {
            if let Some(other_s) = other {
                if Arc::ptr_eq(&this.0, &other_s.0) {
                    return Ok(());
                }
                let mut a = this.0.lock().unwrap();
                let mut b = other_s.0.lock().unwrap();
                if a.width != b.width || a.height != b.height {
                    return Err(mlua::Error::runtime(
                        "surface:swap(other): surfaces must share dimensions",
                    ));
                }
                std::mem::swap(&mut a.rgba, &mut b.rgba);
                std::mem::swap(&mut a.depth, &mut b.depth);
                std::mem::swap(&mut a.normal, &mut b.normal);
                std::mem::swap(&mut a.emissive, &mut b.emissive);
                std::mem::swap(&mut a.id, &mut b.id);
                std::mem::swap(&mut a.custom, &mut b.custom);
                Ok(())
            } else {
                this.0
                    .lock()
                    .unwrap()
                    .swap_ping_pong()
                    .map_err(mlua::Error::runtime)
            }
        });
        methods.add_method("ping_pong", |_, this, ()| {
            this.0
                .lock()
                .unwrap()
                .swap_ping_pong()
                .map_err(mlua::Error::runtime)
        });
        methods.add_method("sample_bilinear", |_, this, (u, v): (f32, f32)| {
            let c = this.0.lock().unwrap().sample_bilinear(
                finite_f32(u, "sample_bilinear.u")?,
                finite_f32(v, "sample_bilinear.v")?,
            );
            Ok(LuaVec4(Vec4::new(c.r, c.g, c.b, c.a)))
        });
        methods.add_method("get_pixel", |_, this, (x, y): (i32, i32)| {
            let c = this.0.lock().unwrap().get_pixel(x, y);
            Ok(LuaVec4(Vec4::new(c.r, c.g, c.b, c.a)))
        });
        methods.add_method(
            "composite",
            |lua, this, (src, opts): (LuaSurface, Option<Table>)| {
                let blend = parse_blend_opt(opts.as_ref())?;
                let opacity = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("opacity").ok().flatten())
                    .unwrap_or(1.0);
                let x = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<i32>>("x").ok().flatten())
                    .unwrap_or(0);
                let y = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<i32>>("y").ok().flatten())
                    .unwrap_or(0);
                let w = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<i32>>("w").ok().flatten())
                    .unwrap_or(0);
                let h = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<i32>>("h").ok().flatten())
                    .unwrap_or(0);

                if Arc::ptr_eq(&this.0, &src.0) {
                    return Err(mlua::Error::runtime(
                        "surface:composite: cannot composite a surface onto itself",
                    ));
                }
                let budget_arc = get_or_default_budget(lua);
                let mut b = budget_arc.lock().unwrap();
                let src_g = src.0.lock().unwrap();
                let mut dst_g = this.0.lock().unwrap();
                dst_g
                    .composite(&src_g, blend, opacity, x, y, w, h, Some(&mut b))
                    .map_err(mlua::Error::runtime)
            },
        );
        methods.add_method(
            "push_clip",
            |_, this, (x, y, w, h): (i32, i32, i32, i32)| {
                this.0.lock().unwrap().push_clip(x, y, w, h);
                Ok(())
            },
        );
        methods.add_method("pop_clip", |_, this, ()| {
            Ok(this.0.lock().unwrap().pop_clip())
        });
        methods.add_method(
            "point",
            |_, this, (x, y, col, radius, opts): (f32, f32, Value, Option<f32>, Option<Table>)| {
                let c = parse_render_color(&col)?;
                let rad = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("radius").ok().flatten())
                    .or(radius)
                    .unwrap_or(1.0);
                let soft = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("softness").ok().flatten())
                    .unwrap_or(1.0);
                let blend = parse_blend_opt(opts.as_ref())?;
                this.0.lock().unwrap().draw_point(
                    finite_f32(x, "point.x")?,
                    finite_f32(y, "point.y")?,
                    finite_f32(rad, "point.radius")?,
                    c,
                    finite_f32(soft, "point.softness")?,
                    blend,
                );
                Ok(())
            },
        );
        methods.add_method(
            "line",
            |_,
             this,
             (x0, y0, x1, y1, col, width, opts): (
                f32,
                f32,
                f32,
                f32,
                Value,
                Option<f32>,
                Option<Table>,
            )| {
                let c = parse_render_color(&col)?;
                let w = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<f32>>("width").ok().flatten())
                    .or(width)
                    .unwrap_or(1.0);
                let blend = parse_blend_opt(opts.as_ref())?;
                this.0.lock().unwrap().draw_line(
                    finite_f32(x0, "line.x0")?,
                    finite_f32(y0, "line.y0")?,
                    finite_f32(x1, "line.x1")?,
                    finite_f32(y1, "line.y1")?,
                    finite_f32(w, "line.width")?,
                    c,
                    blend,
                );
                Ok(())
            },
        );
        methods.add_method(
            "polyline",
            |_, this, (pts_tbl, col, widths_or_w, opts): (Table, Value, Option<Value>, Option<Table>)| {
                let pts = read_point_list(&pts_tbl, "polyline.pts")?;
                let c = parse_render_color(&col)?;
                let mut widths = Vec::new();
                let mut def_w = 1.0f32;
                if let Some(wv) = widths_or_w {
                    match wv {
                        Value::Number(n) => def_w = finite_f32(n as f32, "polyline.width")?,
                        Value::Integer(i) => def_w = i as f32,
                        Value::Table(wt) => {
                            for w_val in wt.sequence_values::<f32>() {
                                widths.push(finite_f32(w_val?, "polyline.widths")?);
                            }
                        }
                        _ => {}
                    }
                }
                let closed = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<bool>>("closed").ok().flatten())
                    .unwrap_or(false);
                let blend = parse_blend_opt(opts.as_ref())?;
                this.0
                    .lock()
                    .unwrap()
                    .draw_polyline(&pts, &widths, def_w, c, closed, blend);
                Ok(())
            },
        );
        methods.add_method(
            "polygon",
            |_, this, (pts_tbl, col, opts): (Table, Value, Option<Table>)| {
                let pts = read_point_list(&pts_tbl, "polygon.pts")?;
                let c = parse_render_color(&col)?;
                let blend = parse_blend_opt(opts.as_ref())?;
                this.0.lock().unwrap().draw_polygon_fill(&pts, c, blend);
                Ok(())
            },
        );
        methods.add_method("bezier", |_, this, args: MultiValue| {
            let vec: Vec<Value> = args.into_iter().collect();
            if vec.len() < 4 {
                return Err(mlua::Error::runtime(
                    "surface:bezier expected (p0, p1, p2, [p3], col, width_or_opts?, opts?)",
                ));
            }
            let p0 = read_vec2_arg(&vec[0], "bezier.p0")?;
            let p1 = read_vec2_arg(&vec[1], "bezier.p1")?;
            let p2 = read_vec2_arg(&vec[2], "bezier.p2")?;
            let (p3, col_idx) = if is_point_arg(&vec[3]) {
                if vec.len() < 5 {
                    return Err(mlua::Error::runtime("surface:bezier cubic missing color"));
                }
                (Some(read_vec2_arg(&vec[3], "bezier.p3")?), 4usize)
            } else {
                (None, 3usize)
            };
            let col = parse_render_color(&vec[col_idx])?;
            let mut w0 = 1.0f32;
            let mut w1 = 1.0f32;
            let mut steps = 24usize;
            let mut blend = BlendMode::Alpha;

            for opt_val in vec.iter().skip(col_idx + 1) {
                match opt_val {
                    Value::Number(n) => {
                        let w = finite_f32(*n as f32, "bezier.width")?;
                        w0 = w;
                        w1 = w;
                    }
                    Value::Integer(i) => {
                        w0 = *i as f32;
                        w1 = *i as f32;
                    }
                    Value::Table(t) => {
                        if let Some(w) = t.get::<Option<f32>>("width")? {
                            let fw = finite_f32(w, "bezier.width")?;
                            w0 = fw;
                            w1 = fw;
                        }
                        if let Some(sw0) = t.get::<Option<f32>>("w0")? {
                            w0 = finite_f32(sw0, "bezier.w0")?;
                        }
                        if let Some(sw1) = t.get::<Option<f32>>("w1")? {
                            w1 = finite_f32(sw1, "bezier.w1")?;
                        }
                        if let Some(st) = t.get::<Option<usize>>("steps")? {
                            steps = st;
                        }
                        if let Some(bs) = t.get::<Option<String>>("blend")? {
                            blend = BlendMode::parse(&bs).map_err(mlua::Error::runtime)?;
                        }
                    }
                    _ => {}
                }
            }

            this.0
                .lock()
                .unwrap()
                .draw_bezier(p0, p1, p2, p3, w0, w1, steps, col, blend);
            Ok(())
        });
        methods.add_method(
            "circle",
            |_, this, (cx, cy, r, col, opts): (f32, f32, f32, Value, Option<Table>)| {
                let c = parse_render_color(&col)?;
                let fill = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<bool>>("fill").ok().flatten())
                    .unwrap_or(true);
                let stroke_w = opts
                    .as_ref()
                    .and_then(|t| {
                        t.get::<Option<f32>>("width")
                            .ok()
                            .flatten()
                            .or_else(|| t.get::<Option<f32>>("stroke_w").ok().flatten())
                    })
                    .unwrap_or(1.0);
                let blend = parse_blend_opt(opts.as_ref())?;
                this.0.lock().unwrap().draw_circle(
                    finite_f32(cx, "circle.cx")?,
                    finite_f32(cy, "circle.cy")?,
                    finite_f32(r, "circle.r")?,
                    fill,
                    finite_f32(stroke_w, "circle.width")?,
                    c,
                    blend,
                );
                Ok(())
            },
        );
        methods.add_method(
            "rect",
            |_, this, (x, y, w, h, col, opts): (f32, f32, f32, f32, Value, Option<Table>)| {
                let c = parse_render_color(&col)?;
                let fill = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<bool>>("fill").ok().flatten())
                    .unwrap_or(true);
                let stroke_w = opts
                    .as_ref()
                    .and_then(|t| {
                        t.get::<Option<f32>>("width")
                            .ok()
                            .flatten()
                            .or_else(|| t.get::<Option<f32>>("stroke_w").ok().flatten())
                    })
                    .unwrap_or(1.0);
                let blend = parse_blend_opt(opts.as_ref())?;
                this.0.lock().unwrap().draw_rect(
                    finite_f32(x, "rect.x")?,
                    finite_f32(y, "rect.y")?,
                    finite_f32(w, "rect.w")?,
                    finite_f32(h, "rect.h")?,
                    fill,
                    finite_f32(stroke_w, "rect.width")?,
                    c,
                    blend,
                );
                Ok(())
            },
        );
        methods.add_method(
            "gradient",
            |_, this, (kind_or_opts, ramp_val, opts_opt): (Value, Value, Option<Table>)| {
                let ramp = read_ramp_arg(&ramp_val)?;
                let (kind_name, cfg_tbl) = match &kind_or_opts {
                    Value::String(s) => (s.to_str()?.to_string(), opts_opt),
                    Value::Table(t) => (
                        t.get::<Option<String>>("kind")?
                            .unwrap_or_else(|| "linear".to_string()),
                        Some(t.clone()),
                    ),
                    _ => {
                        return Err(mlua::Error::runtime(
                            "surface:gradient expected (kind, ramp, opts?)",
                        ));
                    }
                };
                let t_ref = cfg_tbl.as_ref();
                let kind = match kind_name.trim().to_ascii_lowercase().as_str() {
                    "linear" => {
                        let p0 = t_ref
                            .and_then(|t| t.get::<Option<Value>>("p0").ok().flatten())
                            .map(|v| read_vec2_arg(&v, "gradient.p0"))
                            .transpose()?
                            .unwrap_or(Vec2::new(0.0, 0.0));
                        let p1 = t_ref
                            .and_then(|t| t.get::<Option<Value>>("p1").ok().flatten())
                            .map(|v| read_vec2_arg(&v, "gradient.p1"))
                            .transpose()?
                            .unwrap_or(Vec2::new(0.0, 1.0));
                        GradientFillKind::Linear { p0, p1 }
                    }
                    "radial" => {
                        let center = t_ref
                            .and_then(|t| t.get::<Option<Value>>("center").ok().flatten())
                            .map(|v| read_vec2_arg(&v, "gradient.center"))
                            .transpose()?
                            .unwrap_or(Vec2::new(0.5, 0.5));
                        let radius = t_ref
                            .and_then(|t| t.get::<Option<f32>>("radius").ok().flatten())
                            .unwrap_or(0.5);
                        GradientFillKind::Radial { center, radius }
                    }
                    "conic" => {
                        let center = t_ref
                            .and_then(|t| t.get::<Option<Value>>("center").ok().flatten())
                            .map(|v| read_vec2_arg(&v, "gradient.center"))
                            .transpose()?
                            .unwrap_or(Vec2::new(0.5, 0.5));
                        let angle_offset = t_ref
                            .and_then(|t| t.get::<Option<f32>>("angle").ok().flatten())
                            .unwrap_or(0.0);
                        GradientFillKind::Conic {
                            center,
                            angle_offset,
                        }
                    }
                    other => {
                        return Err(mlua::Error::runtime(format!(
                            "Invalid gradient kind '{other}' (expected linear, radial, or conic)"
                        )));
                    }
                };
                let blend = parse_blend_opt(t_ref)?;
                let opacity = t_ref
                    .and_then(|t| t.get::<Option<f32>>("opacity").ok().flatten())
                    .unwrap_or(1.0);
                this.0
                    .lock()
                    .unwrap()
                    .fill_gradient(kind, &ramp, blend, opacity);
                Ok(())
            },
        );
        methods.add_method(
            "run",
            |lua, this, (kernel, uniforms_or_opts): (crate::lua::render_kernel::LuaKernel, Option<Table>)| {
                let mut u_map = HashMap::new();
                let mut f_map = HashMap::new();
                let mut src_surf: Option<LuaSurface> = None;
                if let Some(t) = uniforms_or_opts.as_ref() {
                    src_surf = t
                        .get::<Option<LuaSurface>>("source")?
                        .or_else(|| t.get::<Option<LuaSurface>>("surface").ok().flatten());
                    let (u, f) = crate::lua::render_kernel::parse_uniforms_and_fields(t)?;
                    u_map = u;
                    f_map = f;
                }
                let bound = kernel
                    .0
                    .bind_uniforms(&u_map)
                    .map_err(mlua::Error::runtime)?;
                let mut snaps = HashMap::new();
                for (name, fld) in f_map {
                    snaps.insert(name, fld.0.lock().unwrap().snapshot());
                }
                let bound_f = kernel
                    .0
                    .bind_fields(&snaps)
                    .map_err(mlua::Error::runtime)?;
                let budget_arc = get_or_default_budget(lua);
                let mut budget_g = budget_arc.lock().unwrap();

                if let Some(src) = src_surf {
                    if Arc::ptr_eq(&this.0, &src.0) {
                        let mut dst_g = this.0.lock().unwrap();
                        kernel
                            .0
                            .run_on_surface(&mut dst_g, &bound, &bound_f, None, Some(&mut budget_g))
                            .map_err(mlua::Error::runtime)
                    } else {
                        let src_g = src.0.lock().unwrap();
                        let mut dst_g = this.0.lock().unwrap();
                        kernel
                            .0
                            .run_on_surface(&mut dst_g, &bound, &bound_f, Some(&src_g), Some(&mut budget_g))
                            .map_err(mlua::Error::runtime)
                    }
                } else {
                    let mut dst_g = this.0.lock().unwrap();
                    kernel
                        .0
                        .run_on_surface(&mut dst_g, &bound, &bound_f, None, Some(&mut budget_g))
                        .map_err(mlua::Error::runtime)
                }
            },
        );
        methods.add_method(
            "points",
            |lua, this, (pts, opts): (crate::lua::render_sim::LuaPoints, Option<Table>)| {
                let render_opts = crate::lua::render_sim::parse_points_render_opts(opts.as_ref())?;
                let budget_arc = get_or_default_budget(lua);
                let mut budget_g = budget_arc.lock().unwrap();
                let pts_g = pts.0.lock().unwrap();
                let mut surf_g = this.0.lock().unwrap();
                pts_g
                    .render_to_surface(&mut surf_g, render_opts, Some(&mut budget_g))
                    .map_err(mlua::Error::runtime)
            },
        );
        methods.add_method("blur", |lua, this, arg: Option<Value>| {
            let radius = match arg {
                Some(Value::Number(n)) => finite_f32(n as f32, "surface:blur.radius")?,
                Some(Value::Integer(i)) => i as f32,
                Some(Value::Table(t)) => finite_f32(
                    t.get::<Option<f32>>("radius")?.unwrap_or(2.0),
                    "blur.radius",
                )?,
                None | Some(Value::Nil) => 2.0,
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "surface:blur: expected number or table, got {}",
                        other.type_name()
                    )));
                }
            };
            let budget_arc = get_or_default_budget(lua);
            let mut budget_g = budget_arc.lock().unwrap();
            let mut surf_g = this.0.lock().unwrap();
            blur(&mut surf_g, radius, Some(&mut budget_g)).map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
        methods.add_method("bloom", |lua, this, opts: Option<Table>| {
            let threshold = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("threshold").ok().flatten())
                    .unwrap_or(0.85),
                "bloom.threshold",
            )?;
            let knee = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("knee").ok().flatten())
                    .unwrap_or(0.25),
                "bloom.knee",
            )?;
            let intensity = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("intensity").ok().flatten())
                    .unwrap_or(0.8),
                "bloom.intensity",
            )?;
            let radius = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("radius").ok().flatten())
                    .unwrap_or(6.0),
                "bloom.radius",
            )?;
            let budget_arc = get_or_default_budget(lua);
            let mut budget_g = budget_arc.lock().unwrap();
            let mut surf_g = this.0.lock().unwrap();
            bloom(
                &mut surf_g,
                threshold,
                knee,
                intensity,
                radius,
                Some(&mut budget_g),
            )
            .map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
        methods.add_method(
            "tone_map",
            |lua, this, (arg, exp_opt, wp_opt): (Option<Value>, Option<f32>, Option<f32>)| {
                let mut mode = ToneMapMode::Aces;
                let mut exposure = exp_opt.unwrap_or(1.0);
                let mut white_point = wp_opt.unwrap_or(1.0);
                match arg {
                    Some(Value::String(s)) => {
                        mode = ToneMapMode::parse(&s.to_str()?).map_err(mlua::Error::runtime)?;
                    }
                    Some(Value::Table(t)) => {
                        if let Some(ms) = t.get::<Option<String>>("mode")? {
                            mode = ToneMapMode::parse(&ms).map_err(mlua::Error::runtime)?;
                        }
                        if let Some(e) = t.get::<Option<f32>>("exposure")? {
                            exposure = e;
                        }
                        if let Some(w) = t.get::<Option<f32>>("white_point")? {
                            white_point = w;
                        }
                    }
                    None | Some(Value::Nil) => {}
                    Some(other) => {
                        return Err(mlua::Error::runtime(format!(
                            "surface:tone_map: expected mode string or table, got {}",
                            other.type_name()
                        )));
                    }
                }
                tone_map(
                    &mut this.0.lock().unwrap(),
                    mode,
                    finite_f32(exposure, "tone_map.exposure")?,
                    finite_f32(white_point, "tone_map.white_point")?,
                );
                lua.pack(this.clone())
            },
        );
        methods.add_method("color_grade", |lua, this, opts: Table| {
            let mut cg = ColorGradeOpts::default();
            if let Some(v) = opts.get::<Option<f32>>("contrast")? {
                cg.contrast = finite_f32(v, "color_grade.contrast")?;
            }
            if let Some(v) = opts.get::<Option<f32>>("gamma")? {
                cg.gamma = finite_f32(v, "color_grade.gamma")?;
            }
            if let Some(v) = opts.get::<Option<f32>>("saturation")? {
                cg.saturation = finite_f32(v, "color_grade.saturation")?;
            }
            if let Some(v) = opts.get::<Option<f32>>("exposure")? {
                cg.exposure = finite_f32(v, "color_grade.exposure")?;
            }
            if let Some(lt) = opts.get::<Option<Table>>("lift")? {
                for (i, ch) in cg.lift.iter_mut().enumerate() {
                    if let Some(v) = lt.get::<Option<f32>>(i + 1)? {
                        *ch = finite_f32(v, "color_grade.lift")?;
                    }
                }
            }
            if let Some(gn) = opts.get::<Option<Table>>("gain")? {
                for (i, ch) in cg.gain.iter_mut().enumerate() {
                    if let Some(v) = gn.get::<Option<f32>>(i + 1)? {
                        *ch = finite_f32(v, "color_grade.gain")?;
                    }
                }
            }
            if let Some(lut_t) = opts.get::<Option<Table>>("lut")? {
                let mut rows = Vec::new();
                for v in lut_t.sequence_values::<Value>() {
                    match v? {
                        Value::Number(n) => {
                            let f = finite_f32(n as f32, "color_grade.lut")?;
                            rows.push([f, f, f]);
                        }
                        Value::Table(rt) => {
                            let r = finite_f32(rt.get::<f32>(1)?, "lut.r")?;
                            let g = finite_f32(rt.get::<f32>(2)?, "lut.g")?;
                            let b = finite_f32(rt.get::<f32>(3)?, "lut.b")?;
                            rows.push([r, g, b]);
                        }
                        other => {
                            return Err(mlua::Error::runtime(format!(
                                "color_grade.lut: expected number or {{r,g,b}}, got {}",
                                other.type_name()
                            )));
                        }
                    }
                }
                cg.lut_1d = Some(rows);
            }
            color_grade(&mut this.0.lock().unwrap(), &cg);
            lua.pack(this.clone())
        });
        methods.add_method(
            "dither",
            |lua, this, (arg, levels_opt, strength_opt): (Option<Value>, Option<u32>, Option<f32>)| {
                let mut mode = PostDitherMode::Bayer;
                let mut levels = levels_opt.unwrap_or(16);
                let mut strength = strength_opt.unwrap_or(1.0);
                match arg {
                    Some(Value::String(s)) => {
                        mode = PostDitherMode::parse(&s.to_str()?).map_err(mlua::Error::runtime)?;
                    }
                    Some(Value::Table(t)) => {
                        if let Some(ms) = t.get::<Option<String>>("mode")? {
                            mode = PostDitherMode::parse(&ms).map_err(mlua::Error::runtime)?;
                        }
                        if let Some(lv) = t.get::<Option<u32>>("levels")? {
                            levels = lv;
                        }
                        if let Some(st) = t.get::<Option<f32>>("strength")? {
                            strength = st;
                        }
                    }
                    None | Some(Value::Nil) => {}
                    Some(other) => {
                        return Err(mlua::Error::runtime(format!(
                            "surface:dither: expected mode string or table, got {}",
                            other.type_name()
                        )));
                    }
                }
                dither(
                    &mut this.0.lock().unwrap(),
                    mode,
                    levels,
                    finite_f32(strength, "dither.strength")?,
                );
                lua.pack(this.clone())
            },
        );
        methods.add_method("sobel", |lua, this, opts: Option<Table>| {
            let source = match opts
                .as_ref()
                .and_then(|t| t.get::<Option<String>>("source").ok().flatten())
            {
                Some(s) => EdgeSource::parse(&s).map_err(mlua::Error::runtime)?,
                None => EdgeSource::Color,
            };
            let threshold = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("threshold").ok().flatten())
                    .unwrap_or(0.15),
                "sobel.threshold",
            )?;
            let edge_color = match opts
                .as_ref()
                .and_then(|t| t.get::<Option<Value>>("color").ok().flatten())
            {
                Some(v) if !matches!(v, Value::Nil) => parse_render_color(&v)?,
                _ => Rgba::WHITE,
            };
            let bg_keep = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("bg_keep").ok().flatten())
                    .unwrap_or(0.0),
                "sobel.bg_keep",
            )?;
            let budget_arc = get_or_default_budget(lua);
            let mut budget_g = budget_arc.lock().unwrap();
            let mut surf_g = this.0.lock().unwrap();
            sobel(
                &mut surf_g,
                source,
                threshold,
                edge_color,
                bg_keep,
                Some(&mut budget_g),
            )
            .map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
        methods.add_method("dog", |lua, this, opts: Option<Table>| {
            let ra = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("radius_a").ok().flatten())
                    .unwrap_or(1.0),
                "dog.radius_a",
            )?;
            let rb = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("radius_b").ok().flatten())
                    .unwrap_or(2.5),
                "dog.radius_b",
            )?;
            let sensitivity = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("sensitivity").ok().flatten())
                    .unwrap_or(6.0),
                "dog.sensitivity",
            )?;
            let threshold = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("threshold").ok().flatten())
                    .unwrap_or(0.12),
                "dog.threshold",
            )?;
            let edge_color = match opts
                .as_ref()
                .and_then(|t| t.get::<Option<Value>>("color").ok().flatten())
            {
                Some(v) if !matches!(v, Value::Nil) => parse_render_color(&v)?,
                _ => Rgba::WHITE,
            };
            let bg_keep = finite_f32(
                opts.as_ref()
                    .and_then(|t| t.get::<Option<f32>>("bg_keep").ok().flatten())
                    .unwrap_or(0.0),
                "dog.bg_keep",
            )?;
            let budget_arc = get_or_default_budget(lua);
            let mut budget_g = budget_arc.lock().unwrap();
            let mut surf_g = this.0.lock().unwrap();
            dog(
                &mut surf_g,
                ra,
                rb,
                sensitivity,
                threshold,
                edge_color,
                bg_keep,
                Some(&mut budget_g),
            )
            .map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
        methods.add_method(
            "vignette",
            |lua, this, (arg, rad_opt, soft_opt): (Option<Value>, Option<f32>, Option<f32>)| {
                let mut strength = 0.45;
                let mut radius = rad_opt.unwrap_or(0.72);
                let mut softness = soft_opt.unwrap_or(0.4);
                match arg {
                    Some(Value::Number(n)) => strength = n as f32,
                    Some(Value::Integer(i)) => strength = i as f32,
                    Some(Value::Table(t)) => {
                        if let Some(s) = t.get::<Option<f32>>("strength")? {
                            strength = s;
                        }
                        if let Some(r) = t.get::<Option<f32>>("radius")? {
                            radius = r;
                        }
                        if let Some(sf) = t.get::<Option<f32>>("softness")? {
                            softness = sf;
                        }
                    }
                    None | Some(Value::Nil) => {}
                    Some(other) => {
                        return Err(mlua::Error::runtime(format!(
                            "surface:vignette: expected number or table, got {}",
                            other.type_name()
                        )));
                    }
                }
                vignette(
                    &mut this.0.lock().unwrap(),
                    finite_f32(strength, "vignette.strength")?,
                    finite_f32(radius, "vignette.radius")?,
                    finite_f32(softness, "vignette.softness")?,
                );
                lua.pack(this.clone())
            },
        );
        methods.add_method(
            "chromatic_aberration",
            |lua, this, (arg, radial_opt): (Option<Value>, Option<bool>)| {
                let mut strength = 0.012;
                let mut radial = radial_opt.unwrap_or(true);
                match arg {
                    Some(Value::Number(n)) => strength = n as f32,
                    Some(Value::Integer(i)) => strength = i as f32,
                    Some(Value::Table(t)) => {
                        if let Some(s) = t.get::<Option<f32>>("strength")? {
                            strength = s;
                        }
                        if let Some(r) = t.get::<Option<bool>>("radial")? {
                            radial = r;
                        }
                    }
                    None | Some(Value::Nil) => {}
                    Some(other) => {
                        return Err(mlua::Error::runtime(format!(
                            "surface:chromatic_aberration: expected number or table, got {}",
                            other.type_name()
                        )));
                    }
                }
                let budget_arc = get_or_default_budget(lua);
                let mut budget_g = budget_arc.lock().unwrap();
                let mut surf_g = this.0.lock().unwrap();
                chromatic_aberration(
                    &mut surf_g,
                    finite_f32(strength, "chromatic_aberration.strength")?,
                    radial,
                    Some(&mut budget_g),
                )
                .map_err(mlua::Error::runtime)?;
                lua.pack(this.clone())
            },
        );
        methods.add_method("temporal_feedback", |lua, this, arg: Option<Value>| {
            let blend = match arg {
                Some(Value::Number(n)) => finite_f32(n as f32, "temporal_feedback.blend")?,
                Some(Value::Integer(i)) => i as f32,
                Some(Value::Table(t)) => finite_f32(
                    t.get::<Option<f32>>("blend")?.unwrap_or(0.65),
                    "temporal_feedback.blend",
                )?,
                None | Some(Value::Nil) => 0.65,
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "surface:temporal_feedback: expected number or table, got {}",
                        other.type_name()
                    )));
                }
            };
            temporal_feedback(&mut this.0.lock().unwrap(), blend).map_err(mlua::Error::runtime)?;
            lua.pack(this.clone())
        });
        methods.add_method(
            "present",
            |lua, this, (canvas, opts): (LuaCanvasHandle, Option<Table>)| {
                let cells_opt = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<LuaCellLayer>>("cells").ok().flatten());
                let enc_opt = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<LuaEncoder>>("encoder").ok().flatten());
                dispatch_present(
                    lua,
                    &canvas.buffer_arc(),
                    Some(this.clone()),
                    cells_opt,
                    enc_opt,
                    opts,
                )
            },
        );
    }
}

impl UserData for LuaCellLayer {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("width", |_, this| Ok(this.0.lock().unwrap().width));
        fields.add_field_method_get("height", |_, this| Ok(this.0.lock().unwrap().height));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("clear", |_, this, ()| {
            this.0.lock().unwrap().clear();
            Ok(())
        });
        methods.add_method("resize", |_, this, (w, h): (u16, u16)| {
            this.0.lock().unwrap().resize(w, h);
            Ok(())
        });
        methods.add_method("put", |_, this, tbl: Table| {
            let x = finite_f32(tbl.get::<f32>("x")?, "cells.put.x")?;
            let y = finite_f32(tbl.get::<f32>("y")?, "cells.put.y")?;
            let glyph_str = tbl
                .get::<Option<String>>("glyph")?
                .or_else(|| tbl.get::<Option<String>>("ch").ok().flatten())
                .unwrap_or_else(|| " ".to_string());
            let ch = glyph_str.chars().next().unwrap_or(' ');
            let fg = tbl
                .get::<Option<Value>>("fg")?
                .filter(|v| !matches!(v, Value::Nil))
                .map(|v| parse_render_color(&v))
                .transpose()?;
            let bg = tbl
                .get::<Option<Value>>("bg")?
                .filter(|v| !matches!(v, Value::Nil))
                .map(|v| parse_render_color(&v))
                .transpose()?;
            let z = finite_f32(tbl.get::<Option<f32>>("z")?.unwrap_or(0.0), "cells.put.z")?;
            let alpha = finite_f32(
                tbl.get::<Option<f32>>("alpha")?.unwrap_or(1.0),
                "cells.put.alpha",
            )?;
            let blend = tbl
                .get::<Option<String>>("blend")?
                .map(|s| CellBlend::parse(&s))
                .transpose()
                .map_err(mlua::Error::runtime)?
                .unwrap_or(CellBlend::Alpha);
            let punch_surface = tbl.get::<Option<bool>>("punch_surface")?.unwrap_or(false);
            this.0
                .lock()
                .unwrap()
                .put(x, y, ch, fg, bg, z, alpha, blend, punch_surface);
            Ok(())
        });
        methods.add_method("line", |_, this, tbl: Table| {
            let x0 = finite_f32(tbl.get::<f32>("x0")?, "cells.line.x0")?;
            let y0 = finite_f32(tbl.get::<f32>("y0")?, "cells.line.y0")?;
            let x1 = finite_f32(tbl.get::<f32>("x1")?, "cells.line.x1")?;
            let y1 = finite_f32(tbl.get::<f32>("y1")?, "cells.line.y1")?;
            let z = finite_f32(tbl.get::<Option<f32>>("z")?.unwrap_or(0.0), "cells.line.z")?;
            let alpha = finite_f32(
                tbl.get::<Option<f32>>("alpha")?.unwrap_or(1.0),
                "cells.line.alpha",
            )?;
            let fg = tbl
                .get::<Option<Value>>("fg")?
                .filter(|v| !matches!(v, Value::Nil))
                .map(|v| parse_render_color(&v))
                .transpose()?;
            let bg = tbl
                .get::<Option<Value>>("bg")?
                .filter(|v| !matches!(v, Value::Nil))
                .map(|v| parse_render_color(&v))
                .transpose()?;
            let blend = tbl
                .get::<Option<String>>("blend")?
                .map(|s| CellBlend::parse(&s))
                .transpose()
                .map_err(mlua::Error::runtime)?
                .unwrap_or(CellBlend::Alpha);
            let glyph_set = tbl
                .get::<Option<String>>("glyph_mode")?
                .or_else(|| tbl.get::<Option<String>>("glyph_set").ok().flatten())
                .map(|s| GlyphSet::parse(&s))
                .transpose()
                .map_err(mlua::Error::runtime)?
                .unwrap_or(GlyphSet::Box);
            let cell_aspect = tbl.get::<Option<f32>>("cell_aspect")?.unwrap_or(0.5);
            let punch_surface = tbl.get::<Option<bool>>("punch_surface")?.unwrap_or(false);
            this.0.lock().unwrap().line(
                x0,
                y0,
                x1,
                y1,
                fg,
                bg,
                z,
                alpha,
                blend,
                glyph_set,
                cell_aspect,
                punch_surface,
            );
            Ok(())
        });
        methods.add_method("splat", |_, this, args: MultiValue| {
            let v: Vec<Value> = args.into_iter().collect();
            if v.len() == 1
                && let Value::Table(t) = &v[0]
            {
                let x = finite_f32(t.get::<f32>("x")?, "cells.splat.x")?;
                let y = finite_f32(t.get::<f32>("y")?, "cells.splat.y")?;
                let radius = finite_f32(t.get::<f32>("radius")?, "cells.splat.radius")?;
                let ramp = t.get::<Option<String>>("ramp")?;
                let fg = parse_render_color(&t.get::<Value>("fg")?)?;
                let z = finite_f32(t.get::<Option<f32>>("z")?.unwrap_or(0.0), "cells.splat.z")?;
                let alpha = finite_f32(
                    t.get::<Option<f32>>("alpha")?.unwrap_or(1.0),
                    "cells.splat.alpha",
                )?;
                let blend = t
                    .get::<Option<String>>("blend")?
                    .map(|s| CellBlend::parse(&s))
                    .transpose()
                    .map_err(mlua::Error::runtime)?
                    .unwrap_or(CellBlend::Alpha);
                this.0
                    .lock()
                    .unwrap()
                    .splat(x, y, radius, ramp.as_deref(), fg, z, alpha, blend);
                return Ok(());
            }
            if v.len() < 5 {
                return Err(mlua::Error::runtime(
                    "cells:splat expected (x, y, radius, ramp, fg, opts?) or table",
                ));
            }
            let x = match v[0] {
                Value::Number(n) => n as f32,
                Value::Integer(i) => i as f32,
                _ => return Err(mlua::Error::runtime("cells:splat missing x")),
            };
            let y = match v[1] {
                Value::Number(n) => n as f32,
                Value::Integer(i) => i as f32,
                _ => return Err(mlua::Error::runtime("cells:splat missing y")),
            };
            let radius = match v[2] {
                Value::Number(n) => n as f32,
                Value::Integer(i) => i as f32,
                _ => return Err(mlua::Error::runtime("cells:splat missing radius")),
            };
            let ramp = match &v[3] {
                Value::String(s) => Some(s.to_str()?.to_string()),
                Value::Nil => None,
                _ => None,
            };
            let fg = parse_render_color(&v[4])?;
            let opts = v.get(5).and_then(|val| match val {
                Value::Table(t) => Some(t),
                _ => None,
            });
            let z = opts
                .and_then(|t| t.get::<Option<f32>>("z").ok().flatten())
                .unwrap_or(0.0);
            let alpha = opts
                .and_then(|t| t.get::<Option<f32>>("alpha").ok().flatten())
                .unwrap_or(1.0);
            let blend = opts
                .and_then(|t| t.get::<Option<String>>("blend").ok().flatten())
                .map(|s| CellBlend::parse(&s))
                .transpose()
                .map_err(mlua::Error::runtime)?
                .unwrap_or(CellBlend::Alpha);
            this.0
                .lock()
                .unwrap()
                .splat(x, y, radius, ramp.as_deref(), fg, z, alpha, blend);
            Ok(())
        });
        methods.add_method(
            "points",
            |_, this, (pts, opts): (crate::lua::render_sim::LuaPoints, Option<Table>)| {
                let coord_space = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<String>>("coord_space").ok().flatten())
                    .map(|s| crate::render::points::PointCoordSpace::parse(&s))
                    .transpose()
                    .map_err(mlua::Error::runtime)?
                    .unwrap_or(crate::render::points::PointCoordSpace::Uv);
                let blend = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<String>>("blend").ok().flatten())
                    .map(|s| CellBlend::parse(&s))
                    .transpose()
                    .map_err(mlua::Error::runtime)?
                    .unwrap_or(CellBlend::Alpha);
                let vel_glyphs = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<bool>>("velocity_glyphs").ok().flatten())
                    .unwrap_or(false);
                let glyph_set = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<String>>("glyph_set").ok().flatten())
                    .map(|s| GlyphSet::parse(&s))
                    .transpose()
                    .map_err(mlua::Error::runtime)?
                    .unwrap_or(GlyphSet::Box);
                let punch = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<bool>>("punch_surface").ok().flatten())
                    .unwrap_or(false);
                let pts_g = pts.0.lock().unwrap();
                let mut cells_g = this.0.lock().unwrap();
                pts_g.render_to_cells(
                    &mut cells_g,
                    coord_space,
                    blend,
                    vel_glyphs,
                    glyph_set,
                    punch,
                );
                Ok(())
            },
        );
        methods.add_method(
            "present",
            |lua, this, (canvas, opts): (LuaCanvasHandle, Option<Table>)| {
                dispatch_present(
                    lua,
                    &canvas.buffer_arc(),
                    None,
                    Some(this.clone()),
                    None,
                    opts,
                )
            },
        );
    }
}

impl UserData for LuaEncoder {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("mode", |_, this, ()| {
            Ok(this.0.lock().unwrap().opts.mode.label())
        });
        methods.add_method("set_mode", |_, this, raw: String| {
            let m = EncodeMode::parse(&raw).map_err(mlua::Error::runtime)?;
            let mut g = this.0.lock().unwrap();
            g.opts.mode = m;
            if m == EncodeMode::Octant {
                g.opts.octant_enabled = true;
            }
            Ok(())
        });
        methods.add_method("reset", |_, this, ()| {
            this.0.lock().unwrap().reset_history();
            Ok(())
        });
        methods.add_method(
            "encode",
            |lua, this, (src, canvas, opts): (LuaSurface, LuaCanvasHandle, Option<Table>)| {
                let cells_opt = opts
                    .as_ref()
                    .and_then(|t| t.get::<Option<LuaCellLayer>>("cells").ok().flatten());
                dispatch_present(
                    lua,
                    &canvas.buffer_arc(),
                    Some(src),
                    cells_opt,
                    Some(this.clone()),
                    opts,
                )
            },
        );
    }
}

/// Shared canvas commit handler invoked cleanly from `canvas:present`, `surface:present`,
/// `cells:present`, and `encoder:encode`.
pub fn present_to_canvas(
    lua: &Lua,
    buf: &Arc<Mutex<CanvasBuffer>>,
    source: Value,
    opts: Option<Table>,
) -> LuaResult<Table> {
    let mut surf_opt: Option<LuaSurface> = None;
    let mut cells_opt: Option<LuaCellLayer> = opts
        .as_ref()
        .and_then(|t| t.get::<Option<LuaCellLayer>>("cells").ok().flatten());
    let mut enc_opt: Option<LuaEncoder> = opts
        .as_ref()
        .and_then(|t| t.get::<Option<LuaEncoder>>("encoder").ok().flatten());
    let mut effective_opts = opts;

    match source {
        Value::UserData(ud) => {
            if let Ok(s) = ud.borrow::<LuaSurface>() {
                surf_opt = Some(s.clone());
            } else if let Ok(c) = ud.borrow::<LuaCellLayer>() {
                cells_opt = Some(c.clone());
            } else {
                return Err(mlua::Error::runtime(
                    "canvas:present expected Surface, CellLayer, or options table",
                ));
            }
        }
        Value::Table(t) => {
            if let Some(s) = t.get::<Option<LuaSurface>>("surface")? {
                surf_opt = Some(s);
            }
            if let Some(c) = t.get::<Option<LuaCellLayer>>("cells")? {
                cells_opt = Some(c);
            }
            if let Some(e) = t.get::<Option<LuaEncoder>>("encoder")? {
                enc_opt = Some(e);
            }
            if effective_opts.is_none() {
                effective_opts = Some(t);
            }
        }
        _ => {
            return Err(mlua::Error::runtime(
                "canvas:present expected Surface, CellLayer, or table",
            ));
        }
    }

    dispatch_present(lua, buf, surf_opt, cells_opt, enc_opt, effective_opts)
}

fn dispatch_present(
    lua: &Lua,
    buf: &Arc<Mutex<CanvasBuffer>>,
    surf_opt: Option<LuaSurface>,
    cells_opt: Option<LuaCellLayer>,
    enc_opt: Option<LuaEncoder>,
    opts: Option<Table>,
) -> LuaResult<Table> {
    let start = Instant::now();
    let budget_arc = get_or_default_budget(lua);
    let ps_arc = get_or_default_photosensitive(lua);
    let aq_arc = get_or_default_quality(lua);
    let time_secs = opts
        .as_ref()
        .and_then(|t| t.get::<Option<f64>>("time").ok().flatten())
        .unwrap_or_else(|| session_elapsed_secs(lua));

    let mut flash_scale = 1.0f32;
    let mut suppressed_flashes = 0u64;

    let metrics: EncodeMetrics = if let Some(surf_ud) = surf_opt {
        let surf_guard = surf_ud.0.lock().unwrap();
        let cand_luma = if surf_guard.rgba.is_empty() {
            0.0
        } else {
            let sum: f32 = surf_guard.rgba.iter().map(|c| c.luminance()).sum();
            sum / (surf_guard.rgba.len() as f32)
        };
        {
            let mut ps = ps_arc.lock().unwrap();
            let (fs, _) = ps.filter_frame_luma(time_secs, cand_luma);
            flash_scale = fs;
            suppressed_flashes = ps.suppressed_frames;
        }
        let cells_guard = cells_opt.as_ref().map(|c| c.0.lock().unwrap());
        let mut canvas_guard = buf.lock().unwrap();
        let mut budget_guard = budget_arc.lock().unwrap();

        if let Some(enc_ud) = enc_opt {
            let mut enc_guard = enc_ud.0.lock().unwrap();
            let saved = enc_guard.opts.clone();
            if let Some(t) = opts.as_ref() {
                enc_guard.opts = apply_encoder_opts(&saved, t)?;
            }
            enc_guard.opts.exposure *= flash_scale;
            let res = enc_guard.encode(
                &surf_guard,
                cells_guard.as_deref(),
                &mut canvas_guard,
                Some(&mut budget_guard),
            );
            enc_guard.opts = saved;
            res.map_err(mlua::Error::runtime)?
        } else {
            let key = Arc::as_ptr(buf) as usize;
            let cache_arc = if let Some(c) = lua.app_data_ref::<Arc<Mutex<PerCanvasEncoders>>>() {
                c.clone()
            } else {
                let c = Arc::new(Mutex::new(PerCanvasEncoders::default()));
                lua.set_app_data(c.clone());
                c
            };
            let mut cache = cache_arc.lock().unwrap();
            let enc = cache
                .by_ptr
                .entry(key)
                .or_insert_with(|| Encoder::new(EncoderOptions::default()));
            let saved = enc.opts.clone();
            if let Some(t) = opts.as_ref() {
                enc.opts = apply_encoder_opts(&EncoderOptions::default(), t)?;
            }
            enc.opts.exposure *= flash_scale;
            let res = enc.encode(
                &surf_guard,
                cells_guard.as_deref(),
                &mut canvas_guard,
                Some(&mut budget_guard),
            );
            enc.opts = saved;
            res.map_err(mlua::Error::runtime)?
        }
    } else if let Some(cells_ud) = cells_opt {
        let cells_guard = cells_ud.0.lock().unwrap();
        let tracker = get_or_default_tracker(lua);
        let dummy = Surface::new(
            cells_guard.width.max(1) as u32,
            cells_guard.height.max(1) as u32,
            1.0,
            SurfaceChannelsSpec::default(),
            tracker,
        )
        .map_err(mlua::Error::runtime)?;
        let mut enc = Encoder::new(EncoderOptions {
            bg_transparent_below: 0.99,
            ..Default::default()
        });
        let mut canvas_guard = buf.lock().unwrap();
        let mut budget_guard = budget_arc.lock().unwrap();
        enc.encode(
            &dummy,
            Some(&cells_guard),
            &mut canvas_guard,
            Some(&mut budget_guard),
        )
        .map_err(mlua::Error::runtime)?
    } else {
        EncodeMetrics::default()
    };

    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let spent_units = budget_arc.lock().unwrap().spent;
    let (q_scale, q_label) = {
        let aq = aq_arc.lock().unwrap();
        (aq.scale, aq.mode.label().to_string())
    };

    let mut cb = buf.lock().unwrap();
    cb.render_metrics.ms_cpu = elapsed_ms;
    cb.render_metrics.work_units = spent_units;
    cb.render_metrics.scale = q_scale;
    cb.render_metrics.quality = q_label;
    cb.render_metrics.bytes_cold = metrics.bytes_cold;
    cb.render_metrics.bytes_diff = metrics.bytes_diff;
    cb.render_metrics.cells_changed = metrics.cells_changed;
    cb.render_metrics.mean_luma = metrics.mean_luma;
    cb.render_metrics.suppressed_flashes = suppressed_flashes;
    cb.render_metrics.flash_scale = flash_scale;
    metrics_to_table(lua, &cb.render_metrics)
}

pub fn register_surface_api(lua: &Lua, egotop: &Table) -> LuaResult<()> {
    // egotop.surface(opts?) or egotop.surface(w, h, opts?)
    egotop.set(
        "surface",
        lua.create_function(|lua_inner, args: MultiValue| {
            let v: Vec<Value> = args.into_iter().collect();
            let mut explicit_w: Option<u32> = None;
            let mut explicit_h: Option<u32> = None;
            let mut opts_tbl: Option<Table> = None;

            match v.first() {
                None | Some(Value::Nil) => {}
                Some(Value::Table(t)) => opts_tbl = Some(t.clone()),
                Some(Value::Integer(wi)) => {
                    explicit_w = Some((*wi).max(1) as u32);
                    if let Some(h_val) = v.get(1) {
                        explicit_h = match h_val {
                            Value::Integer(hi) => Some((*hi).max(1) as u32),
                            Value::Number(hn) => Some((*hn).max(1.0) as u32),
                            _ => None,
                        };
                    }
                    if let Some(Value::Table(t)) = v.get(2) {
                        opts_tbl = Some(t.clone());
                    }
                }
                Some(Value::Number(wn)) => {
                    explicit_w = Some((*wn).max(1.0) as u32);
                    if let Some(h_val) = v.get(1) {
                        explicit_h = match h_val {
                            Value::Integer(hi) => Some((*hi).max(1) as u32),
                            Value::Number(hn) => Some((*hn).max(1.0) as u32),
                            _ => None,
                        };
                    }
                    if let Some(Value::Table(t)) = v.get(2) {
                        opts_tbl = Some(t.clone());
                    }
                }
                _ => {
                    return Err(mlua::Error::runtime(
                        "egotop.surface expected opts table or (w, h, opts?)",
                    ));
                }
            }

            let opts = opts_tbl.as_ref();
            let scale = opts
                .and_then(|t| t.get::<Option<f32>>("scale").ok().flatten())
                .unwrap_or(1.0);
            let mode_str = opts.and_then(|t| t.get::<Option<String>>("mode").ok().flatten());

            let (w, h) = if let (Some(w), Some(h)) = (explicit_w, explicit_h) {
                (w, h)
            } else if let Some(t) = opts {
                if let Some(canvas) = t.get::<Option<LuaCanvasHandle>>("canvas")? {
                    let b = canvas.buffer_arc();
                    let g = b.lock().unwrap();
                    surface_dims_for_canvas(g.width, g.height, mode_str.as_deref(), scale)
                        .map_err(mlua::Error::runtime)?
                } else {
                    let rw = t
                        .get::<Option<u32>>("width")?
                        .or_else(|| t.get::<Option<u32>>("w").ok().flatten())
                        .unwrap_or(64);
                    let rh = t
                        .get::<Option<u32>>("height")?
                        .or_else(|| t.get::<Option<u32>>("h").ok().flatten())
                        .unwrap_or(32);
                    (rw, rh)
                }
            } else {
                (64, 32)
            };

            let channels = if let Some(ch_tbl) =
                opts.and_then(|t| t.get::<Option<Table>>("channels").ok().flatten())
            {
                let mut names = Vec::new();
                for s in ch_tbl.sequence_values::<String>() {
                    names.push(s?);
                }
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                SurfaceChannelsSpec::parse_list(refs, &RenderCaps::default())
                    .map_err(mlua::Error::runtime)?
            } else {
                SurfaceChannelsSpec::default()
            };

            let tracker = get_or_default_tracker(lua_inner);
            let mut surf =
                Surface::new(w, h, scale, channels, tracker).map_err(mlua::Error::runtime)?;
            if opts
                .and_then(|t| t.get::<Option<bool>>("back_buffer").ok().flatten())
                .unwrap_or(false)
            {
                surf.ensure_back_buffer().map_err(mlua::Error::runtime)?;
            }
            Ok(LuaSurface(Arc::new(Mutex::new(surf))))
        })?,
    )?;

    // egotop.cells(w?, h?)
    egotop.set(
        "cells",
        lua.create_function(|_, (w, h): (Option<u16>, Option<u16>)| {
            Ok(LuaCellLayer(Arc::new(Mutex::new(CellLayer::new(
                w.unwrap_or(80),
                h.unwrap_or(24),
            )))))
        })?,
    )?;

    // egotop.encoder(opts?)
    egotop.set(
        "encoder",
        lua.create_function(|_, opts: Option<Table>| {
            let base = EncoderOptions::default();
            let parsed = if let Some(t) = opts.as_ref() {
                apply_encoder_opts(&base, t)?
            } else {
                base
            };
            Ok(LuaEncoder(Arc::new(Mutex::new(Encoder::new(parsed)))))
        })?,
    )?;

    // egotop.glyph { for_angle, for_density }
    let glyph_tbl = lua.create_table()?;
    glyph_tbl.set(
        "for_angle",
        lua.create_function(|_, (theta, set): (f32, Option<String>)| {
            let gs = set
                .as_deref()
                .map(GlyphSet::parse)
                .transpose()
                .map_err(mlua::Error::runtime)?
                .unwrap_or(GlyphSet::Box);
            let ch = glyph_for_angle(finite_f32(theta, "glyph.for_angle")?, gs);
            Ok(ch.to_string())
        })?,
    )?;
    glyph_tbl.set(
        "for_density",
        lua.create_function(|_, (val, ramp): (f32, Option<String>)| {
            let ch = glyph_for_density(finite_f32(val, "glyph.for_density")?, ramp.as_deref());
            Ok(ch.to_string())
        })?,
    )?;
    egotop.set("glyph", glyph_tbl)?;

    Ok(())
}
