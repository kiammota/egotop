use crate::config::schema::BackgroundBaseType;
use crate::config::{
    Align, BorderStyle, GraphStyle, RegionConfig, RegionUnit, StartupTrigger, ThemeConfig, ViewMode,
};
use crate::lua::{LuaConfigBundle, LuaEffectSpec};
use crate::ui::borders::parse_border_style;
use crate::ui::container::{
    ComponentAnimationConfig, ComponentCategory, ComponentKind, ContainerBorderConfig,
    ContainerConfig, ContainerGradient, ContainerSize, EffectPolicy, GradientDirection,
    InlineLuaScript, LayoutRegion, MosaicDirection, MosaicNode,
};
use mlua::{Function, Lua, LuaSerdeExt, Table, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

fn set_restored_config(
    bundle: &mut LuaConfigBundle,
    config: crate::config::Config,
) -> mlua::Result<()> {
    config.validate().map_err(|error| {
        mlua::Error::RuntimeError(format!("Invalid saved configuration: {error}"))
    })?;
    bundle.theme_config = config.theme.clone();
    bundle.theme = crate::ui::theme::Theme::from_config(&config.theme);
    bundle.wait_animation = (!config.general.startup_animation.is_empty())
        .then(|| config.general.startup_animation.clone());
    bundle.effect_specs = config.background.lua_effects.clone();
    bundle.config = config;
    Ok(())
}

pub fn register_egotop_api(lua: &Lua, state: Arc<Mutex<LuaConfigBundle>>) -> mlua::Result<()> {
    let egotop = lua.create_table()?;

    // Backward-compatible table restore for configurations written by earlier versions.
    {
        let st = Arc::clone(&state);
        egotop.set(
            "restore_config",
            lua.create_function(move |lua, tbl: Table| {
                let config: crate::config::Config = lua.from_value(Value::Table(tbl))?;
                let mut bundle = st.lock().unwrap();
                set_restored_config(&mut bundle, config)
            })?,
        )?;
    }

    // :write uses a JSON string rather than a Lua table so explicit null/None values are
    // preserved. Lua tables cannot retain nil-valued keys, which otherwise turns a configured
    // Option::None into an omitted field and can silently restore a non-empty serde default.
    {
        let st = Arc::clone(&state);
        egotop.set(
            "restore_config_json",
            lua.create_function(move |_, json: String| {
                let config: crate::config::Config =
                    serde_json::from_str(&json).map_err(|error| {
                        mlua::Error::RuntimeError(format!(
                            "Invalid saved configuration JSON: {error}"
                        ))
                    })?;
                let mut bundle = st.lock().unwrap();
                set_restored_config(&mut bundle, config)
            })?,
        )?;
    }

    // egotop.config({ ... })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "config",
            lua.create_function(move |_, tbl: Table| {
                let mut bundle = st.lock().unwrap();
                apply_general_config(&tbl, &mut bundle);
                Ok(())
            })?,
        )?;
    }

    // egotop.wait({ ... })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "wait",
            lua.create_function(move |_, tbl: Table| {
                let mut bundle = st.lock().unwrap();
                apply_wait_config(&tbl, &mut bundle);
                Ok(())
            })?,
        )?;
    }

    // egotop.theme({ theme = module.setup, ...overrides })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "theme",
            lua.create_function(move |lua, tbl: Table| {
                let resolved = resolve_theme_table(lua, &tbl)?;
                let mut bundle = st.lock().unwrap();
                apply_theme_table(&resolved, &mut bundle.theme_config);
                bundle.config.theme = bundle.theme_config.clone();
                Ok(())
            })?,
        )?;
    }

    // egotop.background({ base = { ... }, effects = { ... } })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "background",
            lua.create_function(move |_, tbl: Table| {
                let mut bundle = st.lock().unwrap();
                apply_background_config(&tbl, &mut bundle);
                Ok(())
            })?,
        )?;
    }

    // egotop.header({ enabled = ..., format = "...", show_clock = ... })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "header",
            lua.create_function(move |_, tbl: Table| {
                let mut bundle = st.lock().unwrap();
                apply_header_config(&tbl, &mut bundle);
                Ok(())
            })?,
        )?;
    }

    // egotop.footer({ enabled = ..., text = ..., icon = ..., color = ... })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "footer",
            lua.create_function(move |_, tbl: Table| {
                let mut bundle = st.lock().unwrap();
                apply_footer_config(&tbl, &mut bundle);
                Ok(())
            })?,
        )?;
    }

    // egotop.layout({ padding = 1, gap = 1, containers = { ... } })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "layout",
            lua.create_function(move |_, tbl: Table| {
                if tbl.contains_key("children")? {
                    return Err(mlua::Error::RuntimeError(
                        "Recursive 'children' trees are removed; declare a flat 'containers' queue in egotop.layout({ containers = { ... } })"
                            .to_string(),
                    ));
                }
                let mut ui = crate::config::UiConfig {
                    padding: tbl.get::<u16>("padding").unwrap_or(1),
                    gap: tbl.get::<u16>("gap").unwrap_or(1),
                    min_container_width: tbl.get::<u16>("min_container_width").unwrap_or(22),
                    containers: Vec::new(),
                    active_containers: None,
                    mosaic: None,
                    cell_aspect: tbl.get::<f32>("cell_aspect").unwrap_or(0.5),
                };

                let list_tbl = if let Ok(ctbl) = tbl.get::<Table>("containers") {
                    ctbl
                } else {
                    tbl.clone()
                };

                let mut seen_names = HashSet::new();
                for (idx, ctbl) in list_tbl.sequence_values::<Table>().enumerate() {
                    let ctbl = ctbl?;
                    let c = parse_container_table(&ctbl, idx)?;
                    if !seen_names.insert(c.name.clone()) {
                        return Err(mlua::Error::RuntimeError(format!(
                            "Duplicate container name '{}' in egotop.layout",
                            c.name
                        )));
                    }
                    ui.containers.push(c);
                }

                let mut bundle = st.lock().unwrap();
                bundle.config.ui = ui;
                Ok(())
            })?,
        )?;
    }

    // Registry definitions are inert. Only registry:start() selects instances for rendering.
    {
        let st = Arc::clone(&state);
        egotop.set(
            "container_registry",
            lua.create_function(move |lua, ()| {
                {
                    let mut bundle = st.lock().unwrap();
                    // Entering the registry model opts into explicit activation. Existing
                    // definitions remain registered, but start() is the only operation that
                    // makes them render participants.
                    if bundle.config.ui.active_containers.is_none() {
                        bundle.config.ui.active_containers = Some(Vec::new());
                    }
                }
                let registry = lua.create_table()?;
                let register_state = Arc::clone(&st);
                registry.set(
                    "register",
                    lua.create_function(move |_, (_registry, id, def): (Table, String, Table)| {
                        if id.trim().is_empty() {
                            return Err(mlua::Error::RuntimeError(
                                "Container ID cannot be empty".into(),
                            ));
                        }
                        def.set("id", id.as_str())?;
                        let mut bundle = register_state.lock().unwrap();
                        if bundle.config.ui.containers.iter().any(|c| c.name == id) {
                            return Err(mlua::Error::RuntimeError(format!(
                                "Container '{id}' is already registered"
                            )));
                        }
                        let container =
                            parse_container_table(&def, bundle.config.ui.containers.len())?;
                        bundle.config.ui.containers.push(container);
                        Ok(id)
                    })?,
                )?;

                let layout_state = Arc::clone(&st);
                registry.set(
                    "layout",
                    lua.create_function(move |_, (_registry, tree): (Table, Table)| {
                        let gap = tree.get::<u16>("gap").ok();
                        let padding = tree.get::<u16>("padding").ok();
                        let cell_aspect = tree.get::<f32>("cell_aspect").ok();
                        let default_ratio = tree
                            .get::<f32>("default_ratio")
                            .unwrap_or(0.5)
                            .clamp(0.05, 0.95);
                        let default_direction = parse_mosaic_direction(
                            tree.get::<String>("split")
                                .or_else(|_| tree.get::<String>("direction"))
                                .unwrap_or_else(|_| "auto".into())
                                .as_str(),
                        );
                        let node = parse_mosaic_node(
                            Value::Table(tree.clone()),
                            default_direction,
                            default_ratio,
                        )?;
                        let mut ids = Vec::new();
                        node.collect_ids(&mut ids);
                        let mut seen = HashSet::new();
                        if ids.iter().any(|id| !seen.insert(id.clone())) {
                            return Err(mlua::Error::RuntimeError(
                                "Mosaic layout contains a duplicate container ID".into(),
                            ));
                        }
                        let mut bundle = layout_state.lock().unwrap();
                        for id in &ids {
                            if !bundle.config.ui.containers.iter().any(|c| c.name == *id) {
                                return Err(mlua::Error::RuntimeError(format!(
                                    "Mosaic references unregistered container '{id}'"
                                )));
                            }
                        }
                        if let Some(gap) = gap {
                            bundle.config.ui.gap = gap;
                        }
                        if let Some(padding) = padding {
                            bundle.config.ui.padding = padding;
                        }
                        if let Some(aspect) = cell_aspect {
                            bundle.config.ui.cell_aspect = aspect.clamp(0.2, 1.0);
                        }
                        bundle.config.ui.mosaic = Some(node);
                        Ok(())
                    })?,
                )?;

                let start_state = Arc::clone(&st);
                registry.set(
                    "start",
                    lua.create_function(move |_, (_registry, names): (Table, Table)| {
                        let active = names
                            .sequence_values::<String>()
                            .collect::<mlua::Result<Vec<_>>>()?;
                        let mut seen = HashSet::new();
                        if active.iter().any(|id| !seen.insert(id.clone())) {
                            return Err(mlua::Error::RuntimeError(
                                "Container start list contains a duplicate ID".into(),
                            ));
                        }
                        let mut bundle = start_state.lock().unwrap();
                        for id in &active {
                            if !bundle.config.ui.containers.iter().any(|c| c.name == *id) {
                                return Err(mlua::Error::RuntimeError(format!(
                                    "Cannot start unregistered container '{id}'"
                                )));
                            }
                        }
                        bundle.config.ui.active_containers = Some(active);
                        Ok(())
                    })?,
                )?;
                Ok(registry)
            })?,
        )?;
    }

    // Small declarative constructors keep component definitions free of renderer internals.
    egotop.set(
        "mosaic",
        lua.create_function(|lua, tbl: Table| {
            let dir = tbl
                .get::<String>("split")
                .or_else(|_| tbl.get::<String>("direction"))
                .unwrap_or_else(|_| "auto".into());
            let ratio = tbl
                .get::<f32>("default_ratio")
                .unwrap_or(0.5)
                .clamp(0.05, 0.95);
            if let Ok(ids) = tbl.get::<Table>("containers") {
                let names = ids
                    .sequence_values::<String>()
                    .collect::<mlua::Result<Vec<_>>>()?;
                if names.is_empty() {
                    return Err(mlua::Error::RuntimeError(
                        "egotop.mosaic needs at least one container".into(),
                    ));
                }
                if names.len() == 1 {
                    tbl.set("id", names[0].as_str())?;
                } else {
                    let children = build_mosaic_chain(lua, &names, &dir, ratio)?;
                    tbl.set("children", children)?;
                }
            }
            tbl.set("__egotop_mosaic", true)?;
            Ok(tbl)
        })?,
    )?;
    egotop.set(
        "canvas",
        lua.create_function(|lua, script: String| {
            let t = lua.create_table()?;
            t.set("kind", "canvas")?;
            t.set("script", script)?;
            Ok(t)
        })?,
    )?;
    egotop.set(
        "telemetry",
        lua.create_function(|lua, fields: Table| {
            // Prefer the embedded builtin so tests and minimal VMs do not depend on
            // package.path / searcher ordering for panels.telemetry.
            let module: Table =
                if let Some(src) = crate::lua::builtins::find_builtin_source("panels.telemetry") {
                    let chunk = lua.load(src).set_name("@panels.telemetry");
                    chunk.eval()?
                } else {
                    let require: Function = lua.globals().get("require")?;
                    require.call("panels.telemetry")?
                };
            let setup: Function = module.get("setup")?;
            let configured: Table = setup.call(fields)?;
            let declaration = lua.create_table()?;
            declaration.set("kind", "canvas")?;
            declaration.set("fields", configured.get::<Table>("fields")?)?;
            for key in ["init", "update", "render"] {
                if let Ok(callback) = module.get::<Function>(key) {
                    declaration.set(key, callback)?;
                }
            }
            Ok(declaration)
        })?,
    )?;
    egotop.set(
        "distro_logo",
        lua.create_function(|lua, ()| {
            let t = lua.create_table()?;
            t.set("kind", "text")?;
            t.set("text", "    /\\\n   /__\\")?;
            Ok(t)
        })?,
    )?;
    egotop.set(
        "options",
        lua.create_function(|lua, options: Table| {
            let mut lines = Vec::new();
            for item in options.sequence_values::<Table>() {
                let item = item?;
                let label = item.get::<String>("label").unwrap_or_default();
                let cmd = item.get::<String>("cmd").unwrap_or_default();
                lines.push(format!("{label:<12} {cmd}"));
            }
            let t = lua.create_table()?;
            t.set("kind", "text")?;
            t.set("text", lines.join("\n"))?;
            Ok(t)
        })?,
    )?;

    // egotop.container_styles({ [name] = { background = ..., foreground = ..., ... } })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "container_styles",
            lua.create_function(move |_, tbl: Table| {
                let mut bundle = st.lock().unwrap();
                for pair in tbl.pairs::<String, Table>().flatten() {
                    let (name, stbl) = pair;
                    let cs = parse_container_style_table(&stbl);
                    bundle.config.container_styles.insert(name, cs);
                }
                Ok(())
            })?,
        )?;
    }

    // egotop.math.* (pure math & color utilities; no canvas registry or global UI state)
    if let Ok(math_tbl) = crate::lua::canvas::create_math_table(lua) {
        egotop.set("math", math_tbl)?;
    }

    // egotop.container(tbl): validates flat container declaration (cannot nest containers)
    egotop.set(
        "container",
        lua.create_function(|_, tbl: Table| {
            if tbl.contains_key("children")? {
                return Err(mlua::Error::RuntimeError(
                    "A container cannot contain another container ('children' is forbidden)"
                        .to_string(),
                ));
            }
            Ok(tbl)
        })?,
    )?;

    // Live system metrics — data only; presentation stays in Lua
    crate::lua::metrics::register_sys_api(lua, &egotop)?;

    lua.globals().set("egotop", egotop)?;
    Ok(())
}

fn parse_mosaic_direction(value: &str) -> MosaicDirection {
    match value.trim().to_ascii_lowercase().as_str() {
        "horizontal" | "h" => MosaicDirection::Horizontal,
        "vertical" | "v" => MosaicDirection::Vertical,
        _ => MosaicDirection::Auto,
    }
}

fn parse_mosaic_node(
    value: Value,
    default_direction: MosaicDirection,
    default_ratio: f32,
) -> mlua::Result<MosaicNode> {
    match value {
        Value::String(id) => Ok(MosaicNode::Leaf {
            id: id.to_string_lossy().to_string(),
        }),
        Value::Table(tbl) => {
            if let Ok(id) = tbl.get::<String>("id") {
                return Ok(MosaicNode::Leaf { id });
            }
            let children = tbl.get::<Table>("children").map_err(|_| {
                mlua::Error::RuntimeError("Mosaic split requires two children".into())
            })?;
            let values = children
                .sequence_values::<Value>()
                .collect::<mlua::Result<Vec<_>>>()?;
            if values.is_empty() {
                return Err(mlua::Error::RuntimeError(
                    "Mosaic layout requires at least one child".into(),
                ));
            }
            if values.len() == 1 {
                return parse_mosaic_node(values[0].clone(), default_direction, default_ratio);
            }
            if values.len() == 2 {
                let direction = tbl
                    .get::<String>("direction")
                    .or_else(|_| tbl.get::<String>("split"))
                    .map(|d| parse_mosaic_direction(&d))
                    .unwrap_or(default_direction);
                let ratio = tbl
                    .get::<f32>("ratio")
                    .unwrap_or(default_ratio)
                    .clamp(0.05, 0.95);
                return Ok(MosaicNode::Split {
                    direction,
                    ratio,
                    first: Box::new(parse_mosaic_node(
                        values[0].clone(),
                        default_direction,
                        default_ratio,
                    )?),
                    second: Box::new(parse_mosaic_node(
                        values[1].clone(),
                        default_direction,
                        default_ratio,
                    )?),
                });
            }
            let direction = tbl
                .get::<String>("direction")
                .or_else(|_| tbl.get::<String>("split"))
                .map(|d| parse_mosaic_direction(&d))
                .unwrap_or(default_direction);
            let ratio = tbl
                .get::<f32>("ratio")
                .unwrap_or(default_ratio)
                .clamp(0.05, 0.95);
            // Longer child lists are convenient declarative shorthand. Fold them into a
            // balanced binary tree here so Lua never handles terminal geometry or tree math.
            let mut nodes = values
                .into_iter()
                .map(|v| parse_mosaic_node(v, default_direction, default_ratio))
                .collect::<mlua::Result<Vec<_>>>()?;
            let mut node = nodes.pop().expect("at least two children");
            while let Some(first) = nodes.pop() {
                node = MosaicNode::Split {
                    direction,
                    ratio,
                    first: Box::new(first),
                    second: Box::new(node),
                };
            }
            Ok(node)
        }
        _ => Err(mlua::Error::RuntimeError(
            "Mosaic children must be container IDs or split tables".into(),
        )),
    }
}

fn build_mosaic_chain(
    lua: &Lua,
    ids: &[String],
    direction: &str,
    ratio: f32,
) -> mlua::Result<Table> {
    if ids.len() == 1 {
        let leaf = lua.create_table()?;
        leaf.set("id", ids[0].as_str())?;
        return Ok(leaf);
    }
    let first = lua.create_table()?;
    first.set("id", ids[0].as_str())?;
    let second = build_mosaic_chain(lua, &ids[1..], direction, ratio)?;
    let children = lua.create_table()?;
    children.set(1, first)?;
    children.set(2, second)?;
    let split = lua.create_table()?;
    split.set("direction", direction)?;
    split.set("ratio", ratio)?;
    split.set("children", children)?;
    Ok(split)
}

fn apply_general_config(tbl: &Table, bundle: &mut LuaConfigBundle) {
    let g = &mut bundle.config.general;
    if let Ok(v) = tbl.get::<String>("name") {
        g.name = v;
    }
    if let Ok(v) = tbl.get::<String>("greeting") {
        g.greeting = v;
    }
    if tbl.contains_key("user_override").unwrap_or(false)
        && let Ok(v) = tbl.get::<Option<String>>("user_override")
    {
        g.user_override = v;
    }
    if let Ok(v) = tbl.get::<String>("message") {
        g.message = v;
    }
    if let Ok(v) = tbl.get::<u64>("refresh_rate_ms") {
        g.refresh_rate_ms = v;
    } else if let Ok(v) = tbl.get::<u64>("refresh_rate") {
        g.refresh_rate_ms = v;
    }
    if let Ok(v) = tbl.get::<u32>("animation_fps") {
        g.animation_fps = v;
    } else if let Ok(v) = tbl.get::<u32>("fps") {
        g.animation_fps = v;
    }
    if let Ok(v) = tbl.get::<String>("time_format") {
        g.time_format = v;
    }
    if let Ok(v) = tbl.get::<String>("date_format") {
        g.date_format = v;
    }
    if let Some(v) = tbl.get::<Option<bool>>("hide_unavailable").ok().flatten() {
        g.hide_unavailable = v;
    }
    if let Ok(v) = tbl.get::<u8>("default_page") {
        g.default_page = v.clamp(1, 3);
    }
    if let Ok(v) = tbl.get::<String>("view_mode") {
        g.view_mode = match v.trim().to_ascii_lowercase().as_str() {
            "compact" => ViewMode::Compact,
            "minimal" => ViewMode::Minimal,
            _ => ViewMode::Dashboard,
        };
    }
    if let Ok(v) = tbl.get::<String>("startup_animation") {
        g.startup_animation = v;
    }
    if let Ok(v) = tbl.get::<u64>("startup_duration_ms") {
        g.startup_duration_ms = v;
    }
    if let Ok(v) = tbl.get::<String>("font") {
        bundle.config.typography.font = v;
    }
    if let Some(v) = tbl.get::<Option<bool>>("ascii_fallback").ok().flatten() {
        bundle.config.typography.ascii_fallback = v;
    }
    if let Some(v) = tbl.get::<Option<bool>>("use_nerd_fonts").ok().flatten() {
        bundle.config.typography.use_nerd_fonts = v;
    }
    if let Ok(v) = tbl.get::<f32>("marquee_speed") {
        bundle.config.typography.marquee_speed = v;
    }
}

fn apply_wait_config(tbl: &Table, bundle: &mut LuaConfigBundle) {
    let enabled = tbl
        .get::<Option<bool>>("enabled")
        .ok()
        .flatten()
        .unwrap_or(true);
    bundle.config.init.wait_for_input = enabled;
    if let Ok(msg) = tbl.get::<String>("message") {
        bundle.config.init.message = msg;
    }
    if let Ok(trig) = tbl.get::<String>("trigger") {
        bundle.config.startup.trigger = match trig.trim().to_ascii_lowercase().as_str() {
            "mouse" => StartupTrigger::Mouse,
            "key" | "keyboard" => StartupTrigger::Key,
            _ => StartupTrigger::Any,
        };
    }
    if let Ok(anim) = tbl.get::<String>("animation") {
        bundle.config.startup.animation = anim.clone();
        bundle.wait_animation = Some(anim);
    }
    if let Ok(cursor_tbl) = tbl.get::<Table>("cursor") {
        bundle.config.init.cursor = cursor_tbl
            .get::<Option<bool>>("enabled")
            .ok()
            .flatten()
            .unwrap_or(true);
        if let Ok(ch) = cursor_tbl.get::<String>("character") {
            bundle.config.startup.cursor.character = ch;
        }
        if let Ok(col) = cursor_tbl.get::<String>("color") {
            bundle.config.startup.cursor.color = col;
        }
        if let Some(blink) = cursor_tbl.get::<Option<bool>>("blink").ok().flatten() {
            bundle.config.startup.cursor.blink = blink;
        }
        if let Ok(ms) = cursor_tbl.get::<u64>("blink_interval_ms") {
            bundle.config.startup.cursor.blink_interval = ms.max(50);
        }
    }
}

fn resolve_theme_table(lua: &Lua, tbl: &Table) -> mlua::Result<Table> {
    let out = lua.create_table()?;
    let base_val: Value = tbl.get("theme").unwrap_or(Value::Nil);
    let base_tbl: Option<Table> = match base_val {
        Value::Function(f) => Some(f.call::<Table>(())?),
        Value::Table(t) => {
            if let Ok(Value::Function(setup_fn)) = t.get::<Value>("setup") {
                Some(setup_fn.call::<Table>(())?)
            } else {
                Some(t)
            }
        }
        _ => None,
    };

    if let Some(bt) = base_tbl {
        for pair in bt.pairs::<Value, Value>() {
            let (k, v) = pair?;
            out.set(k, v)?;
        }
    }

    for pair in tbl.pairs::<Value, Value>() {
        let (k, v) = pair?;
        if let Value::String(ref s) = k
            && matches!(s.to_str().as_deref(), Ok("theme"))
        {
            continue;
        }
        out.set(k, v)?;
    }
    Ok(out)
}

pub fn apply_theme_table(tbl: &Table, cfg: &mut ThemeConfig) {
    if let Ok(v) = tbl.get::<String>("name") {
        cfg.name = v;
    }
    if let Some(v) = tbl
        .get::<Option<bool>>("background_transparent")
        .ok()
        .flatten()
    {
        cfg.background_transparent = v;
    }
    if let Ok(v) = tbl.get::<String>("background") {
        cfg.background = v;
    }
    if let Ok(v) = tbl.get::<String>("panel_background") {
        cfg.panel_background = v;
    }
    if let Ok(v) = tbl.get::<String>("primary") {
        cfg.primary = v;
    }
    if let Ok(v) = tbl.get::<String>("secondary") {
        cfg.secondary = v;
    }
    if let Ok(v) = tbl.get::<String>("accent") {
        cfg.accent = v;
    }
    if let Ok(v) = tbl.get::<String>("text") {
        cfg.text = v;
    }
    if let Ok(v) = tbl.get::<String>("muted") {
        cfg.muted = v;
    }
    if let Ok(v) = tbl.get::<String>("border") {
        cfg.border = v;
    }
    if let Ok(v) = tbl.get::<String>("danger") {
        cfg.danger = v;
    }
    if let Ok(v) = tbl.get::<String>("border_type")
        && let Ok(parsed) = parse_border_style(&v)
    {
        cfg.border_type = parsed;
    }
    if let Ok(btbl) = tbl.get::<Table>("borders") {
        if let Ok(v) = btbl.get::<String>("top_left") {
            cfg.borders.top_left = Some(v);
        }
        if let Ok(v) = btbl.get::<String>("top_right") {
            cfg.borders.top_right = Some(v);
        }
        if let Ok(v) = btbl.get::<String>("bottom_left") {
            cfg.borders.bottom_left = Some(v);
        }
        if let Ok(v) = btbl.get::<String>("bottom_right") {
            cfg.borders.bottom_right = Some(v);
        }
        if let Ok(v) = btbl.get::<String>("horizontal") {
            cfg.borders.horizontal = Some(v);
        }
        if let Ok(v) = btbl.get::<String>("vertical") {
            cfg.borders.vertical = Some(v);
        }
    }
}

fn apply_background_config(tbl: &Table, bundle: &mut LuaConfigBundle) {
    let bg = &mut bundle.config.background;
    if let Ok(spd) = tbl.get::<f32>("speed") {
        bg.speed = spd.clamp(0.1, 10.0);
    }
    if let Ok(den) = tbl.get::<f32>("density") {
        bg.density = den.clamp(0.05, 1.0);
    }
    if let Ok(base) = tbl.get::<Table>("base") {
        let explicit_kind = base.get::<String>("type").ok();
        if let Some(kind_str) = explicit_kind.as_deref() {
            match kind_str.trim().to_ascii_lowercase().as_str() {
                "theme" => {
                    bg.base.kind = BackgroundBaseType::Theme;
                    bg.base.color = None;
                    bg.transparent = false;
                }
                "transparent" => {
                    bg.base.kind = BackgroundBaseType::Transparent;
                    bg.base.color = None;
                    bg.transparent = true;
                }
                "gradient" => {
                    bg.base.kind = BackgroundBaseType::Gradient;
                    bg.transparent = false;
                }
                "solid" => {
                    bg.base.kind = BackgroundBaseType::Solid;
                    bg.transparent = false;
                }
                _ => {}
            }
        }
        if let Ok(color) = base.get::<String>("color") {
            if color.eq_ignore_ascii_case("transparent") {
                bg.transparent = true;
                bg.base.kind = BackgroundBaseType::Transparent;
                bg.base.color = None;
            } else {
                bg.base.color = Some(color);
                if explicit_kind.is_none() {
                    bg.base.kind = BackgroundBaseType::Solid;
                    bg.transparent = false;
                }
            }
        }
        if let Ok(op) = base.get::<f32>("opacity") {
            bg.base.opacity = op.clamp(0.0, 1.0);
        }
        if let Ok(grad_tbl) = base.get::<Table>("gradient")
            && let Some(gradient) = parse_gradient_table(&grad_tbl)
        {
            bg.base.gradient = Some(gradient);
            if explicit_kind.is_none() && bg.base.color.is_none() {
                bg.base.kind = BackgroundBaseType::Gradient;
                bg.transparent = false;
            }
        }
    }

    if let Ok(fx_tbl) = tbl.get::<Table>("effects") {
        bundle.effect_specs.clear();
        for pair in fx_tbl.sequence_values::<Table>() {
            if let Ok(ft) = pair
                && let Some(spec) = LuaEffectSpec::from_lua_table(&ft)
            {
                bundle.effect_specs.push(spec);
            }
        }
        if let Some(first) = bundle
            .effect_specs
            .iter()
            .find(|s| !s.name.eq_ignore_ascii_case("none"))
        {
            bg.enabled = true;
            bg.speed = first.speed;
            bg.density = first.density;
            let mapped = match first.name.to_ascii_lowercase().as_str() {
                "matrix" | "matrix_rain" => Some(crate::config::EffectKind::Matrix),
                "water" | "waves" => Some(crate::config::EffectKind::Water),
                "particles" => Some(crate::config::EffectKind::Particles),
                "scanlines" => Some(crate::config::EffectKind::Scanlines),
                _ => None,
            };
            if let Some(k) = mapped {
                bg.effect = k;
                bg.preset = None;
            } else {
                bg.effect = crate::config::EffectKind::None;
                bg.preset = Some(first.name.clone());
            }
        } else {
            bg.enabled = false;
            bg.preset = None;
            bg.effect = crate::config::EffectKind::None;
        }
        bg.lua_effects = bundle.effect_specs.clone();
    }
    if let Ok(btbl) = tbl.get::<Table>("border") {
        bg.border = parse_border_table(&btbl);
    }
    if let Ok(layers_tbl) = tbl.get::<Table>("layers") {
        bg.layers.clear();
        for lt in layers_tbl.sequence_values::<Table>().flatten() {
            if let Ok(ef) = lt.get::<String>("effect")
                && let Some(kind) = crate::animation::BackgroundLayerKind::parse(&ef)
            {
                let mut spec = crate::animation::BackgroundLayerSpec {
                    effect: kind,
                    ..Default::default()
                };
                if let Some(visible) = lt.get::<Option<bool>>("visible").ok().flatten() {
                    spec.visible = visible;
                }
                if let Ok(opacity) = lt.get::<f32>("opacity") {
                    spec.opacity = opacity.clamp(0.0, 1.0);
                }
                if let Ok(speed) = lt.get::<f32>("speed") {
                    spec.speed = speed.clamp(0.05, 10.0);
                }
                if let Ok(density) = lt.get::<f32>("density") {
                    spec.density = density.clamp(0.05, 1.0);
                }
                if let Ok(intensity) = lt.get::<f32>("intensity") {
                    spec.intensity = intensity.clamp(0.0, 2.0);
                }
                if let Ok(z_index) = lt.get::<i32>("z_index") {
                    spec.z_index = z_index;
                }
                spec.color = lt.get::<Option<String>>("color").unwrap_or(None);
                spec.secondary_color = lt.get::<Option<String>>("secondary_color").unwrap_or(None);
                spec.chars = lt.get::<Option<String>>("chars").unwrap_or(None);
                spec.direction = lt.get::<Option<String>>("direction").unwrap_or(None);
                spec.asset = lt.get::<Option<String>>("asset").unwrap_or(None);
                spec.sprite = lt.get::<Option<String>>("sprite").unwrap_or(None);
                if let Ok(region) = lt.get::<Table>("region") {
                    spec.region = Some(parse_region_table(&region));
                }
                bg.layers.push(spec);
            }
        }
    }
    if let Some(en) = tbl.get::<Option<bool>>("enabled").ok().flatten() {
        bg.enabled = en;
    }
    if tbl.contains_key("preset").unwrap_or(false)
        && let Ok(preset) = tbl.get::<Option<String>>("preset")
    {
        bg.preset = preset;
    }
}

fn apply_header_config(tbl: &Table, bundle: &mut LuaConfigBundle) {
    let h = &mut bundle.config.header;
    if let Some(v) = tbl.get::<Option<bool>>("enabled").ok().flatten() {
        h.enabled = v;
    }
    if let Some(v) = tbl.get::<Option<bool>>("show_clock").ok().flatten() {
        h.show_clock = v;
    }
    if let Some(v) = tbl.get::<Option<bool>>("show_date").ok().flatten() {
        h.show_date = v;
    }
    if let Some(v) = tbl.get::<Option<bool>>("show_indicators").ok().flatten() {
        h.show_indicators = v;
    }
    if let Some(v) = tbl.get::<Option<bool>>("show_fps").ok().flatten() {
        h.show_fps = v;
    }
    if tbl.contains_key("format").unwrap_or(false)
        && let Ok(v) = tbl.get::<Option<String>>("format")
    {
        h.format = v;
    }
    if tbl.contains_key("color").unwrap_or(false)
        && let Ok(v) = tbl.get::<Option<String>>("color")
    {
        h.color = v;
    }
    if let Ok(v) = tbl.get::<String>("align") {
        h.align = parse_align(&v);
    }
}

fn apply_footer_config(tbl: &Table, bundle: &mut LuaConfigBundle) {
    let f = &mut bundle.config.footer;
    if let Some(v) = tbl.get::<Option<bool>>("enabled").ok().flatten() {
        f.enabled = v;
    }
    if let Ok(v) = tbl.get::<String>("text") {
        f.text = v;
    }
    if tbl.contains_key("icon").unwrap_or(false)
        && let Ok(v) = tbl.get::<Option<String>>("icon")
    {
        f.icon = v;
    }
    if tbl.contains_key("color").unwrap_or(false)
        && let Ok(v) = tbl.get::<Option<String>>("color")
    {
        f.color = v;
    }
    if let Ok(v) = tbl.get::<String>("align") {
        f.align = parse_align(&v);
    }
    if tbl.contains_key("animation").unwrap_or(false)
        && let Ok(v) = tbl.get::<Option<String>>("animation")
    {
        f.animation = v;
    }
    if let Ok(v) = tbl.get::<u32>("fps") {
        f.fps = v.clamp(1, 60);
    }
}

fn parse_size(val: Value) -> ContainerSize {
    match val {
        Value::Integer(n) => ContainerSize::Fixed(n.max(0) as u16),
        Value::Number(n) => ContainerSize::Fixed(n.max(0.0) as u16),
        Value::String(s) => {
            let txt = s
                .to_str()
                .map(|x| x.trim().to_ascii_lowercase())
                .unwrap_or_default();
            if txt.is_empty() || txt == "auto" {
                ContainerSize::Auto
            } else if txt == "fill" {
                ContainerSize::Fill(1)
            } else if let Some(inner) = txt.strip_prefix("fill(").and_then(|v| v.strip_suffix(')'))
            {
                let w = inner.trim().parse::<u16>().unwrap_or(1).max(1);
                ContainerSize::Fill(w)
            } else if let Some(pct) = txt
                .strip_suffix('%')
                .and_then(|n| n.trim().parse::<u16>().ok())
            {
                ContainerSize::Percent(pct.min(100))
            } else if let Ok(px) = txt.parse::<u16>() {
                ContainerSize::Fixed(px)
            } else {
                ContainerSize::Auto
            }
        }
        _ => ContainerSize::Auto,
    }
}

fn parse_align(raw: &str) -> Align {
    match raw.trim().to_ascii_lowercase().as_str() {
        "center" => Align::Center,
        "right" => Align::Right,
        _ => Align::Left,
    }
}

fn parse_region_table(tbl: &Table) -> RegionConfig {
    let unit = match tbl
        .get::<String>("unit")
        .unwrap_or_else(|_| "percent".to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "cells" | "cell" => RegionUnit::Cells,
        _ => RegionUnit::Percent,
    };
    RegionConfig {
        x: tbl.get::<u16>("x").unwrap_or(0),
        y: tbl.get::<u16>("y").unwrap_or(0),
        width: tbl.get::<u16>("width").unwrap_or(100),
        height: tbl.get::<u16>("height").unwrap_or(100),
        unit,
    }
}

fn parse_gradient_table(tbl: &Table) -> Option<ContainerGradient> {
    let direction = match tbl
        .get::<String>("direction")
        .unwrap_or_else(|_| "horizontal".to_string())
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "vertical" => GradientDirection::Vertical,
        _ => GradientDirection::Horizontal,
    };
    let mut colors = Vec::new();
    if let Ok(list) = tbl.get::<Table>("colors") {
        for c in list.sequence_values::<String>().flatten() {
            colors.push(c);
        }
    }
    if colors.is_empty()
        && let (Ok(from), Ok(to)) = (tbl.get::<String>("from"), tbl.get::<String>("to"))
    {
        colors.push(from);
        colors.push(to);
    }
    if colors.len() >= 2 {
        Some(ContainerGradient { direction, colors })
    } else {
        None
    }
}

fn parse_border_table(tbl: &Table) -> ContainerBorderConfig {
    let enabled = tbl
        .get::<Option<bool>>("enabled")
        .ok()
        .flatten()
        .unwrap_or(true);
    let style = tbl
        .get::<String>("style")
        .ok()
        .and_then(|s| parse_border_style(&s).ok());
    let color = tbl.get::<Option<String>>("color").unwrap_or(None);
    let title = tbl.get::<Option<String>>("title").unwrap_or(None);
    ContainerBorderConfig {
        enabled: enabled && style != Some(BorderStyle::None),
        style,
        color,
        title,
    }
}

fn parse_container_style_table(tbl: &Table) -> crate::ui::container::ContainerStyle {
    let mut style = crate::ui::container::ContainerStyle::default();
    if let Ok(bg) = tbl.get::<String>("background") {
        let low = bg.trim().to_ascii_lowercase();
        style.background = match low.as_str() {
            "inherit" => crate::ui::container::BackgroundFill::Inherit,
            "transparent" | "reset" => crate::ui::container::BackgroundFill::Transparent,
            _ => crate::ui::container::BackgroundFill::Solid(bg),
        };
    }
    style.foreground = tbl.get::<Option<String>>("foreground").unwrap_or(None);
    style.border_color = tbl.get::<Option<String>>("border_color").unwrap_or(None);
    if let Ok(bs) = tbl.get::<String>("border_style")
        && let Ok(parsed) = parse_border_style(&bs)
    {
        style.border_style = Some(parsed);
    }
    if let Ok(gtbl) = tbl.get::<Table>("gradient") {
        style.gradient = parse_gradient_table(&gtbl);
    }
    if let Ok(op) = tbl.get::<f32>("opacity") {
        style.opacity = Some(op.clamp(0.0, 1.0));
    }
    if let Ok(ef) = tbl.get::<String>("effects") {
        style.effects = match ef.trim().to_ascii_lowercase().as_str() {
            "allow" => EffectPolicy::Allow,
            "isolated" => EffectPolicy::Isolated,
            _ => EffectPolicy::Exclude,
        };
    }
    if let Ok(anim) = tbl.get::<Option<String>>("animation") {
        style.animation = anim;
    }
    style
}

fn parse_container_table(tbl: &Table, index: usize) -> mlua::Result<ContainerConfig> {
    if tbl.contains_key("children")? {
        return Err(mlua::Error::RuntimeError(
            "A container cannot contain another container ('children' is forbidden)".to_string(),
        ));
    }

    let mut c = ContainerConfig::default();
    c.name = tbl
        .get::<String>("id")
        .or_else(|_| tbl.get::<String>("name"))
        .unwrap_or_else(|_| format!("container_{}", index + 1));
    c.description = tbl.get::<String>("description").unwrap_or_default();

    if let Some(v) = tbl.get::<Option<bool>>("visible").ok().flatten() {
        c.visible = v;
    }
    if let Ok(reg_str) = tbl.get::<String>("region")
        && let Some(reg) = LayoutRegion::parse(&reg_str)
    {
        c.region = reg;
    }
    if let Ok(order) = tbl.get::<i32>("order") {
        c.order = order;
    }
    c.row = tbl.get::<Option<u16>>("row").unwrap_or(None);

    if let Ok(w) = tbl.get::<Value>("width")
        && !w.is_nil()
    {
        c.width = parse_size(w);
    }
    if let Ok(h) = tbl.get::<Value>("height")
        && !h.is_nil()
    {
        c.height = parse_size(h);
    }
    c.min_width = tbl.get::<Option<u16>>("min_width").unwrap_or(None);
    c.max_width = tbl.get::<Option<u16>>("max_width").unwrap_or(None);
    c.min_height = tbl.get::<Option<u16>>("min_height").unwrap_or(None);
    c.max_height = tbl.get::<Option<u16>>("max_height").unwrap_or(None);
    c.padding = tbl.get::<u16>("padding").unwrap_or(0);

    if let Some(v) = tbl.get::<Option<bool>>("transparent").ok().flatten() {
        c.transparent = v;
    }
    if let Ok(a) = tbl.get::<String>("align") {
        c.align = parse_align(&a);
    }
    if let Ok(btbl) = tbl.get::<Table>("border") {
        c.border = parse_border_table(&btbl);
    }
    if let Ok(fg) = tbl.get::<String>("color") {
        c.color = Some(fg);
    }
    if let Ok(bg) = tbl.get::<String>("background") {
        if bg.eq_ignore_ascii_case("transparent") {
            c.transparent = true;
            c.background = None;
        } else {
            c.transparent = false;
            c.background = Some(bg);
        }
    }
    if let Ok(gtbl) = tbl.get::<Table>("gradient") {
        c.gradient = parse_gradient_table(&gtbl);
        c.transparent = false;
    }
    if let Ok(op) = tbl.get::<f32>("opacity") {
        c.opacity = Some(op.clamp(0.0, 1.0));
    }
    if let Ok(f) = tbl.get::<String>("font") {
        c.font = Some(f);
    }
    if let Ok(gs) = tbl.get::<String>("graph_style") {
        c.graph_style = Some(match gs.trim().to_ascii_lowercase().as_str() {
            "bar" => GraphStyle::Bar,
            _ => GraphStyle::Sparkline,
        });
    }
    if let Ok(ef) = tbl.get::<String>("effects") {
        c.effects = match ef.trim().to_ascii_lowercase().as_str() {
            "allow" => EffectPolicy::Allow,
            "isolated" => EffectPolicy::Isolated,
            _ => EffectPolicy::Exclude,
        };
    }

    let has_explicit_cat = tbl.get::<String>("category").is_ok();
    if let Ok(cat) = tbl.get::<String>("category") {
        c.category = match cat.trim().to_ascii_lowercase().as_str() {
            "static" => ComponentCategory::Static,
            "animated" => ComponentCategory::Animated,
            _ => ComponentCategory::Dynamic,
        };
    }
    if let Ok(kind_str) = tbl
        .get::<String>("kind")
        .or_else(|_| tbl.get::<String>("type"))
    {
        c.kind = parse_component_kind(&kind_str);
        if !has_explicit_cat {
            c.category = c.kind.expected_category();
        }
    }

    if let Ok(t) = tbl.get::<String>("title") {
        c.content.title = Some(t);
    }
    if let Ok(t) = tbl.get::<String>("text") {
        c.content.text = Some(t);
    }
    if let Ok(p) = tbl.get::<String>("preset") {
        c.content.preset = Some(p);
    }
    if let Ok(s) = tbl.get::<String>("script") {
        c.content.script = Some(s);
    }
    if let Ok(m) = tbl.get::<String>("metric") {
        c.content.metric = Some(m);
    }
    if let Ok(sc) = tbl.get::<String>("separator_char") {
        c.content.separator_char = Some(sc);
    }
    if let Ok(frames) = tbl.get::<Table>("frames") {
        c.content.frames = frames.sequence_values::<String>().flatten().collect();
    }
    if let Ok(fields) = tbl.get::<Table>("fields") {
        let vec: Vec<String> = fields.sequence_values::<String>().flatten().collect();
        if !vec.is_empty() {
            c.content.fields = Some(vec);
        }
    }
    if let Ok(content) = tbl.get::<Table>("content") {
        parse_content_declaration(&content, &mut c)?;
    }
    if let Ok(anim_str) = tbl.get::<String>("animation") {
        c.content.script = Some(anim_str.clone());
        c.animation = Some(ComponentAnimationConfig {
            style: Some(anim_str),
            ..Default::default()
        });
    } else if let Ok(atbl) = tbl.get::<Table>("animation") {
        let mut anim = ComponentAnimationConfig::default();
        if let Ok(fps) = atbl.get::<u32>("fps") {
            anim.fps = Some(fps);
        }
        if let Ok(st) = atbl.get::<Option<String>>("style") {
            anim.style = st;
        }
        if let Ok(sp) = atbl.get::<f32>("speed") {
            anim.speed = sp;
        }
        if let Ok(den) = atbl.get::<f32>("density") {
            anim.density = Some(den);
        }
        if let Some(la) = atbl.get::<Option<bool>>("loop_anim").ok().flatten() {
            anim.loop_anim = la;
        }
        if let Ok(scr) = atbl.get::<Option<String>>("script")
            && c.content.script.is_none()
        {
            c.content.script = scr;
        }
        c.animation = Some(anim);
    }

    // Inline isolated canvas callbacks may live on the container declaration itself or
    // inside a constructor returned as `content = ...` (for example egotop.telemetry()).
    let content_callbacks = tbl.get::<Table>("content").ok();
    let callback = |name: &str, alias: Option<&str>| -> Option<Function> {
        tbl.get::<Function>(name)
            .ok()
            .or_else(|| alias.and_then(|key| tbl.get::<Function>(key).ok()))
            .or_else(|| {
                content_callbacks.as_ref().and_then(|content| {
                    content
                        .get::<Function>(name)
                        .ok()
                        .or_else(|| alias.and_then(|key| content.get::<Function>(key).ok()))
                })
            })
    };
    let init_fn = callback("init", None);
    let update_fn = callback("update", None);
    let render_fn = callback("render", Some("on_render"));
    let resize_fn = callback("resize", None);
    if init_fn.is_some() || update_fn.is_some() || render_fn.is_some() || resize_fn.is_some() {
        c.inline_lua = Some(InlineLuaScript {
            init_chunk: init_fn.map(|f| f.dump(false)),
            update_chunk: update_fn.map(|f| f.dump(false)),
            render_chunk: render_fn.map(|f| f.dump(false)),
            resize_chunk: resize_fn.map(|f| f.dump(false)),
            fields: c.content.fields.clone(),
        });
        c.kind = ComponentKind::Canvas;
        c.category = ComponentCategory::Animated;
    }

    if c.kind == ComponentKind::Canvas && c.content.script.is_none() && c.inline_lua.is_none() {
        if let Ok(raw_kind) = tbl.get::<String>("kind")
            && raw_kind.trim().eq_ignore_ascii_case("christmas_tree")
        {
            c.content.script = Some("effects.christmas_tree".to_string());
        } else if let Some(preset) = c.content.preset.clone() {
            c.content.script = Some(preset);
        }
    }

    Ok(c)
}

fn parse_content_declaration(content: &Table, container: &mut ContainerConfig) -> mlua::Result<()> {
    if content.raw_len() > 0 {
        let mut blocks = Vec::new();
        for block in content.sequence_values::<Table>() {
            let block = block?;
            let kind = block
                .get::<String>("kind")
                .or_else(|_| block.get::<String>("type"))
                .unwrap_or_else(|_| "text".into());
            if kind.eq_ignore_ascii_case("telemetry") || kind.eq_ignore_ascii_case("canvas") {
                return Err(mlua::Error::RuntimeError(
                    "Container content lists currently compose static text blocks; use telemetry or canvas as the single content value".into(),
                ));
            }
            if let Ok(text) = block.get::<String>("text") {
                blocks.push(text);
            }
        }
        container.kind = ComponentKind::Text;
        container.category = ComponentCategory::Static;
        if !blocks.is_empty() {
            container.content.text = Some(blocks.join("\n"));
        }
        return Ok(());
    }

    let kind = content
        .get::<String>("kind")
        .or_else(|_| content.get::<String>("type"));
    if let Ok(kind) = kind {
        container.kind = parse_component_kind(&kind);
        container.category = container.kind.expected_category();
    }
    if let Ok(text) = content.get::<String>("text") {
        container.content.text = Some(text);
    }
    if let Ok(script) = content.get::<String>("script") {
        container.content.script = Some(script);
    }
    if let Ok(fields) = content.get::<Table>("fields") {
        let fields = fields
            .sequence_values::<String>()
            .collect::<mlua::Result<Vec<_>>>()?;
        container.content.fields = Some(fields);
    }
    Ok(())
}

fn parse_component_kind(raw: &str) -> ComponentKind {
    match raw.trim().to_ascii_lowercase().as_str() {
        "header" => ComponentKind::Header,
        "greeting" => ComponentKind::Greeting,
        "system" => ComponentKind::System,
        "telemetry" => ComponentKind::Telemetry,
        "hardware" => ComponentKind::Hardware,
        "environment" => ComponentKind::Environment,
        "terminal" => ComponentKind::Terminal,
        "storage" => ComponentKind::Storage,
        "activity" => ComponentKind::Activity,
        "cpu" => ComponentKind::Cpu,
        "memory" => ComponentKind::Memory,
        "temperature" => ComponentKind::Temperature,
        "processes" => ComponentKind::Processes,
        "network" => ComponentKind::Network,
        "uptime" => ComponentKind::Uptime,
        "session" => ComponentKind::Session,
        "graph" => ComponentKind::Graph,
        "ascii_logo" => ComponentKind::AsciiLogo,
        "separator" => ComponentKind::Separator,
        "spinner" => ComponentKind::Spinner,
        "typewriter" => ComponentKind::Typewriter,
        "frames" => ComponentKind::Frames,
        "matrix" => ComponentKind::Matrix,
        "particles" => ComponentKind::Particles,
        "ascii_object" => ComponentKind::AsciiObject,
        "canvas" | "lua" | "shader" | "christmas_tree" => ComponentKind::Canvas,
        _ => ComponentKind::Text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documented_minimal_configuration_loads_with_header_telemetry_and_footer() {
        let bundle = crate::lua::load_lua_config_str(
            r##"
            egotop.config({
                name = "egotop",
                refresh_rate_ms = 1000,
                animation_fps = 30,
            })
            egotop.header({
                enabled = true,
                format = "{name}  |  {time}  |  CPU {cpu}%  |  RAM {mem}%",
            })
            egotop.footer({ enabled = true, text = "System telemetry", icon = "dots" })
            egotop.layout({
                padding = 1,
                gap = 1,
                containers = {
                    { id = "header", kind = "header", region = "top", height = 1, transparent = true },
                    {
                        id = "system",
                        title = "System",
                        content = egotop.telemetry({ "os", "host", "uptime", "cpu", "ram" }),
                    },
                    { id = "footer", kind = "spinner", region = "bottom", height = 1, transparent = true },
                },
            })
            "##,
            "documented-minimal-config-test",
            None,
        )
        .expect("the complete minimal documentation example should load");

        assert_eq!(bundle.config.general.name, "egotop");
        assert_eq!(bundle.config.ui.containers.len(), 3);
        let header = bundle
            .config
            .ui
            .containers
            .iter()
            .find(|c| c.name == "header")
            .unwrap();
        assert_eq!(header.kind, ComponentKind::Header);
        let system = bundle
            .config
            .ui
            .containers
            .iter()
            .find(|c| c.name == "system")
            .unwrap();
        assert_eq!(system.kind, ComponentKind::Canvas);
        assert!(
            system
                .inline_lua
                .as_ref()
                .and_then(|lua| lua.render_chunk.as_ref())
                .is_some()
        );
        let footer = bundle
            .config
            .ui
            .containers
            .iter()
            .find(|c| c.name == "footer")
            .unwrap();
        assert_eq!(footer.kind, ComponentKind::Spinner);
        assert_eq!(bundle.config.footer.icon.as_deref(), Some("dots"));
    }

    #[test]
    fn full_configuration_vm_exposes_the_live_metrics_api() {
        let lua = Lua::new();
        let state = Arc::new(Mutex::new(LuaConfigBundle::default()));
        register_egotop_api(&lua, state).unwrap();
        lua.load(
            r#"
            local live = egotop.sys()
            assert(type(live) == "table")
            assert(type(live.os) == "table")
            assert(type(live.cpu) == "table")
            assert(type(live.memory) == "table")
            assert(type(live.network.interfaces) == "table")
            assert(type(egotop.metrics) == "function")
            assert(type(egotop.metrics()) == "table")
            "#,
        )
        .exec()
        .expect("the full configuration VM should expose system metrics");
    }

    #[test]
    fn header_configuration_updates_all_renderer_properties() {
        let lua = Lua::new();
        let state = Arc::new(Mutex::new(LuaConfigBundle::default()));
        register_egotop_api(&lua, Arc::clone(&state)).unwrap();
        lua.load(
            r##"
            egotop.header({
                enabled = true,
                show_clock = false,
                show_date = false,
                show_indicators = false,
                show_fps = true,
                format = "{name} {cpu} {mem} {fps}",
                color = "#123456",
                align = "right",
            })
            "##,
        )
        .exec()
        .unwrap();

        let bundle = state.lock().unwrap();
        assert!(bundle.config.header.enabled);
        assert!(!bundle.config.header.show_clock);
        assert!(!bundle.config.header.show_date);
        assert!(!bundle.config.header.show_indicators);
        assert!(bundle.config.header.show_fps);
        assert_eq!(
            bundle.config.header.format.as_deref(),
            Some("{name} {cpu} {mem} {fps}")
        );
        assert_eq!(bundle.config.header.color.as_deref(), Some("#123456"));
        assert_eq!(bundle.config.header.align, Align::Right);
    }

    #[test]
    fn partial_configuration_updates_preserve_omitted_optional_values() {
        let bundle = crate::lua::load_lua_config_str(
            r##"
            egotop.config({ user_override = "kimas" })
            egotop.config({ name = "Egotop" })

            egotop.header({ format = "{name}", color = "#123456" })
            egotop.header({ enabled = false })

            egotop.footer({ icon = "dots", color = "#abcdef", animation = "pulse" })
            egotop.footer({ text = "updated" })

            egotop.background({ preset = "matrix" })
            egotop.background({ speed = 1.5 })
            "##,
            "partial-update-test",
            None,
        )
        .expect("partial configuration updates should load");

        assert_eq!(
            bundle.config.general.user_override.as_deref(),
            Some("kimas")
        );
        assert_eq!(bundle.config.header.format.as_deref(), Some("{name}"));
        assert_eq!(bundle.config.header.color.as_deref(), Some("#123456"));
        assert!(!bundle.config.header.enabled);
        assert_eq!(bundle.config.footer.icon.as_deref(), Some("dots"));
        assert_eq!(bundle.config.footer.color.as_deref(), Some("#abcdef"));
        assert_eq!(bundle.config.footer.animation.as_deref(), Some("pulse"));
        assert_eq!(bundle.config.footer.text, "updated");
        assert_eq!(bundle.config.background.preset.as_deref(), Some("matrix"));
        assert_eq!(bundle.config.background.speed, 1.5);
    }

    #[test]
    fn telemetry_constructor_returns_a_renderable_canvas_declaration() {
        let bundle = crate::lua::load_lua_config_str(
            r#"
            local registry = egotop.container_registry()
            registry:register("telemetry", {
                title = "Telemetry",
                content = egotop.telemetry({ "cpu", "ram" }),
            })
            registry:start({ "telemetry" })
            "#,
            "telemetry-constructor-test",
            None,
        )
        .expect("telemetry constructor should load");
        let panel = bundle
            .config
            .ui
            .containers
            .iter()
            .find(|container| container.name == "telemetry")
            .unwrap();
        assert_eq!(panel.kind, ComponentKind::Canvas);
        assert_eq!(
            panel.content.fields.as_deref(),
            Some(&["cpu".to_string(), "ram".to_string()][..])
        );
        assert!(
            panel
                .inline_lua
                .as_ref()
                .and_then(|script| script.render_chunk.as_ref())
                .is_some()
        );
    }

    #[test]
    fn background_base_and_layer_options_reach_the_runtime_schema() {
        let bundle = crate::lua::load_lua_config_str(
            r##"
            egotop.background({
                base = { color = "#123456", opacity = 0.75 },
                layers = {
                    {
                        effect = "starfield",
                        visible = false,
                        opacity = 0.25,
                        speed = 2.5,
                        density = 0.7,
                        intensity = 0.8,
                        z_index = 4,
                        color = "#abcdef",
                        secondary_color = "#fedcba",
                        chars = "*+.",
                        direction = "right",
                        asset = "scene",
                        sprite = "ASCII",
                        region = { x = 10, y = 20, width = 30, height = 40, unit = "cells" },
                    },
                },
            })
            "##,
            "background-options-test",
            None,
        )
        .expect("background configuration should load");

        assert_eq!(
            bundle.config.background.base.kind,
            BackgroundBaseType::Solid
        );
        assert_eq!(
            bundle.config.background.base.color.as_deref(),
            Some("#123456")
        );
        assert_eq!(bundle.config.background.base.opacity, 0.75);
        assert_eq!(bundle.config.background.layers.len(), 1);
        let layer = &bundle.config.background.layers[0];
        assert_eq!(
            layer.effect,
            crate::animation::BackgroundLayerKind::Starfield
        );
        assert!(!layer.visible);
        assert_eq!(layer.opacity, 0.25);
        assert_eq!(layer.speed, 2.5);
        assert_eq!(layer.density, 0.7);
        assert_eq!(layer.intensity, 0.8);
        assert_eq!(layer.z_index, 4);
        assert_eq!(layer.color.as_deref(), Some("#abcdef"));
        assert_eq!(layer.secondary_color.as_deref(), Some("#fedcba"));
        assert_eq!(layer.chars.as_deref(), Some("*+."));
        assert_eq!(layer.direction.as_deref(), Some("right"));
        assert_eq!(layer.asset.as_deref(), Some("scene"));
        assert_eq!(layer.sprite.as_deref(), Some("ASCII"));
        assert_eq!(layer.region.as_ref().unwrap().unit, RegionUnit::Cells);
        assert_eq!(layer.region.as_ref().unwrap().x, 10);
    }

    #[test]
    fn changing_background_base_back_to_theme_clears_transparent_mode() {
        let bundle = crate::lua::load_lua_config_str(
            r#"
            egotop.background({ base = { type = "transparent" } })
            egotop.background({ base = { type = "theme" } })
            "#,
            "background-theme-reset-test",
            None,
        )
        .expect("background reset configuration should load");
        assert_eq!(
            bundle.config.background.base.kind,
            BackgroundBaseType::Theme
        );
        assert!(!bundle.config.background.transparent);
    }

    #[test]
    fn container_callbacks_receive_configured_fields_in_inline_state() {
        let bundle = crate::lua::load_lua_config_str(
            r#"
            local registry = egotop.container_registry()
            registry:register("panel", {
                fields = { "cpu", "memory" },
                render = function(canvas, ctx)
                    assert(ctx.state.fields[1] == "cpu")
                    assert(ctx.state.fields[2] == "memory")
                end,
            })
            registry:start({ "panel" })
            "#,
            "inline-fields-test",
            None,
        )
        .expect("inline configuration should parse");
        let panel = bundle
            .config
            .ui
            .containers
            .iter()
            .find(|container| container.name == "panel")
            .unwrap();
        let inline = panel.inline_lua.as_ref().unwrap();
        assert_eq!(
            inline.fields.as_deref(),
            Some(&["cpu".to_string(), "memory".to_string()][..])
        );
    }
}
