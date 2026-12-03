use crate::config::{Align, BorderStyle, GraphStyle, StartupTrigger, ThemeConfig, ViewMode};
use crate::lua::LuaConfigBundle;
use crate::ui::borders::parse_border_style;
use crate::ui::canvas::{
    AnimationNode, AnimationNodeKind, CanvasLayoutConfig, CanvasNode, ColorStyle, LayoutDirection,
    NodeLayout, TextAlignment, TextNode,
};
use crate::ui::container::{
    ComponentAnimationConfig, ComponentCategory, ComponentKind, ContainerBorderConfig,
    ContainerConfig, ContainerGradient, ContainerSize, EffectPolicy, GradientDirection,
    InlineLuaScript, LayoutRegion, MosaicDirection, MosaicNode,
};
use mlua::{Function, Lua, LuaSerdeExt, Table, UserData, UserDataFields, UserDataMethods, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// Native Rust typed Canvas node exposed to Lua as opaque UserData.
/// Constructed exclusively via `egotop.text(options)` and `egotop.animation(options)`.
/// Nodes cannot render independently and must be inserted into a Container's Canvas.
#[derive(Debug, Clone)]
pub struct LuaCanvasNode {
    pub node: CanvasNode,
}

impl LuaCanvasNode {
    pub fn new(node: CanvasNode) -> Self {
        Self { node }
    }
}

impl UserData for LuaCanvasNode {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("node_type", |_, this| Ok(this.node.kind_name().to_string()));
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("type", |_, this, ()| Ok(this.node.kind_name().to_string()));
    }
}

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
                apply_general_config(&tbl, &mut bundle)?;
                Ok(())
            })?,
        )?;
    }

    // egotop.intro({ enabled = true, script = "...", duration_ms = 2400, skippable = true })
    {
        let st = Arc::clone(&state);
        egotop.set(
            "input_cursor",
            lua.create_function({
                let st = Arc::clone(&state);
                move |_, tbl: Table| {
                    validate_allowed_keys(
                        "egotop.input_cursor()",
                        &tbl,
                        &["style", "blink", "blink_ms", "blink_interval_ms"],
                    )?;
                    let mut bundle = st.lock().unwrap();
                    let mut cur = bundle.config.input_cursor;
                    if let Ok(Some(style_str)) = tbl.get::<Option<String>>("style") {
                        cur.style = crate::config::schema::InputCursorStyle::parse(&style_str)
                            .map_err(mlua::Error::runtime)?;
                    }
                    if let Ok(Some(bl)) = tbl.get::<Option<bool>>("blink") {
                        cur.blink = bl;
                    }
                    if let Ok(Some(ms)) = tbl
                        .get::<Option<u64>>("blink_ms")
                        .or_else(|_| tbl.get::<Option<u64>>("blink_interval_ms"))
                    {
                        cur.blink_interval_ms = ms.clamp(120, 5000);
                    }
                    bundle.config.input_cursor = cur;
                    crate::lua::editor::set_default_input_cursor(cur);
                    Ok(())
                }
            })?,
        )?;
        egotop.set(
            "intro",
            lua.create_function(move |_, tbl: Table| {
                let mut bundle = st.lock().unwrap();
                apply_intro_config(&tbl, &mut bundle)?;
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
                apply_wait_config(&tbl, &mut bundle)?;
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
                validate_allowed_keys(
                    "egotop.theme()",
                    &resolved,
                    &[
                        "name",
                        "background_transparent",
                        "background",
                        "panel_background",
                        "primary",
                        "secondary",
                        "accent",
                        "text",
                        "muted",
                        "border",
                        "danger",
                        "error",
                        "warning",
                        "success",
                        "info",
                        "border_type",
                        "borders",
                    ],
                )?;
                if let Ok(btbl) = resolved.get::<Table>("borders") {
                    validate_allowed_keys(
                        "egotop.theme().borders",
                        &btbl,
                        &[
                            "top_left",
                            "top_right",
                            "bottom_left",
                            "bottom_right",
                            "horizontal",
                            "vertical",
                        ],
                    )?;
                }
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
                apply_background_config(&tbl, &mut bundle)?;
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
                apply_header_config(&tbl, &mut bundle)?;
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
                apply_footer_config(&tbl, &mut bundle)?;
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
                validate_allowed_keys(
                    "egotop.layout()",
                    &tbl,
                    &["padding", "gap", "min_container_width", "cell_aspect", "containers"],
                )?;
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
                        let default_ratio = finite_clamp_f32(
                            tree.get::<f32>("default_ratio").unwrap_or(0.5),
                            0.05,
                            0.95,
                            0.5,
                        );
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
                            bundle.config.ui.cell_aspect = finite_clamp_f32(aspect, 0.2, 1.0, 0.5);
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
            let ratio = finite_clamp_f32(
                tbl.get::<f32>("default_ratio").unwrap_or(0.5),
                0.05,
                0.95,
                0.5,
            );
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
                for pair in tbl.pairs::<String, Table>() {
                    let (name, stbl) = pair?;
                    let cs = parse_container_style_table(&stbl)?;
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

    // egotop.text(options): constructs a native Rust TextNode owned by a Container's Canvas.
    egotop.set(
        "text",
        lua.create_function(|_, value: Value| {
            let tbl = match value {
                Value::Table(t) => t,
                other => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "egotop.text(options) expects an options table, got {}",
                        other.type_name()
                    )));
                }
            };
            let node = parse_text_node_table(&tbl)?;
            Ok(LuaCanvasNode::new(CanvasNode::Text(node)))
        })?,
    )?;

    // egotop.animation(options): constructs a native Rust AnimationNode owned by a Container's Canvas.
    egotop.set(
        "animation",
        lua.create_function(|_, value: Value| {
            let tbl = match value {
                Value::Table(t) => t,
                other => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "egotop.animation(options) expects an options table, got {}",
                        other.type_name()
                    )));
                }
            };
            let node = parse_animation_node_table(&tbl)?;
            Ok(LuaCanvasNode::new(CanvasNode::Animation(node)))
        })?,
    )?;

    // egotop.container(options): validates flat container declaration, Canvas layout, and typed nodes.
    egotop.set(
        "container",
        lua.create_function(|_, value: Value| {
            let tbl = match value {
                Value::Table(t) => t,
                other => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "egotop.container(options) expects an options table, got {}",
                        other.type_name()
                    )));
                }
            };
            if tbl.contains_key("children")? {
                return Err(mlua::Error::RuntimeError(
                    "A container cannot contain another container ('children' is forbidden)"
                        .to_string(),
                ));
            }
            if let Ok(layout_val) = tbl.get::<Value>("layout")
                && !layout_val.is_nil()
            {
                let Value::Table(ltbl) = layout_val else {
                    return Err(mlua::Error::RuntimeError(
                        "Container 'layout' must be a table ({ direction = ..., gap = ... })"
                            .to_string(),
                    ));
                };
                let _ = parse_canvas_layout_table(&ltbl)?;
            }
            if let Ok(content_val) = tbl.get::<Value>("content")
                && !content_val.is_nil()
            {
                validate_container_content_value(&content_val)?;
            }
            validate_allowed_keys(
                "egotop.container()",
                &tbl,
                &[
                    "id",
                    "name",
                    "description",
                    "visible",
                    "region",
                    "order",
                    "row",
                    "width",
                    "height",
                    "min_width",
                    "max_width",
                    "min_height",
                    "max_height",
                    "padding",
                    "transparent",
                    "align",
                    "border",
                    "color",
                    "background",
                    "gradient",
                    "opacity",
                    "font",
                    "graph_style",
                    "effects",
                    "category",
                    "kind",
                    "type",
                    "title",
                    "text",
                    "preset",
                    "script",
                    "metric",
                    "separator_char",
                    "frames",
                    "fields",
                    "layout",
                    "content",
                    "animation",
                    "init",
                    "update",
                    "render",
                    "on_render",
                    "on_event",
                    "resize",
                    "focusable",
                    "focus_order",
                ],
            )?;
            for cb_key in [
                "init",
                "update",
                "render",
                "on_render",
                "on_event",
                "resize",
            ] {
                let v = tbl.get::<Value>(cb_key)?;
                if !matches!(v, Value::Nil | Value::Function(_)) {
                    return Err(mlua::Error::runtime(format!(
                        "egotop.container().{cb_key} must be a function"
                    )));
                }
            }
            tbl.set("__egotop_container", true)?;
            Ok(tbl)
        })?,
    )?;

    // Live system metrics — data only; presentation stays in Lua
    crate::lua::metrics::register_sys_api(lua, &egotop)?;
    crate::lua::render_api::register_render_v2_api(lua, &egotop)?;
    egotop.set("math", crate::lua::canvas::create_math_table(lua)?)?;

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
            validate_allowed_keys(
                "egotop.mosaic()",
                &tbl,
                &[
                    "id",
                    "direction",
                    "split",
                    "ratio",
                    "children",
                    "padding",
                    "gap",
                    "min_container_width",
                    "cell_aspect",
                    "__egotop_mosaic",
                    "default_ratio",
                    "default_direction",
                    "containers",
                ],
            )?;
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
                let ratio = finite_clamp_f32(
                    tbl.get::<f32>("ratio").unwrap_or(default_ratio),
                    0.05,
                    0.95,
                    default_ratio,
                );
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
            let ratio = finite_clamp_f32(
                tbl.get::<f32>("ratio").unwrap_or(default_ratio),
                0.05,
                0.95,
                default_ratio,
            );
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

// Strictly validates that every string key in a Lua options table belongs to `allowed`.
// Rejects unknown or misspelled fields immediately with a clear, actionable error message.

fn finite_clamp_f32(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_nan() {
        fallback
    } else {
        v.clamp(lo, hi)
    }
}

pub fn validate_allowed_keys(context: &str, tbl: &Table, allowed: &[&str]) -> mlua::Result<()> {
    let mut unknown = Vec::new();
    for pair in tbl.pairs::<Value, Value>() {
        let (k, _) = pair?;
        if let Value::String(s) = k {
            let key = s.to_str()?.to_string();
            if key == "__egotop_container" {
                continue;
            }
            if !allowed.iter().any(|a| *a == key) {
                unknown.push(key);
            }
        }
    }
    if !unknown.is_empty() {
        unknown.sort();
        return Err(mlua::Error::RuntimeError(format!(
            "Unknown field(s) {} in {context}. Valid fields: {}",
            unknown
                .iter()
                .map(|k| format!("'{k}'"))
                .collect::<Vec<_>>()
                .join(", "),
            allowed.join(", ")
        )));
    }
    Ok(())
}

fn apply_intro_config(tbl: &Table, bundle: &mut LuaConfigBundle) -> mlua::Result<()> {
    validate_allowed_keys(
        "egotop.intro()",
        tbl,
        &["enabled", "script", "duration_ms", "duration", "skippable"],
    )?;
    let intro = &mut bundle.config.intro;
    intro.enabled = tbl.get::<Option<bool>>("enabled")?.unwrap_or(true);
    if tbl.contains_key("script")? {
        match tbl.get::<Value>("script")? {
            Value::String(s) => {
                let raw = s.to_str()?.trim().to_string();
                if raw.is_empty() {
                    return Err(mlua::Error::RuntimeError(
                        "egotop.intro().script cannot be empty".into(),
                    ));
                }
                intro.script = Some(raw);
            }
            Value::Nil => intro.script = None,
            other => {
                return Err(mlua::Error::RuntimeError(format!(
                    "egotop.intro().script must be a string, got {}",
                    other.type_name()
                )));
            }
        }
    }
    if let Ok(ms) = tbl.get::<u64>("duration_ms") {
        intro.duration_ms = ms.clamp(100, 30_000);
    } else if let Ok(secs) = tbl.get::<f64>("duration") {
        if !secs.is_finite() || secs <= 0.0 {
            return Err(mlua::Error::RuntimeError(
                "egotop.intro().duration must be a positive number of seconds".into(),
            ));
        }
        intro.duration_ms = ((secs * 1000.0).round() as u64).clamp(100, 30_000);
    }
    if let Some(skip) = tbl.get::<Option<bool>>("skippable")? {
        intro.skippable = skip;
    }
    if intro.enabled && intro.script.is_none() {
        return Err(mlua::Error::RuntimeError(
            "egotop.intro() requires 'script' when enabled = true".into(),
        ));
    }
    Ok(())
}

fn apply_general_config(tbl: &Table, bundle: &mut LuaConfigBundle) -> mlua::Result<()> {
    validate_allowed_keys(
        "egotop.config()",
        tbl,
        &[
            "name",
            "greeting",
            "user_override",
            "message",
            "refresh_rate_ms",
            "refresh_rate",
            "fps",
            "animation_fps",
            "time_format",
            "date_format",
            "hide_unavailable",
            "default_page",
            "view_mode",
            "startup_animation",
            "startup_duration_ms",
            "font",
            "ascii_fallback",
            "use_nerd_fonts",
            "marquee_speed",
            "border",
        ],
    )?;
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

    if tbl.contains_key("border")? {
        match tbl.get::<Value>("border")? {
            Value::Table(border) => bundle.config.border = parse_border_table(&border)?,
            Value::Nil => {}
            _ => {
                return Err(mlua::Error::RuntimeError(
                    "egotop.config.border must be a table".into(),
                ));
            }
        }
    }
    Ok(())
}

fn apply_wait_config(tbl: &Table, bundle: &mut LuaConfigBundle) -> mlua::Result<()> {
    validate_allowed_keys(
        "egotop.wait()",
        tbl,
        &["enabled", "message", "trigger", "animation", "cursor"],
    )?;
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
        validate_allowed_keys(
            "egotop.wait().cursor",
            &cursor_tbl,
            &[
                "enabled",
                "character",
                "color",
                "blink",
                "blink_interval_ms",
            ],
        )?;
        if let Ok(ms) = cursor_tbl.get::<u64>("blink_interval_ms") {
            bundle.config.startup.cursor.blink_interval = ms.max(50);
        }
    }
    Ok(())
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
    if let Ok(v) = tbl.get::<String>("focus_border") {
        cfg.focus_border = Some(v);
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

fn parse_lua_effect_entry(val: Value) -> Option<crate::lua::LuaEffectSpec> {
    match val {
        Value::String(s) => {
            let name = s.to_str().ok()?.trim().to_string();
            if name.is_empty()
                || name.eq_ignore_ascii_case("none")
                || name.eq_ignore_ascii_case("off")
            {
                return None;
            }
            Some(crate::lua::LuaEffectSpec {
                name,
                fps: 24,
                density: 0.7,
                speed: 1.0,
                color: None,
                head_color: None,
                charset: None,
                spacing: None,
                char_glyph: None,
                count: None,
            })
        }
        Value::Table(t) => {
            let mut spec = crate::lua::LuaEffectSpec::from_lua_table(&t)?;
            if spec.name == "none"
                && let Ok(script) = t.get::<String>("script")
            {
                spec.name = script;
            }
            if let Ok(sp) = t.get::<f32>("speed") {
                spec.speed = finite_clamp_f32(sp, 0.05, 10.0, 1.0);
            }
            if let Ok(den) = t.get::<f32>("density") {
                spec.density = finite_clamp_f32(den, 0.0, 1.0, 0.65);
            }
            if spec.name.trim().is_empty() || spec.name.eq_ignore_ascii_case("none") {
                None
            } else {
                Some(spec)
            }
        }
        _ => None,
    }
}

fn apply_background_config(tbl: &Table, bundle: &mut LuaConfigBundle) -> mlua::Result<()> {
    validate_allowed_keys(
        "egotop.background()",
        tbl,
        &[
            "enabled", "color", "opacity", "gradient", "effect", "effects",
        ],
    )?;
    let bg = &mut bundle.config.background;
    bg.enabled = tbl
        .get::<Option<bool>>("enabled")
        .ok()
        .flatten()
        .unwrap_or(true);
    bg.effect = crate::config::EffectKind::None;
    bg.preset = None;
    bg.layers.clear();
    bg.lua_effects.clear();
    bundle.effect_specs.clear();
    bg.transparent = false;
    bg.base.kind = crate::config::schema::BackgroundBaseType::Theme;
    bg.base.gradient = None;

    if tbl.contains_key("color").unwrap_or(false) {
        match tbl.get::<Option<String>>("color") {
            Ok(Some(c)) if c.trim().eq_ignore_ascii_case("transparent") => {
                bg.transparent = true;
                bg.base.color = None;
                bg.base.kind = crate::config::schema::BackgroundBaseType::Transparent;
            }
            Ok(Some(c)) if !c.trim().is_empty() => {
                bg.base.color = Some(c);
                bg.base.kind = crate::config::schema::BackgroundBaseType::Solid;
            }
            Ok(Some(_)) | Ok(None) => {
                bg.base.color = None;
                bg.base.kind = crate::config::schema::BackgroundBaseType::Theme;
            }
            Err(_) => {}
        }
    }

    if let Ok(gtbl) = tbl.get::<Table>("gradient")
        && let Some(grad) = parse_gradient_table(&gtbl)
    {
        bg.base.gradient = Some(grad);
        bg.base.kind = crate::config::schema::BackgroundBaseType::Gradient;
    }

    if let Ok(opacity) = tbl.get::<f32>("opacity") {
        bg.opacity = finite_clamp_f32(opacity, 0.0, 1.0, 1.0);
        bg.base.opacity = bg.opacity;
    } else if let Ok(opacity) = tbl.get::<i64>("opacity") {
        bg.opacity = finite_clamp_f32(opacity as f32, 0.0, 1.0, 1.0);
        bg.base.opacity = bg.opacity;
    }

    // Native animated background canvas effects: `effect = "name" | { ... }` or `effects = { ... }`.
    if let Ok(val) = tbl.get::<Value>("effect")
        && !val.is_nil()
        && let Some(spec) = parse_lua_effect_entry(val)
    {
        bg.lua_effects.push(spec.clone());
        bundle.effect_specs.push(spec);
    }
    if let Ok(list) = tbl.get::<Table>("effects") {
        for val in list.sequence_values::<Value>().flatten() {
            if let Some(spec) = parse_lua_effect_entry(val) {
                bg.lua_effects.push(spec.clone());
                bundle.effect_specs.push(spec);
            }
        }
    }
    Ok(())
}

fn apply_header_config(tbl: &Table, bundle: &mut LuaConfigBundle) -> mlua::Result<()> {
    validate_allowed_keys(
        "egotop.header()",
        tbl,
        &[
            "enabled",
            "show_clock",
            "show_date",
            "show_indicators",
            "show_fps",
            "format",
            "color",
            "align",
        ],
    )?;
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
    Ok(())
}

fn apply_footer_config(tbl: &Table, bundle: &mut LuaConfigBundle) -> mlua::Result<()> {
    validate_allowed_keys(
        "egotop.footer()",
        tbl,
        &[
            "enabled",
            "text",
            "icon",
            "color",
            "align",
            "animation",
            "fps",
        ],
    )?;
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
    Ok(())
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

fn parse_border_table(tbl: &Table) -> mlua::Result<ContainerBorderConfig> {
    validate_allowed_keys("border", tbl, &["enabled", "style", "color", "title"])?;
    let enabled = tbl.get::<Option<bool>>("enabled")?.unwrap_or(true);
    let style = match tbl.get::<Option<String>>("style")? {
        Some(raw) => Some(parse_border_style(&raw).map_err(mlua::Error::RuntimeError)?),
        None => None,
    };
    let color = tbl.get::<Option<String>>("color")?;
    if let Some(color) = &color
        && !crate::config::schema::is_valid_color_spec(color)
    {
        return Err(mlua::Error::RuntimeError(format!(
            "Invalid border color '{color}' (use #RRGGBB, a named color, or 'reset')"
        )));
    }
    let title = tbl.get::<Option<String>>("title")?;
    Ok(ContainerBorderConfig {
        enabled: enabled && style != Some(BorderStyle::None),
        style,
        color,
        title,
    })
}

fn parse_backdrop_table(
    tbl: &Table,
    ctx: &str,
) -> mlua::Result<crate::ui::container::ContainerBackdrop> {
    validate_allowed_keys(ctx, tbl, &["dim", "blur", "tint"])?;
    let dim = match tbl.get::<Value>("dim")? {
        Value::Nil => 0.55,
        Value::Number(n) => finite_clamp_f32(n as f32, 0.0, 1.0, 0.55),
        Value::Integer(i) => finite_clamp_f32(i as f32, 0.0, 1.0, 0.55),
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "{ctx}.dim must be a number in 0.0..=1.0, got {}",
                other.type_name()
            )));
        }
    };
    let blur = match tbl.get::<Value>("blur")? {
        Value::Nil => 0,
        Value::Integer(i) => i.clamp(0, 8) as u8,
        Value::Number(n) if n.is_finite() => (n.round() as i64).clamp(0, 8) as u8,
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "{ctx}.blur must be an integer 0..=8, got {}",
                other.type_name()
            )));
        }
    };
    let tint = match tbl.get::<Option<String>>("tint")? {
        Some(t) => {
            if !crate::config::schema::is_valid_color_spec(&t) {
                return Err(mlua::Error::RuntimeError(format!(
                    "Invalid {ctx}.tint color '{t}' (use #RRGGBB, a named color, or 'reset')"
                )));
            }
            Some(t)
        }
        None => None,
    };
    Ok(crate::ui::container::ContainerBackdrop { dim, blur, tint })
}

fn parse_container_style_table(tbl: &Table) -> mlua::Result<crate::ui::container::ContainerStyle> {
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
    style.border_color = tbl.get::<Option<String>>("border_color")?;
    if let Some(color) = &style.border_color
        && !crate::config::schema::is_valid_color_spec(color)
    {
        return Err(mlua::Error::RuntimeError(format!(
            "Invalid container border color '{color}' (use #RRGGBB, a named color, or 'reset')"
        )));
    }
    if let Some(raw) = tbl.get::<Option<String>>("border_style")? {
        style.border_style = Some(parse_border_style(&raw).map_err(mlua::Error::RuntimeError)?);
    }
    if let Ok(gtbl) = tbl.get::<Table>("gradient") {
        style.gradient = parse_gradient_table(&gtbl);
    }
    if let Ok(op) = tbl.get::<f32>("opacity") {
        style.opacity = Some(finite_clamp_f32(op, 0.0, 1.0, 1.0));
    }
    if tbl.contains_key("backdrop")? {
        match tbl.get::<Value>("backdrop")? {
            Value::Table(bt) => {
                style.backdrop = Some(parse_backdrop_table(&bt, "container_style.backdrop")?);
            }
            Value::Nil | Value::Boolean(false) => {
                style.backdrop = None;
            }
            other => {
                return Err(mlua::Error::RuntimeError(format!(
                    "container_style.backdrop must be a table, got {}",
                    other.type_name()
                )));
            }
        }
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
    Ok(style)
}

fn parse_container_table(tbl: &Table, index: usize) -> mlua::Result<ContainerConfig> {
    if tbl.contains_key("children")? {
        return Err(mlua::Error::RuntimeError(
            "A container cannot contain another container ('children' is forbidden)".to_string(),
        ));
    }

    validate_allowed_keys(
        "egotop.container()",
        tbl,
        &[
            "id",
            "name",
            "description",
            "visible",
            "region",
            "order",
            "row",
            "width",
            "height",
            "min_width",
            "max_width",
            "min_height",
            "max_height",
            "padding",
            "transparent",
            "align",
            "border",
            "color",
            "background",
            "gradient",
            "opacity",
            "backdrop",
            "font",
            "graph_style",
            "effects",
            "category",
            "kind",
            "type",
            "title",
            "text",
            "preset",
            "script",
            "metric",
            "separator_char",
            "frames",
            "fields",
            "layout",
            "content",
            "animation",
            "init",
            "update",
            "render",
            "on_render",
            "on_event",
            "resize",
            "focusable",
            "focus_order",
        ],
    )?;
    let mut c = ContainerConfig {
        name: tbl
            .get::<String>("id")
            .or_else(|_| tbl.get::<String>("name"))
            .unwrap_or_else(|_| format!("container_{}", index + 1)),
        description: tbl.get::<String>("description").unwrap_or_default(),
        ..ContainerConfig::default()
    };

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
    if tbl.contains_key("border")? {
        match tbl.get::<Value>("border")? {
            Value::Table(border) => c.border = Some(parse_border_table(&border)?),
            Value::Nil => {}
            _ => {
                return Err(mlua::Error::RuntimeError(format!(
                    "Container '{}' border must be a table",
                    c.name
                )));
            }
        }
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
        c.opacity = Some(finite_clamp_f32(op, 0.0, 1.0, 1.0));
    }
    if tbl.contains_key("backdrop")? {
        match tbl.get::<Value>("backdrop")? {
            Value::Table(bt) => {
                c.backdrop = Some(parse_backdrop_table(&bt, "container.backdrop")?);
                let has_explicit_transp = tbl.get::<Option<bool>>("transparent")?.is_some();
                let has_explicit_bg = tbl.get::<Option<String>>("background")?.is_some()
                    || tbl.get::<Option<Table>>("gradient")?.is_some();
                if !has_explicit_transp && !has_explicit_bg {
                    c.transparent = true;
                }
            }
            Value::Nil | Value::Boolean(false) => {
                c.backdrop = None;
            }
            other => {
                return Err(mlua::Error::RuntimeError(format!(
                    "Container '{}' backdrop must be a table, got {}",
                    c.name,
                    other.type_name()
                )));
            }
        }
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
    c.canvas.set_owner(&c.name);
    if let Ok(layout_val) = tbl.get::<Value>("layout")
        && !layout_val.is_nil()
    {
        let Value::Table(ltbl) = layout_val else {
            return Err(mlua::Error::RuntimeError(format!(
                "Container '{}' layout must be a table",
                c.name
            )));
        };
        c.canvas.set_layout(parse_canvas_layout_table(&ltbl)?);
    }
    if let Ok(content_val) = tbl.get::<Value>("content")
        && !content_val.is_nil()
    {
        parse_content_value(&content_val, &mut c)?;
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
    if let Ok(Some(v)) = tbl.get::<Option<bool>>("focusable") {
        c.focusable = Some(v);
    }
    if let Ok(Some(v)) = tbl.get::<Option<i32>>("focus_order") {
        c.focus_order = Some(v);
    }
    let resize_fn = callback("resize", None);
    let on_event_fn = callback("on_event", None);
    if init_fn.is_some()
        || update_fn.is_some()
        || render_fn.is_some()
        || resize_fn.is_some()
        || on_event_fn.is_some()
    {
        c.inline_lua = Some(InlineLuaScript {
            init_chunk: init_fn.map(|f| f.dump(false)),
            update_chunk: update_fn.map(|f| f.dump(false)),
            render_chunk: render_fn.map(|f| f.dump(false)),
            resize_chunk: resize_fn.map(|f| f.dump(false)),
            on_event_chunk: on_event_fn.map(|f| f.dump(false)),
            fields: c.content.fields.clone(),
        });
        c.kind = ComponentKind::Canvas;
        c.category = ComponentCategory::Animated;
    }

    if c.kind == ComponentKind::Canvas
        && c.content.script.is_none()
        && c.inline_lua.is_none()
        && let Some(preset) = c.content.preset.clone()
    {
        c.content.script = Some(preset);
    }

    Ok(c)
}

fn parse_color_style_value(val: Value, field_name: &str) -> mlua::Result<ColorStyle> {
    match val {
        Value::String(s) => {
            let raw = s.to_str()?.to_string();
            ColorStyle::new(raw, 1.0).map_err(mlua::Error::RuntimeError)
        }
        Value::Table(tbl) => {
            let color = match tbl.get::<Value>("color")? {
                Value::Nil => None,
                Value::String(s) => Some(s.to_str()?.to_string()),
                other => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "{field_name}.color must be a string, got {}",
                        other.type_name()
                    )));
                }
            };
            let opacity = match tbl.get::<Value>("opacity")? {
                Value::Nil => 1.0,
                Value::Number(n) => n as f32,
                Value::Integer(n) => n as f32,
                other => {
                    return Err(mlua::Error::RuntimeError(format!(
                        "{field_name}.opacity must be a number in 0.0..=1.0, got {}",
                        other.type_name()
                    )));
                }
            };
            let style = ColorStyle { color, opacity };
            style.validate().map_err(mlua::Error::RuntimeError)?;
            Ok(style)
        }
        other => Err(mlua::Error::RuntimeError(format!(
            "{field_name} must be a table ({{ color = ..., opacity = ... }}) or color string, got {}",
            other.type_name()
        ))),
    }
}

fn parse_node_layout_table(tbl: &Table) -> mlua::Result<NodeLayout> {
    validate_allowed_keys(
        "node.layout",
        tbl,
        &["weight", "min_size", "max_size", "align", "alignment"],
    )?;
    let mut layout = NodeLayout::default();
    match tbl.get::<Value>("weight")? {
        Value::Nil => {}
        Value::Number(n) => layout.weight = n as f32,
        Value::Integer(n) => layout.weight = n as f32,
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "layout.weight must be a positive number, got {}",
                other.type_name()
            )));
        }
    }
    match tbl.get::<Value>("min_size")? {
        Value::Nil => {}
        Value::Integer(n) if n >= 0 => layout.min_size = Some(n as u16),
        Value::Number(n) if n.is_finite() && n >= 0.0 => layout.min_size = Some(n as u16),
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "layout.min_size must be a non-negative integer, got {}",
                other.type_name()
            )));
        }
    }
    match tbl.get::<Value>("max_size")? {
        Value::Nil => {}
        Value::Integer(n) if n >= 0 => layout.max_size = Some(n as u16),
        Value::Number(n) if n.is_finite() && n >= 0.0 => layout.max_size = Some(n as u16),
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "layout.max_size must be a non-negative integer, got {}",
                other.type_name()
            )));
        }
    }
    let align_val = match tbl.get::<Value>("align")? {
        Value::Nil => tbl.get::<Value>("alignment")?,
        v => v,
    };
    match align_val {
        Value::Nil => {}
        Value::String(s) => {
            layout.align =
                Some(TextAlignment::parse(&s.to_str()?).map_err(mlua::Error::RuntimeError)?);
        }
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "layout.align must be a string, got {}",
                other.type_name()
            )));
        }
    }
    layout.validate().map_err(mlua::Error::RuntimeError)?;
    Ok(layout)
}

fn parse_canvas_layout_table(tbl: &Table) -> mlua::Result<CanvasLayoutConfig> {
    validate_allowed_keys("container.layout", tbl, &["direction", "gap"])?;
    let mut cfg = CanvasLayoutConfig::default();
    match tbl.get::<Value>("direction")? {
        Value::Nil => {}
        Value::String(s) => {
            cfg.direction =
                LayoutDirection::parse(&s.to_str()?).map_err(mlua::Error::RuntimeError)?;
        }
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "layout.direction must be 'horizontal' or 'vertical', got {}",
                other.type_name()
            )));
        }
    }
    match tbl.get::<Value>("gap")? {
        Value::Nil => {}
        Value::Integer(n) if n >= 0 => cfg.gap = n as u16,
        Value::Number(n) if n.is_finite() && n >= 0.0 => cfg.gap = n as u16,
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "layout.gap must be a non-negative integer, got {}",
                other.type_name()
            )));
        }
    }
    Ok(cfg)
}

fn parse_text_node_table(tbl: &Table) -> mlua::Result<TextNode> {
    for forbidden in ["children", "containers", "border", "region"] {
        if tbl.contains_key(forbidden)? {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.text() cannot declare Container property '{forbidden}'; TextNode belongs inside a Container's Canvas"
            )));
        }
    }
    validate_allowed_keys(
        "egotop.text()",
        tbl,
        &[
            "content",
            "alignment",
            "align",
            "wrap",
            "foreground",
            "background",
            "layout",
        ],
    )?;
    let mut node = TextNode::default();
    match tbl.get::<Value>("content")? {
        Value::Nil => {}
        Value::String(s) => node.content = s.to_str()?.to_string(),
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.text().content must be a string, got {}",
                other.type_name()
            )));
        }
    }
    let align_val = match tbl.get::<Value>("alignment")? {
        Value::Nil => tbl.get::<Value>("align")?,
        v => v,
    };
    match align_val {
        Value::Nil => {}
        Value::String(s) => {
            node.alignment =
                TextAlignment::parse(&s.to_str()?).map_err(mlua::Error::RuntimeError)?;
        }
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.text().alignment must be a string, got {}",
                other.type_name()
            )));
        }
    }
    match tbl.get::<Value>("wrap")? {
        Value::Nil => {}
        Value::Boolean(b) => node.wrap = b,
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.text().wrap must be a boolean, got {}",
                other.type_name()
            )));
        }
    }
    let fg_val = tbl.get::<Value>("foreground")?;
    if !fg_val.is_nil() {
        node.foreground = parse_color_style_value(fg_val, "egotop.text().foreground")?;
    }
    let bg_val = tbl.get::<Value>("background")?;
    if !bg_val.is_nil() {
        node.background = Some(parse_color_style_value(bg_val, "egotop.text().background")?);
    }
    match tbl.get::<Value>("layout")? {
        Value::Nil => {}
        Value::Table(ltbl) => node.layout = parse_node_layout_table(&ltbl)?,
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.text().layout must be a table, got {}",
                other.type_name()
            )));
        }
    }
    node.validate().map_err(mlua::Error::RuntimeError)?;
    Ok(node)
}

fn parse_animation_node_table(tbl: &Table) -> mlua::Result<AnimationNode> {
    for forbidden in ["children", "containers", "border", "region"] {
        if tbl.contains_key(forbidden)? {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.animation() cannot declare Container property '{forbidden}'; AnimationNode belongs inside a Container's Canvas"
            )));
        }
    }
    validate_allowed_keys(
        "egotop.animation()",
        tbl,
        &[
            "type",
            "kind",
            "script",
            "style",
            "text",
            "frames",
            "fps",
            "speed",
            "density",
            "loop_anim",
            "loop",
            "color",
            "alignment",
            "align",
            "layout",
        ],
    )?;
    let mut node = AnimationNode::default();
    let script_opt = match tbl.get::<Value>("script")? {
        Value::Nil => None,
        Value::String(s) => Some(s.to_str()?.to_string()),
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.animation().script must be a string, got {}",
                other.type_name()
            )));
        }
    };
    node.script = script_opt.clone();

    let kind_val = tbl.get::<Value>("type")?;
    let kind_val = if kind_val.is_nil() {
        tbl.get::<Value>("kind")?
    } else {
        kind_val
    };
    match kind_val {
        Value::String(s) => {
            node.kind =
                AnimationNodeKind::parse(&s.to_str()?).map_err(mlua::Error::RuntimeError)?;
        }
        Value::Nil if script_opt.is_some() => {
            node.kind = AnimationNodeKind::Script;
        }
        Value::Nil => {
            return Err(mlua::Error::RuntimeError(
                "egotop.animation() requires 'type' (e.g. 'spinner', 'typewriter', 'matrix', 'particles', 'frames', 'ascii_object', or 'script')"
                    .to_string(),
            ));
        }
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.animation().type must be a string, got {}",
                other.type_name()
            )));
        }
    }

    if let Value::String(s) = tbl.get::<Value>("style")? {
        node.style = Some(s.to_str()?.to_string());
    }
    if let Value::String(s) = tbl.get::<Value>("text")? {
        node.text = Some(s.to_str()?.to_string());
    }
    match tbl.get::<Value>("frames")? {
        Value::Nil => {}
        Value::Table(ftbl) => {
            node.frames = ftbl
                .sequence_values::<String>()
                .collect::<mlua::Result<Vec<_>>>()?;
        }
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.animation().frames must be an array of strings, got {}",
                other.type_name()
            )));
        }
    }
    match tbl.get::<Value>("fps")? {
        Value::Nil => {}
        Value::Integer(n) if n > 0 => node.fps = Some(n as u32),
        Value::Number(n) if n.is_finite() && n >= 1.0 => node.fps = Some(n as u32),
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.animation().fps must be a positive integer (1..=120), got {}",
                other.type_name()
            )));
        }
    }
    match tbl.get::<Value>("speed")? {
        Value::Nil => {}
        Value::Number(n) => node.speed = n as f32,
        Value::Integer(n) => node.speed = n as f32,
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.animation().speed must be a positive number, got {}",
                other.type_name()
            )));
        }
    }
    match tbl.get::<Value>("density")? {
        Value::Nil => {}
        Value::Number(n) => node.density = Some(n as f32),
        Value::Integer(n) => node.density = Some(n as f32),
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.animation().density must be a number in 0.0..=1.0, got {}",
                other.type_name()
            )));
        }
    }
    if let Ok(b) = tbl.get::<bool>("loop_anim") {
        node.loop_anim = b;
    } else if let Ok(b) = tbl.get::<bool>("loop") {
        node.loop_anim = b;
    }
    if let Value::String(s) = tbl.get::<Value>("color")? {
        node.color = Some(s.to_str()?.to_string());
    }
    let align_val = match tbl.get::<Value>("alignment")? {
        Value::Nil => tbl.get::<Value>("align")?,
        v => v,
    };
    if let Value::String(s) = align_val {
        node.alignment = TextAlignment::parse(&s.to_str()?).map_err(mlua::Error::RuntimeError)?;
    }
    match tbl.get::<Value>("layout")? {
        Value::Nil => {}
        Value::Table(ltbl) => node.layout = parse_node_layout_table(&ltbl)?,
        other => {
            return Err(mlua::Error::RuntimeError(format!(
                "egotop.animation().layout must be a table, got {}",
                other.type_name()
            )));
        }
    }
    node.validate().map_err(mlua::Error::RuntimeError)?;
    Ok(node)
}

fn validate_container_content_value(content_val: &Value) -> mlua::Result<()> {
    match content_val {
        Value::UserData(ud) => {
            let _ = ud.borrow::<LuaCanvasNode>().map_err(|_| {
                mlua::Error::RuntimeError(
                    "Invalid Canvas node in container content; use egotop.text() or egotop.animation()"
                        .to_string(),
                )
            })?;
            Ok(())
        }
        Value::Table(tbl) => {
            if tbl.get::<bool>("__egotop_container").unwrap_or(false) {
                return Err(mlua::Error::RuntimeError(
                    "A Container cannot be placed inside another Container's Canvas".to_string(),
                ));
            }
            if tbl.raw_len() > 0 {
                for idx in 1..=tbl.raw_len() {
                    let item: Value = tbl.raw_get(idx)?;
                    match item {
                        Value::UserData(ud) => {
                            let _ = ud.borrow::<LuaCanvasNode>().map_err(|_| {
                                mlua::Error::RuntimeError(format!(
                                    "Container content[{idx}] is not a valid Canvas node; use egotop.text() or egotop.animation()"
                                ))
                            })?;
                        }
                        Value::Table(inner)
                            if inner.get::<bool>("__egotop_container").unwrap_or(false) =>
                        {
                            return Err(mlua::Error::RuntimeError(format!(
                                "Container content[{idx}] cannot be a nested Container"
                            )));
                        }
                        other => {
                            return Err(mlua::Error::RuntimeError(format!(
                                "Container content[{idx}] must be a Canvas node constructed via egotop.text() or egotop.animation(), got {}",
                                other.type_name()
                            )));
                        }
                    }
                }
            }
            Ok(())
        }
        other => Err(mlua::Error::RuntimeError(format!(
            "Container 'content' must be a Canvas node, a list of Canvas nodes, or a component declaration table, got {}",
            other.type_name()
        ))),
    }
}

fn parse_content_value(content_val: &Value, container: &mut ContainerConfig) -> mlua::Result<()> {
    validate_container_content_value(content_val)?;

    match content_val {
        Value::UserData(ud) => {
            let node = ud.borrow::<LuaCanvasNode>()?.node.clone();
            let has_anim = node.is_animation();
            container
                .canvas
                .set_nodes(vec![node])
                .map_err(mlua::Error::RuntimeError)?;
            container.kind = ComponentKind::Canvas;
            container.category = if has_anim {
                ComponentCategory::Animated
            } else {
                ComponentCategory::Static
            };
            Ok(())
        }
        Value::Table(content) => {
            if content.raw_len() > 0 {
                let mut nodes = Vec::with_capacity(content.raw_len());
                for idx in 1..=content.raw_len() {
                    let item: Value = content.raw_get(idx)?;
                    if let Value::UserData(ud) = item {
                        nodes.push(ud.borrow::<LuaCanvasNode>()?.node.clone());
                    }
                }
                let has_anim = nodes.iter().any(|n| n.is_animation());
                container
                    .canvas
                    .set_nodes(nodes)
                    .map_err(mlua::Error::RuntimeError)?;
                container.kind = ComponentKind::Canvas;
                container.category = if has_anim {
                    ComponentCategory::Animated
                } else {
                    ComponentCategory::Static
                };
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
        _ => unreachable!(),
    }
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
        "canvas" | "lua" | "shader" => ComponentKind::Canvas,
        _ => ComponentKind::Text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::schema::BackgroundBaseType;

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

            egotop.background({ color = "#112233", opacity = 0.5 })
            egotop.background({ opacity = 0.75 })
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
        assert_eq!(
            bundle.config.background.base.color.as_deref(),
            Some("#112233")
        );
        assert!((bundle.config.background.opacity - 0.75).abs() < f32::EPSILON);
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
    fn background_color_and_opacity_reach_the_runtime_schema() {
        let bundle = crate::lua::load_lua_config_str(
            r##"
            egotop.background({
                color = "#123456",
                opacity = 0.75,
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
        assert!((bundle.config.background.opacity - 0.75).abs() < f32::EPSILON);
        assert!(bundle.config.background.layers.is_empty());
        assert!(bundle.config.background.preset.is_none());
        assert_eq!(
            bundle.config.background.effect,
            crate::config::EffectKind::None
        );
        assert!(bundle.config.background.enabled);
    }

    #[test]
    fn changing_background_base_back_to_theme_clears_transparent_mode() {
        let bundle = crate::lua::load_lua_config_str(
            r##"
            egotop.background({ color = "#000000", opacity = 0.2 })
            egotop.background({ color = "", opacity = 0.38 })
            "##,
            "background-theme-reset-test",
            None,
        )
        .expect("background reset configuration should load");
        assert_eq!(
            bundle.config.background.base.kind,
            BackgroundBaseType::Theme
        );
        assert!(bundle.config.background.base.color.is_none());
        assert!((bundle.config.background.opacity - 0.38).abs() < f32::EPSILON);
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
