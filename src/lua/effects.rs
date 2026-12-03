use crate::animation::BackgroundEffect;
use crate::config::{BackgroundConfig, EffectKind};
use crate::lua::canvas::{
    CanvasBuffer, LuaCanvasHandle, attach_math_helpers, build_theme_lua_table,
};
use crate::lua::configure_lua_vm;
use crate::ui::container::InlineLuaScript;
use crate::ui::theme::Theme;
use mlua::{Function, Lua, RegistryKey, Table, Value};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::sync::{Arc, Mutex};

use crate::ui::interaction::{
    MAX_PAGE_DEPTH, MAX_PAGE_PARAMS_BYTES, MAX_PAGE_PARAMS_DEPTH, PageStack, PageStackSnapshotFrame,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{OnceLock, RwLock};

const DEFAULT_SCROLL_CANVAS: &str = "__default__";

#[derive(Debug, Clone, Copy)]
struct CanvasScrollState {
    offset: usize,
    max_scroll: usize,
    offset_x: usize,
    max_scroll_x: usize,
}

impl Default for CanvasScrollState {
    fn default() -> Self {
        Self {
            offset: 0,
            max_scroll: usize::MAX,
            offset_x: 0,
            max_scroll_x: 0,
        }
    }
}

/// Per-(container, frame) scroll registry.
/// Non-paged containers use `frame_id = 0`; paged containers use each `PageFrame::id`.
#[derive(Default)]
struct ScrollRegistry {
    frames: HashMap<(String, u64), CanvasScrollState>,
    active_frame: HashMap<String, u64>,
    active: Option<String>,
}

impl ScrollRegistry {
    fn active_frame_for(&self, owner_id: &str) -> u64 {
        self.active_frame.get(owner_id).copied().unwrap_or(0)
    }

    fn resolve_active_key(&self) -> String {
        if let Some(ref key) = self.active {
            return key.clone();
        }
        // Fallback for keyboard navigation before any mouse hover/click:
        // prefer the first registered container whose active top frame is scrollable,
        // or the sole registered container if only one exists.
        if let Some(((k, _), _)) = self.frames.iter().find(|((owner, fid), st)| {
            *fid == self.active_frame_for(owner) && st.max_scroll > 0 && st.max_scroll != usize::MAX
        }) {
            return k.clone();
        }
        let mut owners: HashSet<&str> = HashSet::new();
        for (owner, _) in self.frames.keys() {
            owners.insert(owner.as_str());
        }
        if owners.len() == 1
            && let Some(only) = owners.into_iter().next()
        {
            return only.to_string();
        }
        DEFAULT_SCROLL_CANVAS.to_string()
    }
}

static SCROLL_REGISTRY: OnceLock<RwLock<ScrollRegistry>> = OnceLock::new();

fn scroll_registry() -> &'static RwLock<ScrollRegistry> {
    SCROLL_REGISTRY.get_or_init(|| RwLock::new(ScrollRegistry::default()))
}

/// Sets the active top `frame_id` for a container's scroll operations.
/// When `initial_offset` is `Some(off)`, initializes that frame's scroll offset (e.g. on push or reload).
pub fn set_active_canvas_frame(owner_id: &str, frame_id: u64, initial_offset: Option<usize>) {
    if let Ok(mut reg) = scroll_registry().write() {
        reg.active_frame.insert(owner_id.to_string(), frame_id);
        let entry = reg
            .frames
            .entry((owner_id.to_string(), frame_id))
            .or_default();
        if let Some(off) = initial_offset {
            entry.offset = off;
            entry.max_scroll = usize::MAX;
        }
    }
}

/// Removes scroll state belonging to a popped or replaced frame.
pub fn remove_canvas_frame_scroll(owner_id: &str, frame_id: u64) {
    if let Ok(mut reg) = scroll_registry().write() {
        reg.frames.remove(&(owner_id.to_string(), frame_id));
    }
}

/// Reads the saved scroll offset for a specific `(container, frame_id)` pair.
pub fn canvas_frame_scroll(owner_id: &str, frame_id: u64) -> usize {
    scroll_registry()
        .read()
        .ok()
        .and_then(|reg| {
            reg.frames
                .get(&(owner_id.to_string(), frame_id))
                .map(|st| st.offset)
        })
        .unwrap_or(0)
}

/// Sets the active Canvas/Container ID that receives keyboard scroll navigation.
pub fn set_active_scroll_canvas(owner_id: Option<String>) {
    if let Ok(mut reg) = scroll_registry().write() {
        reg.active = owner_id;
    }
}

/// Returns the currently active Canvas/Container ID for scroll navigation, if set.
pub fn active_scroll_canvas() -> Option<String> {
    scroll_registry().read().ok().and_then(|r| r.active.clone())
}

/// Adjusts the scroll offset for the active top frame of `owner_id`, clamped strictly
/// to `0..=max_scroll` without affecting any other frame or container.
pub fn adjust_canvas_scroll(owner_id: &str, delta: i32) {
    if let Ok(mut reg) = scroll_registry().write() {
        let fid = reg.active_frame_for(owner_id);
        let entry = reg.frames.entry((owner_id.to_string(), fid)).or_default();
        let clamped_cur = entry.offset.min(entry.max_scroll);
        let next = if delta < 0 {
            clamped_cur.saturating_sub(delta.unsigned_abs() as usize)
        } else {
            clamped_cur
                .saturating_add(delta as usize)
                .min(entry.max_scroll)
        };
        entry.offset = next;
    }
}

/// Reports the maximum valid scroll offset for the active top frame of `owner_id`
/// and clamps ONLY that frame's offset. Frames below it on the stack are never touched.
pub fn report_canvas_scroll_max(owner_id: &str, max_scroll: usize) {
    if let Ok(mut reg) = scroll_registry().write() {
        let fid = reg.active_frame_for(owner_id);
        let entry = reg.frames.entry((owner_id.to_string(), fid)).or_default();
        entry.max_scroll = max_scroll;
        if entry.offset > max_scroll {
            entry.offset = max_scroll;
        }
    }
}

/// Returns the isolated scroll offset for the active top frame of `owner_id`.
pub fn canvas_scroll(owner_id: &str) -> usize {
    scroll_registry()
        .read()
        .ok()
        .and_then(|reg| {
            let fid = reg.active_frame_for(owner_id);
            reg.frames
                .get(&(owner_id.to_string(), fid))
                .map(|st| st.offset)
        })
        .unwrap_or(0)
}

/// Resets the scroll offset for the active top frame of `owner_id` back to 0.
pub fn reset_canvas_scroll(owner_id: &str) {
    if let Ok(mut reg) = scroll_registry().write() {
        let fid = reg.active_frame_for(owner_id);
        if let Some(entry) = reg.frames.get_mut(&(owner_id.to_string(), fid)) {
            entry.offset = 0;
        }
    }
}

/// Sets the isolated scroll offset for the active top frame of `owner_id`, clamped to its max.
pub fn set_canvas_scroll(owner_id: &str, offset: usize) {
    if let Ok(mut reg) = scroll_registry().write() {
        let fid = reg.active_frame_for(owner_id);
        let entry = reg.frames.entry((owner_id.to_string(), fid)).or_default();
        entry.offset = offset.min(entry.max_scroll);
    }
}

/// Adjusts the horizontal scroll offset for the active top frame of `owner_id`,
/// clamped strictly to `0..=max_scroll_x`.
pub fn adjust_canvas_scroll_x(owner_id: &str, delta: i32) {
    if let Ok(mut reg) = scroll_registry().write() {
        let fid = reg.active_frame_for(owner_id);
        let entry = reg.frames.entry((owner_id.to_string(), fid)).or_default();
        let clamped_cur = entry.offset_x.min(entry.max_scroll_x);
        let next = if delta < 0 {
            clamped_cur.saturating_sub(delta.unsigned_abs() as usize)
        } else {
            clamped_cur
                .saturating_add(delta as usize)
                .min(entry.max_scroll_x)
        };
        entry.offset_x = next;
    }
}

/// Reports the maximum valid horizontal scroll offset for the active top frame of `owner_id`
/// and clamps ONLY that frame's horizontal offset.
pub fn report_canvas_scroll_x_max(owner_id: &str, max_scroll_x: usize) {
    if let Ok(mut reg) = scroll_registry().write() {
        let fid = reg.active_frame_for(owner_id);
        let entry = reg.frames.entry((owner_id.to_string(), fid)).or_default();
        entry.max_scroll_x = max_scroll_x;
        if entry.offset_x > max_scroll_x {
            entry.offset_x = max_scroll_x;
        }
    }
}

/// Returns the isolated horizontal scroll offset for the active top frame of `owner_id`.
pub fn canvas_scroll_x(owner_id: &str) -> usize {
    scroll_registry()
        .read()
        .ok()
        .and_then(|reg| {
            let fid = reg.active_frame_for(owner_id);
            reg.frames
                .get(&(owner_id.to_string(), fid))
                .map(|st| st.offset_x)
        })
        .unwrap_or(0)
}

/// Resets the horizontal scroll offset for the active top frame of `owner_id` back to 0.
pub fn reset_canvas_scroll_x(owner_id: &str) {
    if let Ok(mut reg) = scroll_registry().write() {
        let fid = reg.active_frame_for(owner_id);
        if let Some(entry) = reg.frames.get_mut(&(owner_id.to_string(), fid)) {
            entry.offset_x = 0;
        }
    }
}

// ── Reload-Persistent Page Stack Snapshots ─────────────────────────────────────

static PAGE_STACK_STORE: OnceLock<RwLock<HashMap<String, Vec<PageStackSnapshotFrame>>>> =
    OnceLock::new();

fn page_stack_store() -> &'static RwLock<HashMap<String, Vec<PageStackSnapshotFrame>>> {
    PAGE_STACK_STORE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn save_page_stack_snapshot(owner_id: &str, frames: Vec<PageStackSnapshotFrame>) {
    if let Ok(mut store) = page_stack_store().write() {
        store.insert(owner_id.to_string(), frames);
    }
}

pub fn take_page_stack_snapshot(owner_id: &str) -> Option<Vec<PageStackSnapshotFrame>> {
    page_stack_store()
        .write()
        .ok()
        .and_then(|mut store| store.remove(owner_id))
}

pub fn clear_page_stack_snapshots() {
    if let Ok(mut store) = page_stack_store().write() {
        store.clear();
    }
}

// ── Plain-Data Params Validation & Lua Conversion ──────────────────────────────

/// Validates that `params` passed to `ctx.push` / `ctx.replace` contains only plain data
/// (nil, boolean, finite number, string, and non-cyclic tables of those) within size/depth caps.
pub fn validate_lua_page_params(val: Value) -> Result<Option<serde_json::Value>, String> {
    if matches!(val, Value::Nil) {
        return Ok(None);
    }
    let mut visited = HashSet::new();
    let json = lua_value_to_plain_json(val, 0, &mut visited)?;
    let bytes =
        serde_json::to_vec(&json).map_err(|e| format!("Failed to serialize page params: {e}"))?;
    if bytes.len() > MAX_PAGE_PARAMS_BYTES {
        return Err(format!(
            "Page params exceed maximum size of {MAX_PAGE_PARAMS_BYTES} bytes (got {} bytes)",
            bytes.len()
        ));
    }
    Ok(Some(json))
}

fn lua_value_to_plain_json(
    val: Value,
    depth: usize,
    visited: &mut HashSet<usize>,
) -> Result<serde_json::Value, String> {
    match val {
        Value::Nil => Ok(serde_json::Value::Null),
        Value::Boolean(b) => Ok(serde_json::Value::Bool(b)),
        Value::Integer(i) => Ok(serde_json::Value::Number(i.into())),
        Value::Number(n) => {
            if !n.is_finite() {
                return Err("Page params cannot contain NaN or infinite numbers".into());
            }
            serde_json::Number::from_f64(n)
                .map(serde_json::Value::Number)
                .ok_or_else(|| "Page params contain non-representable float".into())
        }
        Value::String(s) => s
            .to_str()
            .map(|st| serde_json::Value::String(st.to_string()))
            .map_err(|_| "Page params strings must be valid UTF-8".into()),
        Value::Table(t) => {
            if depth >= MAX_PAGE_PARAMS_DEPTH {
                return Err(format!(
                    "Page params exceed maximum nesting depth ({MAX_PAGE_PARAMS_DEPTH})"
                ));
            }
            let ptr = t.to_pointer() as usize;
            if !visited.insert(ptr) {
                return Err("Page params cannot contain cyclic table references".into());
            }
            let mut entries: Vec<(Value, Value)> = Vec::new();
            for pair in t.pairs::<Value, Value>() {
                let (k, v) = pair.map_err(|e| format!("Invalid page params table: {e}"))?;
                entries.push((k, v));
            }
            // Check whether keys form a dense 1..=N array
            let is_array = !entries.is_empty()
                && entries
                    .iter()
                    .all(|(k, _)| matches!(k, Value::Integer(i) if *i >= 1))
                && {
                    let mut idxs: Vec<i64> = entries
                        .iter()
                        .filter_map(|(k, _)| match k {
                            Value::Integer(i) => Some(*i),
                            _ => None,
                        })
                        .collect();
                    idxs.sort_unstable();
                    idxs.iter()
                        .enumerate()
                        .all(|(pos, &v)| v == (pos as i64) + 1)
                };

            let res = if is_array {
                let mut arr = vec![serde_json::Value::Null; entries.len()];
                for (k, v) in entries {
                    if let Value::Integer(i) = k {
                        let jv = lua_value_to_plain_json(v, depth + 1, visited)?;
                        arr[(i - 1) as usize] = jv;
                    }
                }
                Ok(serde_json::Value::Array(arr))
            } else {
                let mut map = serde_json::Map::new();
                for (k, v) in entries {
                    let key_str = match k {
                        Value::String(ks) => {
                            ks.to_str().map(|st| st.to_string()).map_err(|_| {
                                "Page params table keys must be valid UTF-8".to_string()
                            })?
                        }
                        Value::Integer(i) => i.to_string(),
                        _ => {
                            return Err("Page params table keys must be strings or integers".into());
                        }
                    };
                    let jv = lua_value_to_plain_json(v, depth + 1, visited)?;
                    map.insert(key_str, jv);
                }
                Ok(serde_json::Value::Object(map))
            };
            visited.remove(&ptr);
            res
        }
        _ => Err(
            "Page params must contain only plain data (string, number, boolean, or tables thereof)"
                .into(),
        ),
    }
}

fn json_to_lua_value(lua: &Lua, val: &serde_json::Value) -> mlua::Result<Value> {
    match val {
        serde_json::Value::Null => Ok(Value::Nil),
        serde_json::Value::Bool(b) => Ok(Value::Boolean(*b)),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(Value::Integer(i))
            } else if let Some(u) = n.as_u64() {
                if u <= i64::MAX as u64 {
                    Ok(Value::Integer(u as i64))
                } else {
                    Ok(Value::Number(u as f64))
                }
            } else {
                Ok(Value::Number(n.as_f64().unwrap_or(0.0)))
            }
        }
        serde_json::Value::String(s) => Ok(Value::String(lua.create_string(s)?)),
        serde_json::Value::Array(arr) => {
            let tbl = lua.create_table()?;
            for (i, item) in arr.iter().enumerate() {
                tbl.set(i + 1, json_to_lua_value(lua, item)?)?;
            }
            Ok(Value::Table(tbl))
        }
        serde_json::Value::Object(map) => {
            let tbl = lua.create_table()?;
            for (k, v) in map {
                tbl.set(k.as_str(), json_to_lua_value(lua, v)?)?;
            }
            Ok(Value::Table(tbl))
        }
    }
}

/// Validates optional `M.pages` / `M.initial_page` declarations on a container module at load time,
/// reconciling against any reload-persisted page stack snapshot.
fn validate_and_build_page_stack(owner_id: &str, fx: &Table) -> Result<Option<PageStack>, String> {
    let pages_val = fx
        .get::<Value>("pages")
        .map_err(|e| format!("Failed reading M.pages: {e}"))?;
    if matches!(pages_val, Value::Nil) {
        // Non-paged container: keep frame_id = 0 and exact existing behavior.
        let _ = take_page_stack_snapshot(owner_id);
        return Ok(None);
    }
    let Value::Table(pages_tbl) = pages_val else {
        return Err(
            "M.pages must be a table mapping page names to page modules or render functions".into(),
        );
    };

    let mut valid_pages = BTreeSet::new();
    for pair in pages_tbl.pairs::<Value, Value>() {
        let (k, v) = pair.map_err(|e| format!("Invalid M.pages entry: {e}"))?;
        let Value::String(ks) = k else {
            return Err("M.pages keys must be non-empty strings".into());
        };
        let name = ks
            .to_str()
            .map_err(|_| "M.pages keys must be valid UTF-8".to_string())?
            .to_string();
        if name.trim().is_empty() {
            return Err("M.pages keys must be non-empty strings".into());
        }
        match v {
            Value::Function(_) => {}
            Value::Table(pt) => {
                let render_v = pt
                    .get::<Value>("render")
                    .map_err(|e| format!("Failed reading page '{name}.render': {e}"))?;
                if !matches!(render_v, Value::Function(_)) {
                    return Err(format!(
                        "Page '{name}' in M.pages must define a render(canvas, ctx) function"
                    ));
                }
                let ev_v = pt
                    .get::<Value>("on_event")
                    .map_err(|e| format!("Failed reading page '{name}.on_event': {e}"))?;
                if !matches!(ev_v, Value::Nil | Value::Function(_)) {
                    return Err(format!(
                        "Page '{name}.on_event' in M.pages must be a function or nil"
                    ));
                }
            }
            _ => {
                return Err(format!(
                    "Page '{name}' in M.pages must be a table with render (and optional on_event) or a render function"
                ));
            }
        }
        valid_pages.insert(name);
    }

    if valid_pages.is_empty() {
        return Err("M.pages must declare at least one page".into());
    }

    let initial_page = match fx.get::<Value>("initial_page") {
        Ok(Value::String(s)) => {
            let name = s
                .to_str()
                .map_err(|_| "M.initial_page must be valid UTF-8".to_string())?
                .to_string();
            if !valid_pages.contains(&name) {
                return Err(format!(
                    "M.initial_page '{name}' is not declared in M.pages"
                ));
            }
            name
        }
        Ok(Value::Nil) | Err(_) => {
            // ASSUMPTION: when M.initial_page is omitted, prefer "main", then "list",
            // then the first page name in deterministic lexicographical order.
            if valid_pages.contains("main") {
                "main".to_string()
            } else if valid_pages.contains("list") {
                "list".to_string()
            } else {
                valid_pages.iter().next().cloned().unwrap_or_default()
            }
        }
        Ok(_) => return Err("M.initial_page must be a string".into()),
    };

    let stack = if let Some(snap) = take_page_stack_snapshot(owner_id) {
        let reconciled = PageStack::reconcile_from_snapshot(initial_page, valid_pages, &snap);
        for f in reconciled.frames() {
            set_active_canvas_frame(owner_id, f.id, Some(f.scroll_offset));
        }
        set_active_canvas_frame(owner_id, reconciled.top().id, None);
        reconciled
    } else {
        let fresh = PageStack::new(initial_page, valid_pages);
        set_active_canvas_frame(owner_id, fresh.top().id, Some(0));
        fresh
    };

    Ok(Some(stack))
}

fn resolve_active_render_fn(fx: &Table, stack: Option<&PageStack>) -> Option<Function> {
    if let Some(st) = stack {
        let pages = fx.get::<Table>("pages").ok()?;
        let entry = pages.get::<Value>(st.top().page_name.as_str()).ok()?;
        return match entry {
            Value::Function(f) => Some(f),
            Value::Table(pt) => pt.get::<Function>("render").ok(),
            _ => None,
        };
    }
    fx.get::<Function>("render").ok()
}

fn resolve_active_on_event_fn(fx: &Table, stack: Option<&PageStack>) -> Option<Function> {
    if let Some(st) = stack
        && let Ok(pages) = fx.get::<Table>("pages")
        && let Ok(Value::Table(pt)) = pages.get::<Value>(st.top().page_name.as_str())
        && let Ok(f) = pt.get::<Function>("on_event")
    {
        return Some(f);
    }
    fx.get::<Function>("on_event").ok()
}

fn get_or_create_page_state(
    lua: &Lua,
    page_states: &mut HashMap<u64, RegistryKey>,
    frame_id: u64,
) -> mlua::Result<Table> {
    if let Some(key) = page_states.get(&frame_id) {
        return lua.registry_value::<Table>(key);
    }
    let tbl = lua.create_table()?;
    let key = lua.create_registry_value(tbl.clone())?;
    page_states.insert(frame_id, key);
    Ok(tbl)
}

#[derive(Debug, Default, Clone)]
struct FocusRenderSnapshot {
    focused_id: Option<String>,
    capture: crate::ui::interaction::CaptureMode,
}

static FOCUS_RENDER_SNAP: OnceLock<RwLock<FocusRenderSnapshot>> = OnceLock::new();

pub fn publish_focus_render_state(
    focused_id: Option<String>,
    capture: crate::ui::interaction::CaptureMode,
) {
    let lock = FOCUS_RENDER_SNAP.get_or_init(|| RwLock::new(FocusRenderSnapshot::default()));
    if let Ok(mut g) = lock.write() {
        g.focused_id = focused_id;
        g.capture = capture;
    }
}

pub fn focused_render_state() -> (Option<String>, crate::ui::interaction::CaptureMode) {
    let lock = FOCUS_RENDER_SNAP.get_or_init(|| RwLock::new(FocusRenderSnapshot::default()));
    lock.read()
        .map(|g| (g.focused_id.clone(), g.capture))
        .unwrap_or((None, crate::ui::interaction::CaptureMode::None))
}

/// Resets all per-Canvas scroll states (e.g. on terminal resize or configuration reload).
pub fn reset_all_canvas_scrolls() {
    if let Ok(mut reg) = scroll_registry().write() {
        reg.frames.clear();
        reg.active_frame.clear();
        reg.active = None;
    }
}

/// Adjusts scroll on the currently active Canvas/Container (used by keyboard navigation).
pub fn adjust_viewport_scroll(delta: i32) {
    let target = scroll_registry()
        .read()
        .map(|reg| reg.resolve_active_key())
        .unwrap_or_else(|_| DEFAULT_SCROLL_CANVAS.to_string());
    adjust_canvas_scroll(&target, delta);
}

/// No-op compatibility hook retained for callers that previously grouped global scroll passes;
/// per-Canvas bounds are now committed immediately inside `report_canvas_scroll_max`.
pub fn begin_scroll_bounds_pass() {}

/// Records a maximum scroll offset on the active/default Canvas (compatibility helper).
pub fn report_scroll_max(max_scroll: usize) {
    let target = scroll_registry()
        .read()
        .map(|reg| reg.resolve_active_key())
        .unwrap_or_else(|_| DEFAULT_SCROLL_CANVAS.to_string());
    report_canvas_scroll_max(&target, max_scroll);
}

/// No-op compatibility hook (bounds are committed immediately per Canvas).
pub fn commit_scroll_bounds() {}

/// Resets all Canvas scroll offsets (used on terminal resize / full reset).
pub fn reset_viewport_scroll() {
    reset_all_canvas_scrolls();
}

/// Resets only the currently active Canvas scroll offset (used by Home key).
pub fn reset_active_canvas_scroll() {
    let target = scroll_registry()
        .read()
        .map(|reg| reg.resolve_active_key())
        .unwrap_or_else(|_| DEFAULT_SCROLL_CANVAS.to_string());
    reset_canvas_scroll(&target);
    reset_canvas_scroll_x(&target);
}

/// Returns the scroll offset of the currently active/default Canvas.
pub fn viewport_scroll() -> usize {
    let target = scroll_registry()
        .read()
        .map(|reg| reg.resolve_active_key())
        .unwrap_or_else(|_| DEFAULT_SCROLL_CANVAS.to_string());
    canvas_scroll(&target)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct LuaEffectSpec {
    pub name: String,
    pub fps: u32,
    pub density: f32,
    pub speed: f32,
    pub color: Option<String>,
    pub head_color: Option<String>,
    pub charset: Option<String>,
    pub spacing: Option<u16>,
    pub char_glyph: Option<String>,
    pub count: Option<usize>,
}

impl LuaEffectSpec {
    pub fn from_lua_table(tbl: &Table) -> Option<Self> {
        let name = tbl
            .get::<String>("name")
            .unwrap_or_else(|_| "none".to_string());
        let fps = tbl.get::<u32>("fps").unwrap_or(30).clamp(1, 60);
        let opts = tbl.get::<Table>("options").ok();
        let (density, speed, color, head_color, charset, spacing, char_glyph, count) =
            if let Some(o) = opts {
                (
                    o.get::<f32>("density").unwrap_or(0.6),
                    o.get::<f32>("speed").unwrap_or(1.0),
                    o.get::<Option<String>>("color").unwrap_or(None),
                    o.get::<Option<String>>("head_color").unwrap_or(None),
                    o.get::<Option<String>>("charset").unwrap_or(None),
                    o.get::<Option<u16>>("spacing").unwrap_or(None),
                    o.get::<Option<String>>("char").unwrap_or(None),
                    o.get::<Option<usize>>("count").unwrap_or(None),
                )
            } else {
                (0.6, 1.0, None, None, None, None, None, None)
            };

        Some(Self {
            name,
            fps,
            density,
            speed,
            color,
            head_color,
            charset,
            spacing,
            char_glyph,
            count,
        })
    }
}

struct LuaScriptInner {
    lua: Lua,
    module_key: RegistryKey,
    state_key: RegistryKey,
    page_stack: Option<PageStack>,
    page_states: HashMap<u64, RegistryKey>,
    init_called: bool,
    width: u16,
    height: u16,
    fps: u32,
    accum_dt: f32,
    elapsed: f32,
    last_error: Option<String>,
}

/// Isolated stateful Lua shader/canvas host bound to a single container or background unit.
/// Each instance owns a private Lua VM and an exclusive `CanvasBuffer`.
pub struct LuaCanvasInstance {
    pub owner_name: String,
    pub owner_description: String,
    pub script_name: String,
    inner: Option<LuaScriptInner>,
    canvas_buf: Arc<Mutex<CanvasBuffer>>,
    theme_snapshot: Theme,
}

impl LuaCanvasInstance {
    pub fn from_spec(spec: &LuaEffectSpec, width: u16, height: u16, theme: Theme) -> Self {
        Self::from_spec_named(
            "background",
            "Independent background surface",
            spec,
            width,
            height,
            theme,
        )
    }

    pub fn from_spec_named(
        owner_name: impl Into<String>,
        owner_description: impl Into<String>,
        spec: &LuaEffectSpec,
        width: u16,
        height: u16,
        theme: Theme,
    ) -> Self {
        let name = owner_name.into();
        let desc = owner_description.into();
        let mut inst = Self {
            owner_name: name.clone(),
            owner_description: desc.clone(),
            script_name: spec.name.clone(),
            inner: None,
            canvas_buf: Arc::new(Mutex::new(CanvasBuffer::new_named(
                name, desc, width, height,
            ))),
            theme_snapshot: theme,
        };
        inst.initialize_with_spec(spec, width, height);
        inst
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_script_name(
        script_name: &str,
        width: u16,
        height: u16,
        fps: u32,
        speed: f32,
        density: f32,
        theme: Theme,
    ) -> Self {
        Self::from_script_name_named(
            script_name,
            "",
            script_name,
            width,
            height,
            fps,
            speed,
            density,
            theme,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn from_script_name_named(
        owner_name: impl Into<String>,
        owner_description: impl Into<String>,
        script_name: &str,
        width: u16,
        height: u16,
        fps: u32,
        speed: f32,
        density: f32,
        theme: Theme,
    ) -> Self {
        let spec = LuaEffectSpec {
            name: script_name.to_string(),
            fps: fps.clamp(1, 60),
            density,
            speed,
            color: None,
            head_color: None,
            charset: None,
            spacing: None,
            char_glyph: None,
            count: None,
        };
        Self::from_spec_named(owner_name, owner_description, &spec, width, height, theme)
    }

    pub fn from_inline_named(
        owner_name: impl Into<String>,
        owner_description: impl Into<String>,
        inline: &InlineLuaScript,
        width: u16,
        height: u16,
        fps: u32,
        theme: Theme,
    ) -> Self {
        let name = owner_name.into();
        let desc = owner_description.into();
        let mut inst = Self {
            owner_name: name.clone(),
            owner_description: desc.clone(),
            script_name: format!("inline:{name}"),
            inner: None,
            canvas_buf: Arc::new(Mutex::new(CanvasBuffer::new_named(
                name, desc, width, height,
            ))),
            theme_snapshot: theme,
        };
        inst.initialize_with_inline(inline, width, height, fps.clamp(1, 60));
        inst
    }

    /// Loads a standalone Lua module source string (supporting `M.pages`, `M.render`, `M.on_event`)
    /// into an isolated `LuaCanvasInstance` with optional extra `package.path` prefix.
    #[allow(clippy::too_many_arguments)]
    pub fn from_module_source_named(
        owner_name: impl Into<String>,
        owner_description: impl Into<String>,
        lua_source: &str,
        package_path_extra: Option<&str>,
        width: u16,
        height: u16,
        fps: u32,
        theme: Theme,
    ) -> Self {
        let name = owner_name.into();
        let desc = owner_description.into();
        let mut inst = Self {
            owner_name: name.clone(),
            owner_description: desc.clone(),
            script_name: format!("module:{name}"),
            inner: None,
            canvas_buf: Arc::new(Mutex::new(CanvasBuffer::new_named(
                name, desc, width, height,
            ))),
            theme_snapshot: theme,
        };
        inst.initialize_with_module_source(
            lua_source,
            package_path_extra,
            width,
            height,
            fps.clamp(1, 60),
        );
        inst
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.theme_snapshot = theme;
    }

    pub fn last_error(&self) -> Option<&str> {
        self.inner.as_ref().and_then(|i| i.last_error.as_deref())
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        self.canvas_buf.lock().unwrap().resize(width, height);
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        if inner.width == width && inner.height == height {
            return;
        }
        inner.width = width;
        inner.height = height;
        inner.accum_dt = 1.0;

        if let (Ok(fx), Ok(st), Ok(ctx)) = (
            inner.lua.registry_value::<Table>(&inner.module_key),
            inner.lua.registry_value::<Table>(&inner.state_key),
            build_script_ctx(
                &self.owner_name,
                &self.owner_description,
                &self.theme_snapshot,
                &inner.lua,
                width,
                height,
                0.0,
                inner.elapsed,
                inner.fps,
                None,
            ),
        ) {
            let _ = ctx.set("state", st);
            if !inner.init_called {
                inner.init_called = true;
                if let Ok(Value::Function(init_fn)) = fx.get::<Value>("init") {
                    let _ = init_fn.call::<()>(ctx.clone());
                }
            }
            let resize_result = match fx.get::<Value>("on_resize") {
                Ok(Value::Function(f)) => f.call::<()>((width, height, ctx.clone())),
                _ => match fx.get::<Value>("resize") {
                    Ok(Value::Function(f)) => f.call::<()>(ctx.clone()),
                    _ => Ok(()),
                },
            };
            if let Err(e) = resize_result {
                inner.last_error = Some(e.to_string());
            }
            self.canvas_buf.lock().unwrap().begin_frame();
            let canvas_handle =
                LuaCanvasHandle::new(Arc::clone(&self.canvas_buf), self.theme_snapshot.clone());
            if let Some(render_fn) = resolve_active_render_fn(&fx, inner.page_stack.as_ref())
                && let Err(e) = render_fn.call::<()>((canvas_handle, ctx))
            {
                inner.last_error = Some(e.to_string());
            }
        }
    }

    pub fn update(&mut self, dt_secs: f32, speed_mult: f32) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        inner.accum_dt += dt_secs;
        let min_step = 1.0 / (inner.fps.max(1) as f32);
        if inner.accum_dt < min_step {
            return;
        }
        let step_dt = inner.accum_dt * speed_mult.max(0.05);
        inner.accum_dt = 0.0;
        inner.elapsed += step_dt;

        let Ok(fx) = inner.lua.registry_value::<Table>(&inner.module_key) else {
            return;
        };
        let Ok(st) = inner.lua.registry_value::<Table>(&inner.state_key) else {
            return;
        };
        let Ok(ctx) = build_script_ctx(
            &self.owner_name,
            &self.owner_description,
            &self.theme_snapshot,
            &inner.lua,
            inner.width,
            inner.height,
            step_dt,
            inner.elapsed,
            inner.fps,
            Some(st),
        ) else {
            return;
        };
        let _ = attach_page_ctx_fields(
            &inner.lua,
            &ctx,
            inner.page_stack.as_ref(),
            &mut inner.page_states,
        );

        if !inner.init_called {
            inner.init_called = true;
            if let Ok(Value::Function(init_fn)) = fx.get::<Value>("init")
                && let Err(e) = init_fn.call::<()>(ctx.clone())
            {
                inner.last_error = Some(e.to_string());
                return;
            }
        }

        if let Ok(Value::Function(update_fn)) = fx.get::<Value>("update")
            && let Err(e) = crate::lua::editor::run_with_invocation_limits(
                &inner.lua,
                crate::lua::editor::RENDER_INSTRUCTION_BUDGET,
                crate::lua::editor::INVOCATION_WALL_TIMEOUT_MS,
                || update_fn.call::<()>((step_dt, inner.elapsed, ctx.clone())),
            )
        {
            inner.last_error = Some(e.to_string());
            return;
        }

        {
            let mut guard = self.canvas_buf.lock().unwrap();
            guard.resize(inner.width, inner.height);
            guard.begin_frame();
        }
        crate::lua::render_surface::begin_frame_budget(&inner.lua);
        let frame_start = std::time::Instant::now();
        let canvas_handle =
            LuaCanvasHandle::new(Arc::clone(&self.canvas_buf), self.theme_snapshot.clone());

        if let Some(render_fn) = resolve_active_render_fn(&fx, inner.page_stack.as_ref()) {
            match crate::lua::editor::run_with_invocation_limits(
                &inner.lua,
                crate::lua::editor::RENDER_INSTRUCTION_BUDGET,
                crate::lua::editor::INVOCATION_WALL_TIMEOUT_MS,
                || render_fn.call::<()>((canvas_handle, ctx)),
            ) {
                Ok(()) => crate::lua::render_surface::sync_budget_metrics(
                    &inner.lua,
                    &self.canvas_buf,
                    frame_start.elapsed().as_secs_f64() * 1000.0,
                ),
                Err(e) => inner.last_error = Some(e.to_string()),
            }
        }
    }

    /// Re-executes only the Lua `render(canvas, ctx)` callback immediately without advancing
    /// animation time (`elapsed`), resetting `accum_dt`, or invoking `update(dt, t, ctx)`.
    ///
    /// Used when an interactive input event (such as scroll, key press, or click) mutates
    /// UI state so components reflect the interaction immediately even at low FPS (e.g. 1–2 FPS).
    pub fn rerender_immediate(&mut self) {
        let Some(inner) = self.inner.as_mut() else {
            return;
        };
        let Ok(fx) = inner.lua.registry_value::<Table>(&inner.module_key) else {
            return;
        };
        let Ok(st) = inner.lua.registry_value::<Table>(&inner.state_key) else {
            return;
        };
        let Ok(ctx) = build_script_ctx(
            &self.owner_name,
            &self.owner_description,
            &self.theme_snapshot,
            &inner.lua,
            inner.width,
            inner.height,
            0.0,
            inner.elapsed,
            inner.fps,
            Some(st),
        ) else {
            return;
        };
        let _ = attach_page_ctx_fields(
            &inner.lua,
            &ctx,
            inner.page_stack.as_ref(),
            &mut inner.page_states,
        );

        if !inner.init_called {
            inner.init_called = true;
            inner.accum_dt = 0.0;
            if let Ok(Value::Function(init_fn)) = fx.get::<Value>("init")
                && let Err(e) = init_fn.call::<()>(ctx.clone())
            {
                inner.last_error = Some(e.to_string());
                return;
            }
        }

        {
            let mut guard = self.canvas_buf.lock().unwrap();
            guard.resize(inner.width, inner.height);
            guard.begin_frame();
        }
        crate::lua::render_surface::begin_frame_budget(&inner.lua);
        let frame_start = std::time::Instant::now();
        let canvas_handle =
            LuaCanvasHandle::new(Arc::clone(&self.canvas_buf), self.theme_snapshot.clone());

        if let Some(render_fn) = resolve_active_render_fn(&fx, inner.page_stack.as_ref()) {
            match crate::lua::editor::run_with_invocation_limits(
                &inner.lua,
                crate::lua::editor::RENDER_INSTRUCTION_BUDGET,
                crate::lua::editor::INVOCATION_WALL_TIMEOUT_MS,
                || render_fn.call::<()>((canvas_handle, ctx)),
            ) {
                Ok(()) => crate::lua::render_surface::sync_budget_metrics(
                    &inner.lua,
                    &self.canvas_buf,
                    frame_start.elapsed().as_secs_f64() * 1000.0,
                ),
                Err(e) => inner.last_error = Some(e.to_string()),
            }
        }
    }

    pub fn render(&self, buf: &mut Buffer, area: Rect, theme: &Theme) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let guard = self.canvas_buf.lock().unwrap();
        guard.blit_to_buffer(buf, area, theme.text);
    }

    pub fn clear_buffer(&mut self) {
        self.canvas_buf.lock().unwrap().begin_frame();
    }

    fn initialize_with_inline(
        &mut self,
        inline: &InlineLuaScript,
        width: u16,
        height: u16,
        fps: u32,
    ) {
        let lua = Lua::new();
        lua.set_app_data(crate::render::ResourceTracker::for_container(
            &self.owner_name,
        ));
        if configure_lua_vm(&lua, None).is_err() {
            return;
        }
        let Ok(fx_tbl) = lua.create_table() else {
            return;
        };
        let load_bc = |key: &str, bytes: &Option<Vec<u8>>| -> Result<(), String> {
            if let Some(bc) = bytes {
                let func = lua
                    .load(bc.as_slice())
                    .into_function()
                    .map_err(|e| format!("Failed to load inline '{key}': {e}"))?;
                fx_tbl
                    .set(key, func)
                    .map_err(|e| format!("Failed to bind inline '{key}': {e}"))?;
            }
            Ok(())
        };

        let mut init_err = None;
        for (k, b) in [
            ("init", &inline.init_chunk),
            ("update", &inline.update_chunk),
            ("render", &inline.render_chunk),
            ("resize", &inline.resize_chunk),
            ("on_event", &inline.on_event_chunk),
        ] {
            if let Err(e) = load_bc(k, b) {
                init_err = Some(e);
                break;
            }
        }

        let Ok(module_key) = lua.create_registry_value(fx_tbl) else {
            return;
        };
        let Ok(state_tbl) = lua.create_table() else {
            return;
        };
        if let Some(fields) = &inline.fields
            && let Ok(fields_tbl) = lua.create_sequence_from(fields.iter().cloned())
        {
            let _ = state_tbl.set("fields", fields_tbl);
        }
        let Ok(state_key) = lua.create_registry_value(state_tbl) else {
            return;
        };

        self.inner = Some(LuaScriptInner {
            lua,
            module_key,
            state_key,
            page_stack: None,
            page_states: HashMap::new(),
            init_called: false,
            width,
            height,
            fps,
            accum_dt: 1.0,
            elapsed: 0.0,
            last_error: init_err,
        });
    }

    fn initialize_with_module_source(
        &mut self,
        lua_source: &str,
        package_path_extra: Option<&str>,
        width: u16,
        height: u16,
        fps: u32,
    ) {
        let lua = Lua::new();
        lua.set_app_data(crate::render::ResourceTracker::for_container(
            &self.owner_name,
        ));
        if configure_lua_vm(&lua, None).is_err() {
            return;
        }
        if let Some(extra) = package_path_extra
            && let Ok(pkg) = lua.globals().get::<Table>("package")
        {
            let cur: String = pkg.get("path").unwrap_or_default();
            let _ = pkg.set("path", format!("{extra};{cur}"));
        }
        let fx_tbl: Table = match lua.load(lua_source).eval::<Table>() {
            Ok(t) => t,
            Err(e) => {
                if let (Ok(empty), Ok(st)) = (lua.create_table(), lua.create_table())
                    && let (Ok(mk), Ok(sk)) = (
                        lua.create_registry_value(empty),
                        lua.create_registry_value(st),
                    )
                {
                    self.inner = Some(LuaScriptInner {
                        lua,
                        module_key: mk,
                        state_key: sk,
                        page_stack: None,
                        page_states: HashMap::new(),
                        init_called: false,
                        width,
                        height,
                        fps,
                        accum_dt: 1.0,
                        elapsed: 0.0,
                        last_error: Some(e.to_string()),
                    });
                }
                return;
            }
        };
        let (page_stack, page_err) = match validate_and_build_page_stack(&self.owner_name, &fx_tbl)
        {
            Ok(st) => (st, None),
            Err(err) => (None, Some(err)),
        };
        let resolved_fps = fx_tbl.get::<u32>("fps").unwrap_or(fps).clamp(1, 60);
        let Ok(module_key) = lua.create_registry_value(fx_tbl) else {
            return;
        };
        let Ok(state_tbl) = lua.create_table() else {
            return;
        };
        let Ok(state_key) = lua.create_registry_value(state_tbl) else {
            return;
        };
        self.inner = Some(LuaScriptInner {
            lua,
            module_key,
            state_key,
            page_stack,
            page_states: HashMap::new(),
            init_called: false,
            width,
            height,
            fps: resolved_fps,
            accum_dt: 1.0,
            elapsed: 0.0,
            last_error: page_err,
        });
    }

    fn initialize_with_spec(&mut self, spec: &LuaEffectSpec, width: u16, height: u16) {
        let lua = Lua::new();
        lua.set_app_data(crate::render::ResourceTracker::for_container(
            &self.owner_name,
        ));
        if configure_lua_vm(&lua, None).is_err() {
            return;
        }

        let Some(mod_name) = crate::lua::resolve_canvas_module_name(&spec.name) else {
            self.inner = None;
            return;
        };

        let Ok(opts) = lua.create_table() else {
            return;
        };
        let _ = opts.set("fps", spec.fps);
        let _ = opts.set("density", spec.density);
        let _ = opts.set("speed", spec.speed);
        if let Some(c) = &spec.color {
            let _ = opts.set("color", c.as_str());
        }
        if let Some(hc) = &spec.head_color {
            let _ = opts.set("head_color", hc.as_str());
        }
        if let Some(cs) = &spec.charset {
            let _ = opts.set("charset", cs.as_str());
        }
        if let Some(sp) = spec.spacing {
            let _ = opts.set("spacing", sp);
        }
        if let Some(cg) = &spec.char_glyph {
            let _ = opts.set("char", cg.as_str());
        }
        if let Some(cnt) = spec.count {
            let _ = opts.set("count", cnt);
        }
        // Provide compatible animation-API stubs (`ui.reveal`, `screen`, `math`) so both
        // `effects.*` and `animations.*` modules execute uniformly on any target Canvas.
        if let Ok(ui_tbl) = lua.create_table() {
            if let Ok(f) = lua.create_function(|_, _p: f32| Ok(())) {
                let _ = ui_tbl.set("reveal", f);
            }
            if let Ok(f) = lua.create_function(|_, _cb: Option<Function>| Ok(())) {
                let _ = ui_tbl.set("set_greeting_transform", f);
            }
            let _ = opts.set("ui", ui_tbl);
        }
        if let Ok(screen_tbl) = lua.create_table() {
            let _ = screen_tbl.set(
                "width",
                lua.create_function(move |_, ()| Ok(width)).unwrap(),
            );
            let _ = screen_tbl.set(
                "height",
                lua.create_function(move |_, ()| Ok(height)).unwrap(),
            );
            let _ = opts.set("screen", screen_tbl);
        }
        let _ = crate::lua::canvas::attach_math_helpers(&lua, &opts);

        let load_fn: mlua::Result<Table> = (|| {
            let require: Function = lua.globals().get("require")?;
            let mod_val: Value = require.call(mod_name.as_str())?;
            match mod_val {
                Value::Table(mod_tbl) => {
                    if let Ok(Value::Function(setup)) = mod_tbl.get::<Value>("setup") {
                        setup.call(opts)
                    } else {
                        Ok(mod_tbl)
                    }
                }
                Value::Function(setup) => setup.call(opts),
                _ => Err(mlua::Error::RuntimeError(format!(
                    "Lua effect '{mod_name}' did not return a module table or setup function"
                ))),
            }
        })();

        let fx_tbl = match load_fn {
            Ok(t) => t,
            Err(_) => {
                self.inner = None;
                return;
            }
        };

        let (page_stack, page_err) = match validate_and_build_page_stack(&self.owner_name, &fx_tbl)
        {
            Ok(st) => (st, None),
            Err(err) => (None, Some(err)),
        };
        let fps = fx_tbl.get::<u32>("fps").unwrap_or(spec.fps).clamp(1, 60);
        let Ok(module_key) = lua.create_registry_value(fx_tbl) else {
            return;
        };
        let Ok(state_tbl) = lua.create_table() else {
            return;
        };
        let Ok(state_key) = lua.create_registry_value(state_tbl) else {
            return;
        };

        self.inner = Some(LuaScriptInner {
            lua,
            module_key,
            state_key,
            page_stack,
            page_states: HashMap::new(),
            init_called: false,
            width,
            height,
            fps,
            accum_dt: 1.0,
            elapsed: 0.0,
            last_error: page_err,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn build_script_ctx(
    owner_name: &str,
    owner_description: &str,
    theme_snap: &Theme,
    lua: &Lua,
    w: u16,
    h: u16,
    dt: f32,
    elapsed: f32,
    fps: u32,
    state_tbl: Option<Table>,
) -> mlua::Result<Table> {
    let ctx = lua.create_table()?;
    ctx.set("name", owner_name)?;
    ctx.set("description", owner_description)?;
    ctx.set("width", w)?;
    ctx.set("height", h)?;
    let cell_aspect = 0.5_f64;
    ctx.set("cell_aspect", cell_aspect)?;
    ctx.set(
        "aspect",
        if h == 0 {
            1.0
        } else {
            w as f64 * cell_aspect / h as f64
        },
    )?;
    ctx.set(
        "lod",
        ((w as f64 * h as f64 / 2400.0).sqrt()).clamp(0.0, 1.0),
    )?;
    ctx.set("dt", dt)?;
    ctx.set("t", elapsed)?;
    ctx.set("time", elapsed)?;
    ctx.set("elapsed", elapsed)?;
    ctx.set("fps", fps)?;
    let (foc_id, cap_mode) = focused_render_state();
    let is_focused = foc_id.as_deref() == Some(owner_name);
    ctx.set("focused", is_focused)?;
    ctx.set(
        "capture",
        if is_focused {
            cap_mode.as_str()
        } else {
            "none"
        },
    )?;
    ctx.set("scroll", canvas_scroll(owner_name))?;
    let owner_key = owner_name.to_string();
    let set_scroll_max_fn = lua.create_function(move |_, max_val: usize| {
        report_canvas_scroll_max(&owner_key, max_val);
        Ok(())
    })?;
    ctx.set("set_scroll_max", set_scroll_max_fn)?;
    ctx.set("scroll_x", canvas_scroll_x(owner_name))?;
    let owner_key_x = owner_name.to_string();
    let set_scroll_x_max_fn = lua.create_function(move |_, max_val: usize| {
        report_canvas_scroll_x_max(&owner_key_x, max_val);
        Ok(())
    })?;
    ctx.set("set_scroll_x_max", set_scroll_x_max_fn)?;
    ctx.set(
        "text_width",
        lua.create_function(|_, s: String| {
            use unicode_width::UnicodeWidthStr;
            Ok(s.width())
        })?,
    )?;
    ctx.set(
        "text_window",
        lua.create_function(|_, (s, max_w, scroll_x): (String, usize, Option<usize>)| {
            Ok(crate::ui::widgets::slice_horizontal_window(
                &s,
                max_w,
                scroll_x.unwrap_or(0),
            ))
        })?,
    )?;
    if let Some(st) = state_tbl {
        ctx.set("state", st)?;
    }
    ctx.set("theme", build_theme_lua_table(lua, theme_snap)?)?;
    crate::lua::metrics::attach_to_context(lua, &ctx)?;
    attach_math_helpers(lua, &ctx)?;
    Ok(ctx)
}

// Hosts a Lua effect module (`effects.<name>`) behind EgoTop's `BackgroundEffect` trait,
// rendering strictly onto the background's exclusive `CanvasBuffer` at its configured FPS.

/// Normalized interaction event delivered to a container's `M.on_event(ev, ctx)` callback.
#[derive(Debug, Clone)]
pub enum LuaInteractionEvent {
    Focus,
    Blur,
    Text(String),
    Paste(String),
    Key {
        key: String,
        mods: crate::terminal::input::NormalizedMods,
        repeat: bool,
    },
    Mouse {
        kind: &'static str,
        button: &'static str,
        x: i32,
        y: i32,
        mods: crate::terminal::input::NormalizedMods,
        clicks: u8,
        delta_y: i32,
        region: Option<String>,
        region_data: Option<serde_json::Value>,
    },
}

/// Safe allowlisted actions queued by a Lua `on_event` handler for execution by `App`.
#[derive(Debug, Clone, PartialEq)]
pub enum LuaHandlerAction {
    SetCapture(crate::ui::interaction::CaptureMode),
    Focus(String),
    RequestRedraw,
    SetScroll(usize),
    RunCommand(String),
    PageNavigated,
}

/// Outcome of invoking a container's Lua `on_event(ev, ctx)` handler.
#[derive(Debug, Clone, Default)]
pub struct LuaEventDispatchOutcome {
    pub handled_by_script: bool,
    pub consumed: bool,
    pub actions: Vec<LuaHandlerAction>,
    pub diagnostics: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
enum PendingPageNav {
    Push {
        page_name: String,
        params: Option<serde_json::Value>,
    },
    Pop,
    Replace {
        page_name: String,
        params: Option<serde_json::Value>,
    },
}

fn attach_page_ctx_fields(
    lua: &Lua,
    ctx: &Table,
    page_stack: Option<&PageStack>,
    page_states: &mut HashMap<u64, RegistryKey>,
) -> mlua::Result<()> {
    if let Some(stack) = page_stack {
        let top = stack.top();
        ctx.set("page", top.page_name.as_str())?;
        ctx.set("depth", stack.depth())?;
        match &top.params {
            Some(pv) => ctx.set("params", json_to_lua_value(lua, pv)?)?,
            None => ctx.set("params", Value::Nil)?,
        }
        let ps = get_or_create_page_state(lua, page_states, top.id)?;
        ctx.set("page_state", ps)?;
    } else {
        ctx.set("page", Value::Nil)?;
        ctx.set("params", Value::Nil)?;
        ctx.set("depth", 1usize)?;
        let ps = get_or_create_page_state(lua, page_states, 0)?;
        ctx.set("page_state", ps)?;
    }
    Ok(())
}

/// Validates that `cmd` is inside the v1 `ctx.run_command` allowlist (`:colorscheme` or `:layout` ONLY).
pub fn validate_allowlisted_run_command(cmd: &str) -> Result<String, String> {
    let trimmed = cmd.trim();
    let stripped = trimmed.strip_prefix(':').unwrap_or(trimmed).trim();
    let mut parts = stripped.split_whitespace();
    let head = parts.next().unwrap_or("").to_ascii_lowercase();
    match head.as_str() {
        "colorscheme" | "layout" => {
            if parts.next().is_none() {
                Err(format!("ctx.run_command(':{head}') requires an argument"))
            } else {
                Ok(format!(":{stripped}"))
            }
        }
        other => Err(format!(
            "Command ':{other}' is not permitted in ctx.run_command(); v1 allowlist is strictly :colorscheme and :layout"
        )),
    }
}

impl LuaCanvasInstance {
    /// Hit-tests local `(x, y)` coordinates against interactive regions registered during render.
    pub fn hit_test_region(
        &self,
        local_x: i32,
        local_y: i32,
        scroll_offset: usize,
    ) -> Option<crate::lua::canvas::InteractiveRegion> {
        self.canvas_buf
            .lock()
            .ok()?
            .hit_test_region(local_x, local_y, scroll_offset)
            .cloned()
    }

    /// Replaces the `egotop.processes` binding on this instance's Lua VM with a custom monitor
    /// (useful for deterministic process-list & details page testing).
    pub fn set_process_monitor(&mut self, monitor: Arc<crate::system::processes::ProcessMonitor>) {
        if let Some(inner) = self.inner.as_mut()
            && let Ok(egotop) = inner.lua.globals().get::<Table>("egotop")
        {
            let _ = crate::lua::processes::register_process_api_with_monitor(
                &inner.lua, &egotop, monitor,
            );
        }
    }

    /// Immediately clears all clickable regions on this container's canvas.
    pub fn invalidate_regions(&self) {
        if let Ok(mut guard) = self.canvas_buf.lock() {
            guard.clear_regions();
        }
    }

    /// Current page stack depth (`1` for non-paged containers or root page).
    pub fn page_depth(&self) -> usize {
        self.inner
            .as_ref()
            .and_then(|i| i.page_stack.as_ref())
            .map(PageStack::depth)
            .unwrap_or(1)
    }

    /// Current active page name (`None` for non-paged containers).
    pub fn current_page_name(&self) -> Option<String> {
        self.inner
            .as_ref()
            .and_then(|i| i.page_stack.as_ref())
            .map(|s| s.top().page_name.clone())
    }

    /// Current active frame ID (`0` for non-paged containers).
    pub fn current_frame_id(&self) -> u64 {
        self.inner
            .as_ref()
            .and_then(|i| i.page_stack.as_ref())
            .map(|s| s.top().id)
            .unwrap_or(0)
    }

    /// Snapshots the page stack with up-to-date per-frame scroll offsets for hot-reload preservation.
    pub fn snapshot_page_stack(&self) -> Option<Vec<PageStackSnapshotFrame>> {
        let stack = self.inner.as_ref()?.page_stack.as_ref()?;
        let frames = stack
            .frames()
            .iter()
            .map(|f| PageStackSnapshotFrame {
                page_name: f.page_name.clone(),
                params: f.params.clone(),
                scroll_offset: canvas_frame_scroll(&self.owner_name, f.id),
            })
            .collect();
        Some(frames)
    }

    /// Engine-level pop (e.g. triggered by `Esc` when handler did not consume and depth > 1).
    /// Restores previous frame's scroll, drops popped frame's `page_state`, and invalidates regions.
    pub fn pop_page(&mut self) -> bool {
        let Some(inner) = self.inner.as_mut() else {
            return false;
        };
        let Some(stack) = inner.page_stack.as_mut() else {
            return false;
        };
        let Some(popped) = stack.pop() else {
            return false;
        };
        inner.page_states.remove(&popped.id);
        remove_canvas_frame_scroll(&self.owner_name, popped.id);
        let new_top_id = stack.top().id;
        set_active_canvas_frame(&self.owner_name, new_top_id, None);
        self.invalidate_regions();
        true
    }

    /// Invokes the active page's (or container's) `on_event(ev, ctx)` under strict per-invocation limits.
    /// Navigation actions (`ctx.push`, `ctx.pop`, `ctx.replace`) are applied AFTER the handler returns,
    /// with at most one navigation action per invocation.
    pub fn dispatch_event(
        &mut self,
        ev: &LuaInteractionEvent,
        focused: bool,
        capture: crate::ui::interaction::CaptureMode,
    ) -> LuaEventDispatchOutcome {
        let Some(inner) = self.inner.as_mut() else {
            return LuaEventDispatchOutcome::default();
        };
        let Ok(fx) = inner.lua.registry_value::<Table>(&inner.module_key) else {
            return LuaEventDispatchOutcome::default();
        };
        let Ok(st) = inner.lua.registry_value::<Table>(&inner.state_key) else {
            return LuaEventDispatchOutcome::default();
        };

        // Ensure M.init(ctx) ran at least once before first event
        if !inner.init_called {
            inner.init_called = true;
            if let Ok(Value::Function(init_fn)) = fx.get::<Value>("init")
                && let Ok(init_ctx) = build_script_ctx(
                    &self.owner_name,
                    &self.owner_description,
                    &self.theme_snapshot,
                    &inner.lua,
                    inner.width,
                    inner.height,
                    0.0,
                    inner.elapsed,
                    inner.fps,
                    Some(st.clone()),
                )
            {
                let _ = attach_page_ctx_fields(
                    &inner.lua,
                    &init_ctx,
                    inner.page_stack.as_ref(),
                    &mut inner.page_states,
                );
                let _ = crate::lua::editor::run_with_invocation_limits(
                    &inner.lua,
                    crate::lua::editor::HANDLER_INSTRUCTION_BUDGET,
                    crate::lua::editor::INVOCATION_WALL_TIMEOUT_MS,
                    || init_fn.call::<()>(init_ctx),
                );
            }
        }

        let Some(on_event_fn) = resolve_active_on_event_fn(&fx, inner.page_stack.as_ref()) else {
            return LuaEventDispatchOutcome::default();
        };

        let actions: Arc<Mutex<Vec<LuaHandlerAction>>> = Arc::new(Mutex::new(Vec::new()));
        let pending_nav: Arc<Mutex<Option<PendingPageNav>>> = Arc::new(Mutex::new(None));
        let nav_diags: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let valid_pages_snap: BTreeSet<String> = inner
            .page_stack
            .as_ref()
            .map(|s| s.valid_pages().clone())
            .unwrap_or_default();
        let current_depth = inner.page_stack.as_ref().map(PageStack::depth).unwrap_or(1);
        let has_pages = inner.page_stack.is_some();

        let Ok(ctx) = build_script_ctx(
            &self.owner_name,
            &self.owner_description,
            &self.theme_snapshot,
            &inner.lua,
            inner.width,
            inner.height,
            0.0,
            inner.elapsed,
            inner.fps,
            Some(st),
        ) else {
            return LuaEventDispatchOutcome::default();
        };

        let _ = attach_page_ctx_fields(
            &inner.lua,
            &ctx,
            inner.page_stack.as_ref(),
            &mut inner.page_states,
        );
        let _ = ctx.set("focused", focused);
        let _ = ctx.set("capture", capture.as_str());

        // Page stack navigation callbacks: ctx.push, ctx.pop, ctx.replace
        {
            let pnav = Arc::clone(&pending_nav);
            let diags = Arc::clone(&nav_diags);
            let vpages = valid_pages_snap.clone();
            let _ = ctx.set(
                "push",
                inner
                    .lua
                    .create_function(move |_, (name, params): (String, Option<Value>)| {
                        let mut slot = pnav.lock().unwrap();
                        if slot.is_some() {
                            diags.lock().unwrap().push(format!(
                                "Only one navigation action is allowed per handler invocation; ignoring ctx.push('{name}')"
                            ));
                            return Ok(false);
                        }
                        if !has_pages || !vpages.contains(&name) {
                            diags.lock().unwrap().push(format!(
                                "Unknown page '{name}' in ctx.push(); navigation ignored"
                            ));
                            return Ok(false);
                        }
                        if current_depth >= MAX_PAGE_DEPTH {
                            diags.lock().unwrap().push(format!(
                                "Page stack depth limit ({MAX_PAGE_DEPTH}) exceeded; ctx.push('{name}') ignored"
                            ));
                            return Ok(false);
                        }
                        let parsed_params = match params {
                            Some(v) => match validate_lua_page_params(v) {
                                Ok(p) => p,
                                Err(msg) => {
                                    diags.lock().unwrap().push(msg);
                                    return Ok(false);
                                }
                            },
                            None => None,
                        };
                        *slot = Some(PendingPageNav::Push {
                            page_name: name,
                            params: parsed_params,
                        });
                        Ok(true)
                    })
                    .unwrap(),
            );
        }
        {
            let pnav = Arc::clone(&pending_nav);
            let diags = Arc::clone(&nav_diags);
            let _ = ctx.set(
                "pop",
                inner
                    .lua
                    .create_function(move |_, ()| {
                        let mut slot = pnav.lock().unwrap();
                        if slot.is_some() {
                            diags.lock().unwrap().push(
                                "Only one navigation action is allowed per handler invocation; ignoring ctx.pop()"
                                    .to_string(),
                            );
                            return Ok(false);
                        }
                        if !has_pages || current_depth <= 1 {
                            return Ok(false);
                        }
                        *slot = Some(PendingPageNav::Pop);
                        Ok(true)
                    })
                    .unwrap(),
            );
        }
        {
            let pnav = Arc::clone(&pending_nav);
            let diags = Arc::clone(&nav_diags);
            let vpages = valid_pages_snap;
            let _ = ctx.set(
                "replace",
                inner
                    .lua
                    .create_function(move |_, (name, params): (String, Option<Value>)| {
                        let mut slot = pnav.lock().unwrap();
                        if slot.is_some() {
                            diags.lock().unwrap().push(format!(
                                "Only one navigation action is allowed per handler invocation; ignoring ctx.replace('{name}')"
                            ));
                            return Ok(false);
                        }
                        if !has_pages || !vpages.contains(&name) {
                            diags.lock().unwrap().push(format!(
                                "Unknown page '{name}' in ctx.replace(); navigation ignored"
                            ));
                            return Ok(false);
                        }
                        let parsed_params = match params {
                            Some(v) => match validate_lua_page_params(v) {
                                Ok(p) => p,
                                Err(msg) => {
                                    diags.lock().unwrap().push(msg);
                                    return Ok(false);
                                }
                            },
                            None => None,
                        };
                        *slot = Some(PendingPageNav::Replace {
                            page_name: name,
                            params: parsed_params,
                        });
                        Ok(true)
                    })
                    .unwrap(),
            );
        }

        // Allowlisted action callbacks
        {
            let q = Arc::clone(&actions);
            let _ = ctx.set(
                "set_capture",
                inner
                    .lua
                    .create_function(move |_, mode: String| {
                        let parsed = crate::ui::interaction::CaptureMode::parse(&mode)
                            .map_err(mlua::Error::runtime)?;
                        q.lock().unwrap().push(LuaHandlerAction::SetCapture(parsed));
                        Ok(())
                    })
                    .unwrap(),
            );
        }
        {
            let q = Arc::clone(&actions);
            let _ = ctx.set(
                "focus",
                inner
                    .lua
                    .create_function(move |_, target: String| {
                        q.lock().unwrap().push(LuaHandlerAction::Focus(target));
                        Ok(())
                    })
                    .unwrap(),
            );
        }
        {
            let q = Arc::clone(&actions);
            let _ = ctx.set(
                "request_redraw",
                inner
                    .lua
                    .create_function(move |_, ()| {
                        q.lock().unwrap().push(LuaHandlerAction::RequestRedraw);
                        Ok(())
                    })
                    .unwrap(),
            );
        }
        {
            let q = Arc::clone(&actions);
            let owner = self.owner_name.clone();
            let _ = ctx.set(
                "set_scroll",
                inner
                    .lua
                    .create_function(move |_, offset: usize| {
                        set_canvas_scroll(&owner, offset);
                        q.lock().unwrap().push(LuaHandlerAction::SetScroll(offset));
                        Ok(())
                    })
                    .unwrap(),
            );
        }
        {
            let q = Arc::clone(&actions);
            let _ = ctx.set(
                "run_command",
                inner
                    .lua
                    .create_function(move |_, cmd: String| {
                        let validated =
                            validate_allowlisted_run_command(&cmd).map_err(mlua::Error::runtime)?;
                        q.lock()
                            .unwrap()
                            .push(LuaHandlerAction::RunCommand(validated));
                        Ok(())
                    })
                    .unwrap(),
            );
        }

        // Build event Lua table
        let Ok(ev_tbl) = build_lua_event_table(&inner.lua, ev) else {
            return LuaEventDispatchOutcome::default();
        };

        let call_res = crate::lua::editor::run_with_invocation_limits(
            &inner.lua,
            crate::lua::editor::HANDLER_INSTRUCTION_BUDGET,
            crate::lua::editor::INVOCATION_WALL_TIMEOUT_MS,
            || on_event_fn.call::<Value>((ev_tbl, ctx)),
        );

        let mut collected = actions.lock().unwrap().clone();
        let mut diagnostics = nav_diags.lock().unwrap().clone();
        let queued_nav = pending_nav.lock().unwrap().take();

        match call_res {
            Ok(ret_val) => {
                // Apply deferred page navigation AFTER handler returns (zero reentrancy)
                if let Some(nav) = queued_nav
                    && let Some(stack) = inner.page_stack.as_mut()
                {
                    let mut navigated = false;
                    match nav {
                        PendingPageNav::Push { page_name, params } => {
                            match stack.push(&page_name, params) {
                                Ok(new_id) => {
                                    set_active_canvas_frame(&self.owner_name, new_id, Some(0));
                                    navigated = true;
                                }
                                Err(msg) => diagnostics.push(msg),
                            }
                        }
                        PendingPageNav::Pop => {
                            if let Some(popped) = stack.pop() {
                                inner.page_states.remove(&popped.id);
                                remove_canvas_frame_scroll(&self.owner_name, popped.id);
                                let new_top = stack.top().id;
                                set_active_canvas_frame(&self.owner_name, new_top, None);
                                navigated = true;
                            }
                        }
                        PendingPageNav::Replace { page_name, params } => {
                            match stack.replace(&page_name, params) {
                                Ok((old_id, new_id)) => {
                                    inner.page_states.remove(&old_id);
                                    remove_canvas_frame_scroll(&self.owner_name, old_id);
                                    set_active_canvas_frame(&self.owner_name, new_id, Some(0));
                                    navigated = true;
                                }
                                Err(msg) => diagnostics.push(msg),
                            }
                        }
                    }
                    if navigated {
                        if let Ok(mut guard) = self.canvas_buf.lock() {
                            guard.clear_regions();
                        }
                        collected.push(LuaHandlerAction::PageNavigated);
                    }
                }

                LuaEventDispatchOutcome {
                    handled_by_script: true,
                    consumed: matches!(ret_val, Value::Boolean(true)),
                    actions: collected,
                    diagnostics,
                    error: None,
                }
            }
            Err(e) => {
                let msg = e.to_string();
                inner.last_error = Some(msg.clone());
                LuaEventDispatchOutcome {
                    handled_by_script: true,
                    consumed: false,
                    actions: Vec::new(),
                    diagnostics,
                    error: Some(msg),
                }
            }
        }
    }
}

fn build_lua_event_table(lua: &Lua, ev: &LuaInteractionEvent) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    match ev {
        LuaInteractionEvent::Focus => {
            t.set("type", "focus")?;
        }
        LuaInteractionEvent::Blur => {
            t.set("type", "blur")?;
        }
        LuaInteractionEvent::Text(text) => {
            t.set("type", "text")?;
            t.set("text", text.as_str())?;
        }
        LuaInteractionEvent::Paste(text) => {
            t.set("type", "paste")?;
            t.set("text", text.as_str())?;
        }
        LuaInteractionEvent::Key { key, mods, repeat } => {
            t.set("type", "key")?;
            t.set("key", key.as_str())?;
            t.set("repeat", *repeat)?;
            let mt = lua.create_table()?;
            mt.set("ctrl", mods.ctrl)?;
            mt.set("alt", mods.alt)?;
            mt.set("shift", mods.shift)?;
            mt.set("super", mods.super_key)?;
            t.set("mods", mt)?;
        }
        LuaInteractionEvent::Mouse {
            kind,
            button,
            x,
            y,
            mods,
            clicks,
            delta_y,
            region,
            region_data,
        } => {
            t.set("type", "mouse")?;
            t.set("kind", *kind)?;
            t.set("button", *button)?;
            t.set("x", *x)?;
            t.set("y", *y)?;
            t.set("clicks", *clicks)?;
            t.set("delta_y", *delta_y)?;
            if let Some(r) = region {
                t.set("region", r.as_str())?;
            }
            if let Some(d) = region_data
                && let Ok(lv) = mlua::LuaSerdeExt::to_value(lua, d)
            {
                t.set("region_data", lv)?;
            }
            let mt = lua.create_table()?;
            mt.set("ctrl", mods.ctrl)?;
            mt.set("alt", mods.alt)?;
            mt.set("shift", mods.shift)?;
            mt.set("super", mods.super_key)?;
            t.set("mods", mt)?;
        }
    }
    Ok(t)
}

pub struct LuaEffectAdapter {
    spec: LuaEffectSpec,
    host: LuaCanvasInstance,
}

impl LuaEffectAdapter {
    pub fn from_spec(spec: LuaEffectSpec, width: u16, height: u16, theme: Theme) -> Self {
        let host = LuaCanvasInstance::from_spec_named(
            "background",
            format!("Independent background effect '{}'", spec.name),
            &spec,
            width,
            height,
            theme,
        );
        Self { spec, host }
    }

    pub fn from_effect_name(
        name: &str,
        width: u16,
        height: u16,
        cfg: &BackgroundConfig,
        theme: Theme,
    ) -> Self {
        let spec = LuaEffectSpec {
            name: name.to_string(),
            fps: 30,
            density: cfg.density,
            speed: cfg.speed,
            color: None,
            head_color: None,
            charset: None,
            spacing: None,
            char_glyph: None,
            count: None,
        };
        Self::from_spec(spec, width, height, theme)
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.host.set_theme(theme);
    }

    pub fn last_error(&self) -> Option<&str> {
        self.host.last_error()
    }

    pub fn name(&self) -> &str {
        &self.spec.name
    }
}

impl BackgroundEffect for LuaEffectAdapter {
    fn kind(&self) -> EffectKind {
        match self.spec.name.to_ascii_lowercase().as_str() {
            "matrix" | "matrix_rain" => EffectKind::Matrix,
            "water" | "waves" => EffectKind::Water,
            "particles" => EffectKind::Particles,
            "scanlines" => EffectKind::Scanlines,
            _ => EffectKind::None,
        }
    }

    fn resize(&mut self, width: u16, height: u16, _cfg: &BackgroundConfig) {
        self.host.resize(width, height);
    }

    fn update(&mut self, dt_secs: f32, cfg: &BackgroundConfig) {
        if !cfg.enabled {
            self.host.clear_buffer();
            return;
        }
        self.host.update(dt_secs, cfg.speed);
    }

    fn render(&self, buf: &mut Buffer, area: Rect, cfg: &BackgroundConfig, theme: &Theme) {
        if !cfg.enabled || area.width == 0 || area.height == 0 {
            return;
        }
        self.host.render(buf, area, theme);
    }
}

#[cfg(test)]
mod inline_context_tests {
    use super::*;

    #[test]
    fn inline_canvas_callback_gets_live_metrics_and_declared_panel_state() {
        let source_lua = Lua::new();
        let render = source_lua
            .load(
                r#"
                return function(canvas, ctx)
                    assert(type(ctx.sys) == "table")
                    assert(type(ctx.metrics.cpu) == "table")
                    assert(type(egotop.sys().network.interfaces) == "table")
                    assert(ctx.state.fields[1] == "cpu")
                    canvas:text(0, 0, "metrics-ready")
                end
                "#,
            )
            .eval::<Function>()
            .unwrap();
        let inline = InlineLuaScript {
            render_chunk: Some(render.dump(false)),
            fields: Some(vec!["cpu".into()]),
            ..InlineLuaScript::default()
        };
        let theme = Theme::from_config(&crate::config::ThemeConfig::default());
        let mut instance = LuaCanvasInstance::from_inline_named(
            "metrics-test",
            "Metrics callback test",
            &inline,
            24,
            4,
            30,
            theme.clone(),
        );

        instance.update(0.05, 1.0);
        assert_eq!(instance.last_error(), None);

        let mut buffer = Buffer::empty(Rect::new(0, 0, 24, 4));
        instance.render(&mut buffer, Rect::new(0, 0, 24, 4), &theme);
        let rendered = (0..24)
            .map(|x| buffer[(x, 0)].symbol())
            .collect::<Vec<_>>()
            .concat();
        assert!(rendered.contains("metrics-ready"));
    }

    #[test]
    fn telemetry_constructor_produces_an_executable_panel() {
        let bundle = crate::lua::load_lua_config_str(
            r#"
            local registry = egotop.container_registry()
            registry:register("panel", {
                content = egotop.telemetry({ "os", "cpu_usage", "ram" }),
            })
            registry:start({ "panel" })
            "#,
            "telemetry-runtime-test",
            None,
        )
        .expect("telemetry config should load");
        let panel = bundle.config.ui.containers.first().unwrap();
        let mut instance = LuaCanvasInstance::from_inline_named(
            "panel",
            "Telemetry constructor runtime test",
            panel.inline_lua.as_ref().unwrap(),
            64,
            12,
            30,
            bundle.theme.clone(),
        );
        instance.update(0.05, 1.0);
        assert_eq!(instance.last_error(), None);
    }

    #[test]
    fn built_in_telemetry_panel_runs_after_callback_isolation() {
        let bundle = crate::lua::load_lua_config_str(
            crate::lua::builtins::DEFAULT_EGOTOP_LUA,
            "embedded-egotop-test",
            None,
        )
        .expect("default Lua config should load");
        let panel = bundle
            .config
            .ui
            .containers
            .iter()
            .find(|container| container.name == "system")
            .expect("default system panel should be registered");
        let inline = panel
            .inline_lua
            .as_ref()
            .expect("system panel should own inline callbacks");
        let mut instance = LuaCanvasInstance::from_inline_named(
            "system",
            "Default telemetry panel",
            inline,
            64,
            24,
            30,
            bundle.theme.clone(),
        );
        instance.update(0.05, 1.0);
        assert_eq!(instance.last_error(), None);
    }

    #[test]
    fn horizontal_scroll_adjusts_clamps_and_resets_per_container() {
        let owner = "__test_scroll_x_owner__";
        reset_canvas_scroll_x(owner);
        report_canvas_scroll_x_max(owner, 10);
        assert_eq!(canvas_scroll_x(owner), 0);

        adjust_canvas_scroll_x(owner, 4);
        assert_eq!(canvas_scroll_x(owner), 4);

        adjust_canvas_scroll_x(owner, 20);
        assert_eq!(canvas_scroll_x(owner), 10);

        adjust_canvas_scroll_x(owner, -3);
        assert_eq!(canvas_scroll_x(owner), 7);

        report_canvas_scroll_x_max(owner, 5);
        assert_eq!(canvas_scroll_x(owner), 5);

        reset_canvas_scroll_x(owner);
        assert_eq!(canvas_scroll_x(owner), 0);
    }
}
