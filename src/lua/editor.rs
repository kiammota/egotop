//! Native Lua `egotop.line_editor(opts)`, `egotop.fuzzy(query, items, opts)`,
//! reload-persistent editor state store, and per-invocation Lua sandbox limits.

use crate::command::completion::fuzzy_score;
use crate::config::schema::{InputCursorConfig, InputCursorStyle};
use crate::lua::api::validate_allowed_keys;
use mlua::{Function, HookTriggers, Lua, RegistryKey, Table, UserData, UserDataMethods, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const HANDLER_INSTRUCTION_BUDGET: u64 = 100_000;
pub const RENDER_INSTRUCTION_BUDGET: u64 = 5_000_000;
pub const FILTER_INSTRUCTION_BUDGET: u64 = 200_000;
pub const INVOCATION_WALL_TIMEOUT_MS: u64 = 100;

/// Runs a Lua callback under strict per-invocation instruction and wall-clock limits,
/// then restores/removes the VM hook so normal execution is unaffected.
pub fn run_with_invocation_limits<T, F>(
    lua: &Lua,
    max_instructions: u64,
    timeout_ms: u64,
    f: F,
) -> mlua::Result<T>
where
    F: FnOnce() -> mlua::Result<T>,
{
    let step: u32 = 1000;
    let count = Arc::new(AtomicU64::new(0));
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let count_hook = Arc::clone(&count);

    let _ = lua.set_hook(
        HookTriggers::new().every_nth_instruction(step),
        move |_lua, _debug| {
            let total = count_hook.fetch_add(step as u64, Ordering::Relaxed) + step as u64;
            if total > max_instructions {
                return Err(mlua::Error::runtime(format!(
                    "Lua handler exceeded instruction budget ({max_instructions} instructions)"
                )));
            }
            if Instant::now() >= deadline {
                return Err(mlua::Error::runtime(format!(
                    "Lua handler exceeded wall-clock safety limit ({timeout_ms} ms)"
                )));
            }
            Ok(mlua::VmState::Continue)
        },
    );

    let res = f();
    lua.remove_hook();
    res
}

static DEFAULT_INPUT_CURSOR: OnceLock<RwLock<InputCursorConfig>> = OnceLock::new();

pub fn set_default_input_cursor(cfg: InputCursorConfig) {
    let lock = DEFAULT_INPUT_CURSOR.get_or_init(|| RwLock::new(InputCursorConfig::default()));
    if let Ok(mut g) = lock.write() {
        *g = cfg;
    }
}

pub fn default_input_cursor() -> InputCursorConfig {
    DEFAULT_INPUT_CURSOR
        .get_or_init(|| RwLock::new(InputCursorConfig::default()))
        .read()
        .map(|g| *g)
        .unwrap_or_default()
}

// ── Reload-Persistent Editor State Store ───────────────────────────────────────

static EDITOR_STORE: OnceLock<Mutex<HashMap<String, (String, usize)>>> = OnceLock::new();

fn editor_store() -> &'static Mutex<HashMap<String, (String, usize)>> {
    EDITOR_STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn save_persisted_editor_state(id: &str, value: &str, cursor: usize) {
    if let Ok(mut guard) = editor_store().lock() {
        guard.insert(id.to_string(), (value.to_string(), cursor));
    }
}

pub fn load_persisted_editor_state(id: &str) -> Option<(String, usize)> {
    editor_store().lock().ok()?.get(id).cloned()
}

pub fn clear_persisted_editor_state(id: &str) {
    if let Ok(mut guard) = editor_store().lock() {
        guard.remove(id);
    }
}

// ── Zero-Dependency Unicode Grapheme Cluster Splitter ──────────────────────────

fn is_combining_or_extend(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x0300..=0x036F
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0x1F3FB..=0x1F3FF
            | 0xE0100..=0xE01EF
    ) || (ch != '\u{200D}' && !ch.is_control() && UnicodeWidthChar::width(ch) == Some(0))
}

fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1F1E6..=0x1F1FF)
}

/// Splits a UTF-8 string into extended grapheme clusters (handling Latin/ABNT2 combining accents,
/// variation selectors, emoji skin tones, ZWJ sequences, and regional flag pairs).
pub fn split_graphemes(s: &str) -> Vec<String> {
    let mut clusters: Vec<String> = Vec::new();
    let mut chars = s.chars().peekable();

    while let Some(ch) = chars.next() {
        let mut cluster = String::new();
        cluster.push(ch);

        // Pair two regional indicator symbols into one flag grapheme
        if is_regional_indicator(ch)
            && chars.peek().copied().is_some_and(is_regional_indicator)
            && let Some(next_ri) = chars.next()
        {
            cluster.push(next_ri);
        }

        // Attach following combining marks, variation selectors, skin tones, and ZWJ chains
        loop {
            match chars.peek().copied() {
                Some('\u{200D}') => {
                    cluster.push(chars.next().unwrap());
                    if let Some(joined) = chars.next() {
                        cluster.push(joined);
                    }
                }
                Some(next_ch) if is_combining_or_extend(next_ch) => {
                    cluster.push(chars.next().unwrap());
                }
                _ => break,
            }
        }

        clusters.push(cluster);
    }

    clusters
}

// ── Native Rust Line Editor UserData ───────────────────────────────────────────

struct LineEditorInner {
    persist_id: Option<String>,
    graphemes: Vec<String>,
    cursor: usize,
    placeholder: String,
    max_len: usize,
    cursor_style: InputCursorStyle,
    cursor_blink: bool,
    cursor_blink_ms: u64,
    on_change: Option<RegistryKey>,
    on_submit: Option<RegistryKey>,
    on_cancel: Option<RegistryKey>,
}

impl LineEditorInner {
    fn value(&self) -> String {
        self.graphemes.concat()
    }

    fn cursor_col(&self) -> usize {
        self.graphemes[..self.cursor.min(self.graphemes.len())]
            .iter()
            .map(|g| UnicodeWidthStr::width(g.as_str()))
            .sum()
    }

    fn sync_persist(&self) {
        if let Some(ref id) = self.persist_id {
            save_persisted_editor_state(id, &self.value(), self.cursor);
        }
    }

    fn insert_str(&mut self, text: &str) -> bool {
        // Strip CR/LF in single-line editor
        let sanitized: String = text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        if sanitized.is_empty() {
            return false;
        }
        let incoming = split_graphemes(&sanitized);
        let available = self.max_len.saturating_sub(self.graphemes.len());
        if available == 0 {
            return false;
        }
        let to_insert: Vec<String> = incoming.into_iter().take(available).collect();
        if to_insert.is_empty() {
            return false;
        }
        let n = to_insert.len();
        let pos = self.cursor.min(self.graphemes.len());
        self.graphemes.splice(pos..pos, to_insert);
        self.cursor = pos + n;
        self.sync_persist();
        true
    }

    fn backspace(&mut self) -> bool {
        if self.cursor == 0 || self.graphemes.is_empty() {
            return false;
        }
        let pos = self.cursor.min(self.graphemes.len());
        self.graphemes.remove(pos - 1);
        self.cursor = pos - 1;
        self.sync_persist();
        true
    }

    fn delete(&mut self) -> bool {
        if self.cursor >= self.graphemes.len() {
            return false;
        }
        self.graphemes.remove(self.cursor);
        self.sync_persist();
        true
    }

    fn delete_word_backward(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        let mut pos = self.cursor.min(self.graphemes.len());
        while pos > 0 && self.graphemes[pos - 1].chars().all(char::is_whitespace) {
            pos -= 1;
        }
        while pos > 0 && !self.graphemes[pos - 1].chars().all(char::is_whitespace) {
            pos -= 1;
        }
        self.graphemes.drain(pos..self.cursor);
        self.cursor = pos;
        self.sync_persist();
        true
    }

    fn clear_to_start(&mut self) -> bool {
        if self.cursor == 0 {
            return false;
        }
        self.graphemes.drain(0..self.cursor);
        self.cursor = 0;
        self.sync_persist();
        true
    }
}

/// Single-line Unicode-aware editor exposed to Lua via `egotop.line_editor(opts)`.
pub struct LuaLineEditor {
    inner: Mutex<LineEditorInner>,
}

impl LuaLineEditor {
    fn new(lua: &Lua, opts: Option<Table>) -> mlua::Result<Self> {
        let mut persist_id = None;
        let mut initial_val = String::new();
        let mut placeholder = String::new();
        let mut max_len: usize = 512;
        let mut on_change = None;
        let mut on_submit = None;
        let mut on_cancel = None;
        let def_cur = default_input_cursor();
        let mut cursor_style = def_cur.style;
        let mut cursor_blink = def_cur.blink;
        let mut cursor_blink_ms = def_cur.blink_interval_ms;

        if let Some(tbl) = opts {
            validate_allowed_keys(
                "egotop.line_editor()",
                &tbl,
                &[
                    "id",
                    "value",
                    "placeholder",
                    "max_len",
                    "on_change",
                    "on_submit",
                    "on_cancel",
                    "cursor_style",
                    "cursor_blink",
                    "cursor_blink_ms",
                    "cursor",
                ],
            )?;
            if let Ok(Some(st)) = tbl.get::<Option<String>>("cursor_style") {
                cursor_style = InputCursorStyle::parse(&st).map_err(mlua::Error::runtime)?;
            }
            if let Ok(Some(b)) = tbl.get::<Option<bool>>("cursor_blink") {
                cursor_blink = b;
            }
            if let Ok(Some(ms)) = tbl.get::<Option<u64>>("cursor_blink_ms") {
                cursor_blink_ms = ms.clamp(120, 5000);
            }
            if let Ok(ct) = tbl.get::<Table>("cursor") {
                validate_allowed_keys(
                    "egotop.line_editor().cursor",
                    &ct,
                    &["style", "blink", "blink_ms", "blink_interval_ms"],
                )?;
                if let Ok(Some(st)) = ct.get::<Option<String>>("style") {
                    cursor_style = InputCursorStyle::parse(&st).map_err(mlua::Error::runtime)?;
                }
                if let Ok(Some(b)) = ct.get::<Option<bool>>("blink") {
                    cursor_blink = b;
                }
                if let Ok(Some(ms)) = ct
                    .get::<Option<u64>>("blink_ms")
                    .or_else(|_| ct.get::<Option<u64>>("blink_interval_ms"))
                {
                    cursor_blink_ms = ms.clamp(120, 5000);
                }
            }

            if let Ok(Some(id)) = tbl.get::<Option<String>>("id")
                && !id.is_empty()
            {
                persist_id = Some(id);
            }
            if let Ok(Some(v)) = tbl.get::<Option<String>>("value") {
                initial_val = v;
            }
            if let Ok(Some(ph)) = tbl.get::<Option<String>>("placeholder") {
                placeholder = ph;
            }
            match tbl.get::<Value>("max_len")? {
                Value::Nil => {}
                Value::Integer(n) if n >= 1 => max_len = (n as usize).min(4096),
                _ => {
                    return Err(mlua::Error::runtime(
                        "egotop.line_editor().max_len must be a positive integer",
                    ));
                }
            }
            for (k, slot) in [
                ("on_change", &mut on_change),
                ("on_submit", &mut on_submit),
                ("on_cancel", &mut on_cancel),
            ] {
                match tbl.get::<Value>(k)? {
                    Value::Nil => {}
                    Value::Function(f) => *slot = Some(lua.create_registry_value(f)?),
                    _ => {
                        return Err(mlua::Error::runtime(format!(
                            "egotop.line_editor().{k} must be a function"
                        )));
                    }
                }
            }
        }

        // Restore persisted value & cursor across hot-reload if `id` matches
        let (graphemes, cursor) = if let Some(ref pid) = persist_id
            && let Some((saved_val, saved_cursor)) = load_persisted_editor_state(pid)
        {
            let g = split_graphemes(&saved_val);
            let c = saved_cursor.min(g.len());
            (g, c)
        } else {
            let g = split_graphemes(&initial_val);
            let c = g.len();
            (g, c)
        };

        Ok(Self {
            inner: Mutex::new(LineEditorInner {
                persist_id,
                graphemes,
                cursor,
                placeholder,
                max_len,
                cursor_style,
                cursor_blink,
                cursor_blink_ms,
                on_change,
                on_submit,
                on_cancel,
            }),
        })
    }
}

impl UserData for LuaLineEditor {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("value", |_, this, ()| {
            let inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            Ok(inner.value())
        });

        methods.add_method("placeholder", |_, this, ()| {
            let inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            Ok(inner.placeholder.clone())
        });

        methods.add_method("cursor", |_, this, ()| {
            let inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            Ok(inner.cursor)
        });

        methods.add_method("cursor_style", |_, this, ()| {
            Ok(this.inner.lock().unwrap().cursor_style.as_str().to_string())
        });

        methods.add_method("cursor_blink", |_, this, ()| {
            Ok(this.inner.lock().unwrap().cursor_blink)
        });

        methods.add_method("cursor_blink_ms", |_, this, ()| {
            Ok(this.inner.lock().unwrap().cursor_blink_ms)
        });

        methods.add_method("set_cursor", |_, this, opts: Table| {
            validate_allowed_keys(
                "line_editor:set_cursor()",
                &opts,
                &["style", "blink", "blink_ms", "blink_interval_ms"],
            )?;
            let mut inner = this.inner.lock().unwrap();
            if let Ok(Some(st)) = opts.get::<Option<String>>("style") {
                inner.cursor_style = InputCursorStyle::parse(&st).map_err(mlua::Error::runtime)?;
            }
            if let Ok(Some(b)) = opts.get::<Option<bool>>("blink") {
                inner.cursor_blink = b;
            }
            if let Ok(Some(ms)) = opts
                .get::<Option<u64>>("blink_ms")
                .or_else(|_| opts.get::<Option<u64>>("blink_interval_ms"))
            {
                inner.cursor_blink_ms = ms.clamp(120, 5000);
            }
            Ok(())
        });

        methods.add_method("cursor_glyph", |_, this, time_secs: Option<f64>| {
            let inner = this.inner.lock().unwrap();
            let visible = if !inner.cursor_blink {
                true
            } else {
                let period_s = (inner.cursor_blink_ms.max(120) as f64) / 1000.0;
                let t = time_secs.unwrap_or_else(|| {
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(0.0)
                });
                ((t / period_s).floor() as u64).is_multiple_of(2)
            };
            if visible {
                Ok(inner.cursor_style.glyph().to_string())
            } else {
                Ok(" ".to_string())
            }
        });

        methods.add_method("render_value", |_, this, time_secs: Option<f64>| {
            let inner = this.inner.lock().unwrap();
            let pos = inner.cursor.min(inner.graphemes.len());
            let before = inner.graphemes[..pos].concat();
            let after = inner.graphemes[pos..].concat();
            let visible = if !inner.cursor_blink {
                true
            } else {
                let period_s = (inner.cursor_blink_ms.max(120) as f64) / 1000.0;
                let t = time_secs.unwrap_or_else(|| {
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(0.0)
                });
                ((t / period_s).floor() as u64).is_multiple_of(2)
            };
            let glyph = if visible {
                inner.cursor_style.glyph().to_string()
            } else {
                " ".to_string()
            };
            Ok((before, glyph, after, visible))
        });

        methods.add_method("cursor_col", |_, this, ()| {
            let inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            Ok(inner.cursor_col())
        });

        methods.add_method("set", |_, this, value: String| {
            let mut inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            let g: Vec<String> = split_graphemes(&value)
                .into_iter()
                .take(inner.max_len)
                .collect();
            inner.cursor = g.len();
            inner.graphemes = g;
            inner.sync_persist();
            Ok(())
        });

        methods.add_method("clear", |_, this, ()| {
            let mut inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            inner.graphemes.clear();
            inner.cursor = 0;
            inner.sync_persist();
            Ok(())
        });

        methods.add_method("handle", |lua, this, ev: Table| {
            let ev_type: String = ev.get::<Option<String>>("type")?.unwrap_or_default();
            let mut changed = false;
            let mut value_changed = false;
            let mut fire_submit = false;
            let mut fire_cancel = false;

            let (new_val, on_change_fn, on_submit_fn, on_cancel_fn) = {
                let mut inner = this
                    .inner
                    .lock()
                    .map_err(|e| mlua::Error::runtime(e.to_string()))?;

                match ev_type.as_str() {
                    "text" | "paste" => {
                        if let Ok(text) = ev.get::<String>("text") {
                            if inner.insert_str(&text) {
                                changed = true;
                                value_changed = true;
                            }
                        }
                    }
                    "key" => {
                        let key = ev.get::<Option<String>>("key")?.unwrap_or_default();
                        let ctrl = ev
                            .get::<Option<Table>>("mods")?
                            .and_then(|m| m.get::<bool>("ctrl").ok())
                            .unwrap_or(false);

                        match (ctrl, key.as_str()) {
                            (false, "left") => {
                                if inner.cursor > 0 {
                                    inner.cursor -= 1;
                                    inner.sync_persist();
                                    changed = true;
                                }
                            }
                            (false, "right") => {
                                if inner.cursor < inner.graphemes.len() {
                                    inner.cursor += 1;
                                    inner.sync_persist();
                                    changed = true;
                                }
                            }
                            (false, "home") | (true, "a") => {
                                if inner.cursor != 0 {
                                    inner.cursor = 0;
                                    inner.sync_persist();
                                    changed = true;
                                }
                            }
                            (false, "end") | (true, "e") => {
                                let end = inner.graphemes.len();
                                if inner.cursor != end {
                                    inner.cursor = end;
                                    inner.sync_persist();
                                    changed = true;
                                }
                            }
                            (false, "backspace") => {
                                if inner.backspace() {
                                    changed = true;
                                    value_changed = true;
                                }
                            }
                            (false, "delete") => {
                                if inner.delete() {
                                    changed = true;
                                    value_changed = true;
                                }
                            }
                            (true, "w") => {
                                if inner.delete_word_backward() {
                                    changed = true;
                                    value_changed = true;
                                }
                            }
                            (true, "u") => {
                                if inner.clear_to_start() {
                                    changed = true;
                                    value_changed = true;
                                }
                            }
                            (false, "enter") => {
                                fire_submit = true;
                                changed = true;
                            }
                            (false, "esc") => {
                                fire_cancel = true;
                                changed = true;
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }

                let val = inner.value();
                let oc = if value_changed {
                    inner
                        .on_change
                        .as_ref()
                        .and_then(|k| lua.registry_value::<Function>(k).ok())
                } else {
                    None
                };
                let os = if fire_submit {
                    inner
                        .on_submit
                        .as_ref()
                        .and_then(|k| lua.registry_value::<Function>(k).ok())
                } else {
                    None
                };
                let ocan = if fire_cancel {
                    inner
                        .on_cancel
                        .as_ref()
                        .and_then(|k| lua.registry_value::<Function>(k).ok())
                } else {
                    None
                };
                (val, oc, os, ocan)
            };

            // Invoke user callbacks outside mutex lock to allow re-entrant reads
            if let Some(cb) = on_change_fn {
                cb.call::<()>(new_val.clone())?;
            }
            if let Some(cb) = on_submit_fn {
                cb.call::<()>(new_val)?;
            }
            if let Some(cb) = on_cancel_fn {
                cb.call::<()>(())?;
            }

            Ok(changed)
        });
    }
}

/// Registers `egotop.line_editor(opts?)` and `egotop.fuzzy(query, items, opts?)`.
pub fn register_interaction_helpers(lua: &Lua, egotop: &Table) -> mlua::Result<()> {
    egotop.set(
        "line_editor",
        lua.create_function(|lua, opts: Option<Table>| LuaLineEditor::new(lua, opts))?,
    )?;

    egotop.set(
        "fuzzy",
        lua.create_function(
            |lua, (query, items, opts): (String, Table, Option<Table>)| {
                let mut key_field: Option<String> = None;
                let mut limit: Option<usize> = None;

                if let Some(o) = opts {
                    validate_allowed_keys("egotop.fuzzy()", &o, &["key", "limit"])?;
                    key_field = o.get::<Option<String>>("key")?;
                    match o.get::<Value>("limit")? {
                        Value::Nil => {}
                        Value::Integer(n) if n >= 1 => limit = Some(n as usize),
                        _ => {
                            return Err(mlua::Error::runtime(
                                "egotop.fuzzy().limit must be a positive integer",
                            ));
                        }
                    }
                }

                let trimmed = query.trim();
                let mut scored: Vec<(i32, usize, Value)> = Vec::new();

                for (idx, val_res) in items.sequence_values::<Value>().enumerate() {
                    let val = val_res?;
                    if trimmed.is_empty() {
                        scored.push((0, idx, val));
                        continue;
                    }
                    let candidate_text = match (&key_field, &val) {
                        (Some(k), Value::Table(t)) => t
                            .get::<Value>(k.as_str())
                            .ok()
                            .and_then(|v| match v {
                                Value::String(s) => s.to_str().ok().map(|x| x.to_string()),
                                Value::Integer(n) => Some(n.to_string()),
                                Value::Number(n) => Some(n.to_string()),
                                _ => None,
                            })
                            .unwrap_or_default(),
                        (_, Value::String(s)) => {
                            s.to_str().ok().map(|x| x.to_string()).unwrap_or_default()
                        }
                        _ => String::new(),
                    };
                    if let Some(score) = fuzzy_score(trimmed, &candidate_text) {
                        scored.push((score, idx, val));
                    }
                }

                if !trimmed.is_empty() {
                    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                }
                if let Some(lim) = limit {
                    scored.truncate(lim);
                }

                let out = lua.create_table()?;
                for (i, (_, _, val)) in scored.into_iter().enumerate() {
                    out.set(i + 1, val)?;
                }
                Ok(out)
            },
        )?,
    )?;

    Ok(())
}
