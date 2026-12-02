//! Generic, composable Lua API for process monitoring (`egotop.processes(options)`).
//!
//! Rust handles non-blocking background collection and snapshot consistency; Lua controls
//! field selection, declarative or custom filtering, sorting, limiting, and presentation.

use crate::lua::api::validate_allowed_keys;
use crate::system::format_bytes;
use crate::system::processes::{
    DEFAULT_PROCESS_REFRESH_MS, MAX_PROCESS_REFRESH_MS, MIN_PROCESS_REFRESH_MS, ProcessInfo,
    ProcessMonitor, ProcessSnapshot, global_process_monitor,
};
use mlua::{Function, Lua, RegistryKey, Table, UserData, UserDataMethods, Value};
use std::cmp::Ordering;
use std::sync::{Arc, Mutex};

pub const VALID_PROCESS_FIELDS: &[&str] = &[
    "pid",
    "ppid",
    "name",
    "exe",
    "cpu",
    "memory",
    "memory_human",
    "memory_percent",
    "user",
    "status",
    "threads",
];

pub const VALID_SORT_FIELDS: &[&str] = &[
    "pid",
    "ppid",
    "name",
    "exe",
    "cpu",
    "memory",
    "memory_percent",
    "user",
    "status",
    "threads",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

impl SortOrder {
    fn parse(raw: &str) -> Result<Self, mlua::Error> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "asc" | "ascending" => Ok(Self::Asc),
            "desc" | "descending" => Ok(Self::Desc),
            other => Err(mlua::Error::runtime(format!(
                "Invalid sort order '{other}' in egotop.processes(); expected 'asc' or 'desc'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct DeclarativeFilter {
    name_contains: Option<String>,
    user_contains: Option<String>,
    status_eq: Option<String>,
    pid_eq: Option<u32>,
    min_cpu: Option<f32>,
    min_memory: Option<u64>,
}

impl DeclarativeFilter {
    fn matches(&self, proc_info: &ProcessInfo) -> bool {
        if let Some(pid) = self.pid_eq
            && proc_info.pid != pid
        {
            return false;
        }
        if let Some(ref needle) = self.name_contains
            && !proc_info.name.to_ascii_lowercase().contains(needle)
        {
            return false;
        }
        if let Some(ref needle) = self.user_contains {
            match &proc_info.user {
                Some(u) if u.to_ascii_lowercase().contains(needle) => {}
                _ => return false,
            }
        }
        if let Some(ref st) = self.status_eq
            && proc_info.status.as_str() != st.as_str()
        {
            return false;
        }
        if let Some(min_cpu) = self.min_cpu {
            match proc_info.cpu_percent {
                Some(c) if c >= min_cpu => {}
                _ => return false,
            }
        }
        if let Some(min_mem) = self.min_memory {
            match proc_info.memory_bytes {
                Some(m) if m >= min_mem => {}
                _ => return false,
            }
        }
        true
    }
}

#[derive(Clone)]
enum MonitorSource {
    Global,
    Custom(Arc<ProcessMonitor>),
}

impl MonitorSource {
    fn snapshot(&self) -> Arc<ProcessSnapshot> {
        match self {
            Self::Global => global_process_monitor().snapshot(),
            Self::Custom(m) => m.snapshot(),
        }
    }

    fn set_refresh_interval_ms(&self, ms: u64) {
        match self {
            Self::Global => global_process_monitor().set_refresh_interval_ms(ms),
            Self::Custom(m) => m.set_refresh_interval_ms(ms),
        }
    }
}

struct ProcessViewInner {
    source: MonitorSource,
    refresh_interval_ms: u64,
    fields: Vec<String>,
    sort_field: String,
    sort_order: SortOrder,
    limit: Option<usize>,
    decl_filter: Option<DeclarativeFilter>,
    lua_filter: Option<RegistryKey>,
    cached_generation: Option<u64>,
    cached_result: Option<RegistryKey>,
    last_matched_count: usize,
}

/// Composable Lua handle returned by `egotop.processes(options)`.
pub struct LuaProcessView {
    inner: Mutex<ProcessViewInner>,
}

impl LuaProcessView {
    fn new(lua: &Lua, opts: Option<Table>, source: MonitorSource) -> mlua::Result<Self> {
        let mut refresh_interval_ms = DEFAULT_PROCESS_REFRESH_MS;
        let mut fields: Vec<String> = VALID_PROCESS_FIELDS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let mut sort_field = "cpu".to_string();
        let mut sort_order = SortOrder::Desc;
        let mut limit: Option<usize> = None;
        let mut decl_filter: Option<DeclarativeFilter> = None;
        let mut lua_filter: Option<RegistryKey> = None;

        if let Some(tbl) = opts {
            validate_allowed_keys(
                "egotop.processes()",
                &tbl,
                &[
                    "refresh_interval",
                    "refresh_interval_ms",
                    "fields",
                    "sort",
                    "limit",
                    "filter",
                ],
            )?;

            // refresh_interval / refresh_interval_ms
            let raw_refresh = match tbl.get::<Value>("refresh_interval")? {
                Value::Nil => tbl.get::<Value>("refresh_interval_ms")?,
                other => other,
            };
            if !matches!(raw_refresh, Value::Nil) {
                refresh_interval_ms = parse_refresh_interval_value(raw_refresh)?;
                source.set_refresh_interval_ms(refresh_interval_ms);
            }

            // fields
            match tbl.get::<Value>("fields")? {
                Value::Nil => {}
                Value::Table(ftbl) => {
                    let mut parsed_fields = Vec::new();
                    for item in ftbl.sequence_values::<Value>() {
                        let v = item?;
                        let Value::String(s) = v else {
                            return Err(mlua::Error::runtime(
                                "egotop.processes().fields entries must be strings",
                            ));
                        };
                        let key = s.to_str()?.to_string();
                        if !VALID_PROCESS_FIELDS.contains(&key.as_str()) {
                            return Err(mlua::Error::runtime(format!(
                                "Unknown process field '{key}' in egotop.processes().fields. Valid fields: {}",
                                VALID_PROCESS_FIELDS.join(", ")
                            )));
                        }
                        if !parsed_fields.contains(&key) {
                            parsed_fields.push(key);
                        }
                    }
                    if parsed_fields.is_empty() {
                        return Err(mlua::Error::runtime(
                            "egotop.processes().fields cannot be empty",
                        ));
                    }
                    fields = parsed_fields;
                }
                _ => {
                    return Err(mlua::Error::runtime(
                        "egotop.processes().fields must be an array of field names",
                    ));
                }
            }

            // sort
            match tbl.get::<Value>("sort")? {
                Value::Nil => {}
                Value::Table(stbl) => {
                    validate_allowed_keys("egotop.processes().sort", &stbl, &["field", "order"])?;
                    if let Value::String(f) = stbl.get::<Value>("field")? {
                        let fname = f.to_str()?.to_string();
                        validate_sort_field(&fname)?;
                        sort_field = fname;
                    } else if !matches!(stbl.get::<Value>("field")?, Value::Nil) {
                        return Err(mlua::Error::runtime(
                            "egotop.processes().sort.field must be a string",
                        ));
                    }
                    match stbl.get::<Value>("order")? {
                        Value::Nil => {}
                        Value::String(o) => sort_order = SortOrder::parse(&o.to_str()?)?,
                        _ => {
                            return Err(mlua::Error::runtime(
                                "egotop.processes().sort.order must be 'asc' or 'desc'",
                            ));
                        }
                    }
                }
                _ => {
                    return Err(mlua::Error::runtime(
                        "egotop.processes().sort must be a table { field = ..., order = ... }",
                    ));
                }
            }

            // limit
            match tbl.get::<Value>("limit")? {
                Value::Nil => {}
                other => limit = Some(parse_limit_value(other)?),
            }

            // filter (declarative table OR custom predicate function)
            match tbl.get::<Value>("filter")? {
                Value::Nil => {}
                Value::Function(func) => {
                    lua_filter = Some(lua.create_registry_value(func)?);
                }
                Value::Table(ftbl) => {
                    validate_allowed_keys(
                        "egotop.processes().filter",
                        &ftbl,
                        &["name", "user", "status", "pid", "min_cpu", "min_memory"],
                    )?;
                    let mut df = DeclarativeFilter::default();
                    if let Some(s) = get_opt_string(&ftbl, "name", "filter.name")? {
                        if !s.is_empty() {
                            df.name_contains = Some(s.to_ascii_lowercase());
                        }
                    }
                    if let Some(s) = get_opt_string(&ftbl, "user", "filter.user")? {
                        if !s.is_empty() {
                            df.user_contains = Some(s.to_ascii_lowercase());
                        }
                    }
                    if let Some(s) = get_opt_string(&ftbl, "status", "filter.status")? {
                        if !s.is_empty() {
                            df.status_eq = Some(s.to_ascii_lowercase());
                        }
                    }
                    match ftbl.get::<Value>("pid")? {
                        Value::Nil => {}
                        Value::Integer(n) if n > 0 => df.pid_eq = Some(n as u32),
                        _ => {
                            return Err(mlua::Error::runtime(
                                "egotop.processes().filter.pid must be a positive integer",
                            ));
                        }
                    }
                    match ftbl.get::<Value>("min_cpu")? {
                        Value::Nil => {}
                        Value::Integer(n) if n >= 0 => df.min_cpu = Some(n as f32),
                        Value::Number(n) if n.is_finite() && n >= 0.0 => {
                            df.min_cpu = Some(n as f32)
                        }
                        _ => {
                            return Err(mlua::Error::runtime(
                                "egotop.processes().filter.min_cpu must be a non-negative finite number",
                            ));
                        }
                    }
                    match ftbl.get::<Value>("min_memory")? {
                        Value::Nil => {}
                        Value::Integer(n) if n >= 0 => df.min_memory = Some(n as u64),
                        Value::Number(n) if n.is_finite() && n >= 0.0 => {
                            df.min_memory = Some(n as u64);
                        }
                        _ => {
                            return Err(mlua::Error::runtime(
                                "egotop.processes().filter.min_memory must be a non-negative finite number",
                            ));
                        }
                    }
                    decl_filter = Some(df);
                }
                _ => {
                    return Err(mlua::Error::runtime(
                        "egotop.processes().filter must be a table or predicate function",
                    ));
                }
            }
        }

        Ok(Self {
            inner: Mutex::new(ProcessViewInner {
                source,
                refresh_interval_ms,
                fields,
                sort_field,
                sort_order,
                limit,
                decl_filter,
                lua_filter,
                cached_generation: None,
                cached_result: None,
                last_matched_count: 0,
            }),
        })
    }
}

impl UserData for LuaProcessView {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("get", |lua, this, ()| {
            let mut inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            let snap = inner.source.snapshot();

            // Zero-allocation fast path when generation is unchanged and no Lua callback filter is used
            if inner.lua_filter.is_none()
                && inner.cached_generation == Some(snap.generation)
                && let Some(ref key) = inner.cached_result
            {
                return lua.registry_value::<Table>(key);
            }

            let mut refs: Vec<&ProcessInfo> = snap
                .processes
                .iter()
                .filter(|p| inner.decl_filter.as_ref().is_none_or(|f| f.matches(p)))
                .collect();

            let sort_field = inner.sort_field.clone();
            let sort_order = inner.sort_order;
            refs.sort_by(|a, b| compare_processes(a, b, &sort_field, sort_order));

            let result = lua.create_table()?;
            let mut out_idx = 0usize;
            let mut matched = 0usize;

            let pred_fn: Option<Function> = match inner.lua_filter {
                Some(ref key) => Some(lua.registry_value(key)?),
                None => None,
            };

            let eval_result: mlua::Result<()> = crate::lua::editor::run_with_invocation_limits(
                lua,
                crate::lua::editor::FILTER_INSTRUCTION_BUDGET,
                crate::lua::editor::INVOCATION_WALL_TIMEOUT_MS,
                || {
                    for proc_info in refs {
                        if let Some(ref pred) = pred_fn {
                            let full_tbl =
                                process_to_lua_table(lua, proc_info, VALID_PROCESS_FIELDS)?;
                            let keep: bool = pred.call(full_tbl)?;
                            if !keep {
                                continue;
                            }
                        }
                        matched += 1;
                        if let Some(lim) = inner.limit
                            && out_idx >= lim
                        {
                            continue;
                        }
                        out_idx += 1;
                        let row = process_to_lua_table(
                            lua,
                            proc_info,
                            &inner.fields.iter().map(String::as_str).collect::<Vec<_>>(),
                        )?;
                        result.set(out_idx, row)?;
                    }
                    Ok(())
                },
            );
            eval_result?;

            inner.last_matched_count = matched;
            if inner.lua_filter.is_none() {
                inner.cached_generation = Some(snap.generation);
                inner.cached_result = Some(lua.create_registry_value(result.clone())?);
            }
            Ok(result)
        });

        methods.add_method("count", |_, this, ()| {
            let inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            let snap = inner.source.snapshot();
            if inner.lua_filter.is_some() {
                return Ok(inner.last_matched_count);
            }
            let count = snap
                .processes
                .iter()
                .filter(|p| inner.decl_filter.as_ref().is_none_or(|f| f.matches(p)))
                .count();
            Ok(count)
        });

        methods.add_method("meta", |lua, this, ()| {
            let inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            let snap = inner.source.snapshot();
            let tbl = lua.create_table()?;
            tbl.set("generation", snap.generation)?;
            tbl.set("total", snap.processes.len())?;
            tbl.set("matched", inner.last_matched_count)?;
            tbl.set("cpu_ready", snap.cpu_ready)?;
            tbl.set("refresh_interval_ms", inner.refresh_interval_ms)?;
            tbl.set("sampled_at_ms", snap.sampled_at_ms)?;
            Ok(tbl)
        });

        methods.add_method(
            "set_sort",
            |_, this, (field, order): (String, Option<String>)| {
                validate_sort_field(&field)?;
                let parsed_order = match order {
                    Some(o) => Some(SortOrder::parse(&o)?),
                    None => None,
                };
                let mut inner = this
                    .inner
                    .lock()
                    .map_err(|e| mlua::Error::runtime(e.to_string()))?;
                inner.sort_field = field;
                if let Some(o) = parsed_order {
                    inner.sort_order = o;
                }
                inner.cached_generation = None;
                inner.cached_result = None;
                Ok(())
            },
        );

        methods.add_method("set_limit", |_, this, val: Value| {
            let parsed = match val {
                Value::Nil => None,
                other => Some(parse_limit_value(other)?),
            };
            let mut inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            inner.limit = parsed;
            inner.cached_generation = None;
            inner.cached_result = None;
            Ok(())
        });

        methods.add_method("set_refresh_interval", |_, this, val: Value| {
            let ms = parse_refresh_interval_value(val)?;
            let mut inner = this
                .inner
                .lock()
                .map_err(|e| mlua::Error::runtime(e.to_string()))?;
            inner.refresh_interval_ms = ms;
            inner.source.set_refresh_interval_ms(ms);
            Ok(())
        });
    }
}

/// Registers `egotop.processes(options?)` backed by the global background `ProcessMonitor`.
pub fn register_process_api(lua: &Lua, egotop: &Table) -> mlua::Result<()> {
    egotop.set(
        "processes",
        lua.create_function(|lua, opts: Option<Table>| {
            LuaProcessView::new(lua, opts, MonitorSource::Global)
        })?,
    )?;
    Ok(())
}

/// Registers `egotop.processes(options?)` backed by a custom `Arc<ProcessMonitor>` (for tests).
pub fn register_process_api_with_monitor(
    lua: &Lua,
    egotop: &Table,
    monitor: Arc<ProcessMonitor>,
) -> mlua::Result<()> {
    egotop.set(
        "processes",
        lua.create_function(move |lua, opts: Option<Table>| {
            LuaProcessView::new(lua, opts, MonitorSource::Custom(Arc::clone(&monitor)))
        })?,
    )?;
    Ok(())
}

fn process_to_lua_table(lua: &Lua, p: &ProcessInfo, fields: &[&str]) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    for &field in fields {
        match field {
            "pid" => t.set("pid", p.pid)?,
            "ppid" => t.set("ppid", p.ppid)?,
            "name" => t.set("name", p.name.as_str())?,
            "exe" => t.set("exe", p.exe.as_deref())?,
            "cpu" => t.set("cpu", p.cpu_percent)?,
            "memory" => t.set("memory", p.memory_bytes)?,
            "memory_human" => t.set("memory_human", p.memory_bytes.map(format_bytes))?,
            "memory_percent" => t.set("memory_percent", p.memory_percent)?,
            "user" => t.set("user", p.user.as_deref())?,
            "status" => t.set("status", p.status.as_str())?,
            "threads" => t.set("threads", p.threads)?,
            _ => {}
        }
    }
    Ok(t)
}

fn validate_sort_field(field: &str) -> mlua::Result<()> {
    if VALID_SORT_FIELDS.contains(&field) {
        Ok(())
    } else {
        Err(mlua::Error::runtime(format!(
            "Invalid sort field '{field}' in egotop.processes(). Valid fields: {}",
            VALID_SORT_FIELDS.join(", ")
        )))
    }
}

fn parse_refresh_interval_value(val: Value) -> mlua::Result<u64> {
    let ms = match val {
        Value::Integer(n) if n > 0 => n as u64,
        Value::Number(n) if n.is_finite() && n > 0.0 && n.fract() == 0.0 => n as u64,
        _ => {
            return Err(mlua::Error::runtime(format!(
                "egotop.processes().refresh_interval must be an integer between {MIN_PROCESS_REFRESH_MS} and {MAX_PROCESS_REFRESH_MS} ms"
            )));
        }
    };
    if !(MIN_PROCESS_REFRESH_MS..=MAX_PROCESS_REFRESH_MS).contains(&ms) {
        return Err(mlua::Error::runtime(format!(
            "egotop.processes().refresh_interval ({ms} ms) out of range [{MIN_PROCESS_REFRESH_MS}, {MAX_PROCESS_REFRESH_MS}]"
        )));
    }
    Ok(ms)
}

fn parse_limit_value(val: Value) -> mlua::Result<usize> {
    match val {
        Value::Integer(n) if n >= 1 => Ok(n as usize),
        Value::Number(n) if n.is_finite() && n >= 1.0 && n.fract() == 0.0 => Ok(n as usize),
        _ => Err(mlua::Error::runtime(
            "egotop.processes().limit must be a positive integer (>= 1)",
        )),
    }
}

fn get_opt_string(tbl: &Table, key: &str, ctx: &str) -> mlua::Result<Option<String>> {
    match tbl.get::<Value>(key)? {
        Value::Nil => Ok(None),
        Value::String(s) => Ok(Some(s.to_str()?.to_string())),
        _ => Err(mlua::Error::runtime(format!("{ctx} must be a string"))),
    }
}

fn compare_opt<T, F>(a: Option<T>, b: Option<T>, order: SortOrder, cmp_fn: F) -> Ordering
where
    F: FnOnce(T, T) -> Ordering,
{
    // Unavailable (`None`) values always sink to the bottom regardless of asc/desc.
    match (a, b) {
        (Some(va), Some(vb)) => {
            let ord = cmp_fn(va, vb);
            match order {
                SortOrder::Asc => ord,
                SortOrder::Desc => ord.reverse(),
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_processes(a: &ProcessInfo, b: &ProcessInfo, field: &str, order: SortOrder) -> Ordering {
    let primary = match field {
        "pid" => match order {
            SortOrder::Asc => a.pid.cmp(&b.pid),
            SortOrder::Desc => b.pid.cmp(&a.pid),
        },
        "ppid" => compare_opt(a.ppid, b.ppid, order, |x, y| x.cmp(&y)),
        "name" => {
            let ord = a
                .name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase());
            match order {
                SortOrder::Asc => ord,
                SortOrder::Desc => ord.reverse(),
            }
        }
        "exe" => compare_opt(a.exe.as_deref(), b.exe.as_deref(), order, |x, y| {
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        }),
        "cpu" => compare_opt(a.cpu_percent, b.cpu_percent, order, |x, y| x.total_cmp(&y)),
        "memory" => compare_opt(a.memory_bytes, b.memory_bytes, order, |x, y| x.cmp(&y)),
        "memory_percent" => compare_opt(a.memory_percent, b.memory_percent, order, |x, y| {
            x.total_cmp(&y)
        }),
        "user" => compare_opt(a.user.as_deref(), b.user.as_deref(), order, |x, y| {
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        }),
        "status" => {
            let ord = a.status.as_str().cmp(b.status.as_str());
            match order {
                SortOrder::Asc => ord,
                SortOrder::Desc => ord.reverse(),
            }
        }
        "threads" => compare_opt(a.threads, b.threads, order, |x, y| x.cmp(&y)),
        _ => Ordering::Equal,
    };
    primary.then_with(|| a.pid.cmp(&b.pid))
}
