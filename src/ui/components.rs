use crate::animation::{
    AnimationCatalog, BackgroundEffect, GeometryRenderer, MatrixEffect, ParticlesEffect,
    ShapeDrawParams, ShapePrimitive, ShapeSpec, TextDirection, TextEffectKind, TextRenderParams,
    TimelineClock, evaluate_text_cells, rasterize_contour,
};
use crate::config::{BackgroundConfig, Config};
use crate::lua::LuaCanvasInstance;
use crate::ui::canvas::{AnimationNode, AnimationNodeKind, Canvas, CanvasNode, TextAlignment};
use crate::ui::container::{ComponentAnimationConfig, ComponentKind, ContainerConfig};
use crate::ui::layout::ComputedLayout;
use crate::ui::theme::{Theme, parse_color};
use crate::ui::widgets::RenderContext;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::collections::{HashMap, HashSet};

const SPINNER_DOTS: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const SPINNER_LINE: &[&str] = &["-", "\\", "|", "/"];
const SPINNER_BRAILLE: &[&str] = &["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];
const SPINNER_PULSE: &[&str] = &["·", "•", "●", "•"];

#[derive(Debug, Clone)]
pub struct SpinnerState {
    pub elapsed_secs: f32,
    pub frame_idx: usize,
}

#[derive(Debug, Clone)]
pub struct TypewriterState {
    pub elapsed_secs: f32,
    pub progress: f32,
}

#[derive(Debug, Clone)]
pub struct FramesState {
    pub elapsed_secs: f32,
    pub frame_idx: usize,
}

pub struct MatrixComponentState {
    pub effect: MatrixEffect,
    pub width: u16,
    pub height: u16,
}

pub struct ParticlesComponentState {
    pub effect: ParticlesEffect,
    pub width: u16,
    pub height: u16,
}

#[derive(Debug, Clone)]
pub struct AsciiObjectState {
    pub clock: TimelineClock,
    pub phase: f32,
}

#[derive(Debug, Clone)]
pub struct MarqueeState {
    pub offset_cols: f32,
}

pub struct LuaCanvasState {
    pub instance: LuaCanvasInstance,
    pub script_key: String,
    pub width: u16,
    pub height: u16,
}

#[allow(clippy::large_enum_variant)]
pub enum ComponentAnimState {
    Spinner(SpinnerState),
    Typewriter(TypewriterState),
    Frames(FramesState),
    Matrix(MatrixComponentState),
    Particles(ParticlesComponentState),
    AsciiObject(AsciiObjectState),
    Marquee(MarqueeState),
    LuaCanvas(LuaCanvasState),
}

#[derive(Default)]
pub struct ComponentAnimationStore {
    states: HashMap<String, ComponentAnimState>,
    canvas_overlays: HashMap<String, LuaCanvasState>,
}

impl ComponentAnimationStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.states.clear();
        self.canvas_overlays.clear();
    }

    pub fn get(&self, name: &str) -> Option<&ComponentAnimState> {
        self.states.get(name)
    }

    /// Immediately re-renders active Lua component canvases after an interactive input event
    /// (such as scroll, key press, or click) without advancing animation clocks or bypassing
    /// per-component FPS throttling for `update()`.
    pub fn refresh_interactive_canvases(&mut self) {
        crate::lua::effects::begin_scroll_bounds_pass();
        let mut any_lua = false;
        for state in self.states.values_mut() {
            if let ComponentAnimState::LuaCanvas(lua_state) = state {
                lua_state.instance.rerender_immediate();
                any_lua = true;
            }
        }
        if any_lua {
            crate::lua::effects::commit_scroll_bounds();
        }
    }

    /// Re-renders ONLY the specified container's Lua canvas(es) immediately (dirty-only redraw).
    pub fn refresh_container_canvas(&mut self, container_id: &str) {
        let prefix = format!("{container_id}::node::");
        for (key, state) in self.states.iter_mut() {
            if (key == container_id || key.starts_with(&prefix))
                && let ComponentAnimState::LuaCanvas(lua_state) = state
            {
                lua_state.instance.rerender_immediate();
            }
        }
    }

    /// Hit-tests local `(x, y)` coordinates against interactive regions registered by `container_id`.
    pub fn hit_test_container_region(
        &self,
        container_id: &str,
        local_x: i32,
        local_y: i32,
        scroll_offset: usize,
    ) -> Option<crate::lua::canvas::InteractiveRegion> {
        if let Some(ComponentAnimState::LuaCanvas(st)) = self.states.get(container_id)
            && let Some(r) = st.instance.hit_test_region(local_x, local_y, scroll_offset)
        {
            return Some(r);
        }
        let prefix = format!("{container_id}::node::");
        for (key, state) in &self.states {
            if key.starts_with(&prefix)
                && let ComponentAnimState::LuaCanvas(st) = state
                && let Some(r) = st.instance.hit_test_region(local_x, local_y, scroll_offset)
            {
                return Some(r);
            }
        }
        None
    }

    /// Dispatches an interaction event to the single `on_event` handler of `container_id`.
    pub fn dispatch_event_for_container(
        &mut self,
        container_id: &str,
        ev: &crate::lua::effects::LuaInteractionEvent,
        focused: bool,
        capture: crate::ui::interaction::CaptureMode,
    ) -> crate::lua::effects::LuaEventDispatchOutcome {
        if let Some(ComponentAnimState::LuaCanvas(st)) = self.states.get_mut(container_id) {
            let out = st.instance.dispatch_event(ev, focused, capture);
            if out.handled_by_script {
                return out;
            }
        }
        let prefix = format!("{container_id}::node::");
        let mut node_keys: Vec<String> = self
            .states
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        node_keys.sort();
        for key in node_keys {
            if let Some(ComponentAnimState::LuaCanvas(st)) = self.states.get_mut(&key) {
                let out = st.instance.dispatch_event(ev, focused, capture);
                if out.handled_by_script {
                    return out;
                }
            }
        }
        crate::lua::effects::LuaEventDispatchOutcome::default()
    }

    /// Snapshots all container page stacks (names, params, per-frame scroll offsets)
    /// into the reload store before clearing animations on a successful hot-reload.
    pub fn save_page_stack_snapshots(&self) {
        for state in self.states.values() {
            if let ComponentAnimState::LuaCanvas(st) = state
                && let Some(frames) = st.instance.snapshot_page_stack()
            {
                crate::lua::effects::save_page_stack_snapshot(&st.instance.owner_name, frames);
            }
        }
    }

    /// Returns the active page stack depth for `container_id` (`1` if non-paged or at root).
    pub fn container_page_depth(&self, container_id: &str) -> usize {
        if let Some(ComponentAnimState::LuaCanvas(st)) = self.states.get(container_id) {
            return st.instance.page_depth();
        }
        let prefix = format!("{container_id}::node::");
        for (key, state) in &self.states {
            if key.starts_with(&prefix)
                && let ComponentAnimState::LuaCanvas(st) = state
            {
                let d = st.instance.page_depth();
                if d > 1 {
                    return d;
                }
            }
        }
        1
    }

    /// Engine-level pop (e.g. `Esc` when handler did not consume and depth > 1).
    /// Restores previous frame's scroll and immediately invalidates clickable regions.
    pub fn pop_container_page(&mut self, container_id: &str) -> bool {
        if let Some(ComponentAnimState::LuaCanvas(st)) = self.states.get_mut(container_id)
            && st.instance.pop_page()
        {
            return true;
        }
        let prefix = format!("{container_id}::node::");
        let mut node_keys: Vec<String> = self
            .states
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        node_keys.sort();
        for key in node_keys {
            if let Some(ComponentAnimState::LuaCanvas(st)) = self.states.get_mut(&key)
                && st.instance.pop_page()
            {
                return true;
            }
        }
        false
    }

    pub fn canvas_overlay(&self, name: &str) -> Option<&LuaCanvasState> {
        self.canvas_overlays.get(name)
    }

    pub fn update_all(
        &mut self,
        dt_secs: f32,
        layout: &ComputedLayout,
        config: &Config,
        _catalog: &AnimationCatalog,
    ) {
        let mut active_containers: HashSet<String> = HashSet::new();
        let mut active_state_keys: HashSet<String> = HashSet::new();
        for placed in &layout.containers {
            active_containers.insert(placed.name.clone());
            active_state_keys.insert(placed.name.clone());
            for (idx, node) in placed.config.canvas.nodes().iter().enumerate() {
                if node.is_animation() {
                    active_state_keys.insert(Canvas::node_state_key(&placed.name, idx));
                }
            }
        }
        // Runtime state belongs to active instances. Unstarted/hidden containers allocate
        // nothing, and stopping one releases its canvas, node animations, and callback state.
        self.states
            .retain(|name, _| active_state_keys.contains(name));
        self.canvas_overlays
            .retain(|name, _| active_containers.contains(name));

        for placed in &layout.containers {
            let cont = &placed.config;
            let anim_cfg = cont.animation.clone().unwrap_or_default();
            let speed = anim_cfg.speed.clamp(0.05, 10.0);
            let w = placed.inner_rect.width.max(1);
            let h = placed.inner_rect.height.max(1);

            let override_anim = config
                .container_styles
                .get(&cont.name)
                .and_then(|s| s.animation.as_deref())
                .map(str::trim);

            if matches!(override_anim, Some("" | "none" | "off")) {
                self.canvas_overlays.remove(&cont.name);
            } else if let Some(anim_name) = override_anim {
                let fps = anim_cfg
                    .fps
                    .unwrap_or(config.general.animation_fps)
                    .clamp(1, 60);
                let density = anim_cfg.density.unwrap_or(0.65);
                let theme = Theme::from_config(&config.theme);
                upsert_lua_canvas_entry(
                    &mut self.canvas_overlays,
                    cont,
                    anim_name,
                    None,
                    w,
                    h,
                    fps,
                    speed,
                    density,
                    dt_secs,
                    theme,
                );
            }

            if !cont.canvas.is_empty() {
                let local_area = Rect::new(0, 0, w, h);
                let allocations = cont.canvas.compute_allocations(local_area);
                for alloc in allocations {
                    let Some(CanvasNode::Animation(anim_node)) =
                        cont.canvas.nodes().get(alloc.index)
                    else {
                        continue;
                    };
                    let state_key = Canvas::node_state_key(&cont.name, alloc.index);
                    let nw = alloc.rect.width.max(1);
                    let nh = alloc.rect.height.max(1);
                    self.update_animation_node(
                        &state_key, &cont.name, anim_node, nw, nh, dt_secs, config,
                    );
                }
                continue;
            }

            if cont.inline_lua.is_some() || cont.kind == ComponentKind::Canvas {
                let fps = anim_cfg
                    .fps
                    .unwrap_or(config.general.animation_fps)
                    .clamp(1, 60);
                let density = anim_cfg.density.unwrap_or(0.65);
                let theme = Theme::from_config(&config.theme);

                let (script_key, inline_ref) = if let Some(inline) = &cont.inline_lua {
                    (format!("inline:{}", cont.name), Some(inline))
                } else {
                    let sname = cont
                        .content
                        .script
                        .as_deref()
                        .or(cont.content.preset.as_deref())
                        .or(anim_cfg.style.as_deref())
                        .unwrap_or("christmas_tree")
                        .to_string();
                    (sname, None)
                };

                let needs_recreate = match self.states.get(&cont.name) {
                    Some(ComponentAnimState::LuaCanvas(st)) => st.script_key != script_key,
                    _ => true,
                };
                if needs_recreate {
                    let mut instance = if let Some(inline) = inline_ref {
                        LuaCanvasInstance::from_inline_named(
                            &cont.name,
                            &cont.description,
                            inline,
                            w,
                            h,
                            fps,
                            theme,
                        )
                    } else {
                        LuaCanvasInstance::from_script_name_named(
                            &cont.name,
                            &cont.description,
                            &script_key,
                            w,
                            h,
                            fps,
                            speed,
                            density,
                            theme,
                        )
                    };
                    instance.update(dt_secs, speed);
                    self.states.insert(
                        cont.name.clone(),
                        ComponentAnimState::LuaCanvas(LuaCanvasState {
                            instance,
                            script_key,
                            width: w,
                            height: h,
                        }),
                    );
                } else if let Some(ComponentAnimState::LuaCanvas(st)) =
                    self.states.get_mut(&cont.name)
                {
                    st.instance.set_theme(theme);
                    if st.width != w || st.height != h {
                        st.instance.resize(w, h);
                        st.width = w;
                        st.height = h;
                    }
                    st.instance.update(dt_secs, speed);
                }
                continue;
            }

            match cont.kind {
                ComponentKind::Spinner => {
                    let fps = anim_cfg.fps.unwrap_or(10).clamp(1, 60) as f32;
                    let frames = spinner_frames(anim_cfg.style.as_deref());
                    let entry = self.states.entry(cont.name.clone()).or_insert_with(|| {
                        ComponentAnimState::Spinner(SpinnerState {
                            elapsed_secs: 0.0,
                            frame_idx: 0,
                        })
                    });
                    if let ComponentAnimState::Spinner(st) = entry {
                        st.elapsed_secs += dt_secs * speed;
                        let step = 1.0 / fps;
                        while st.elapsed_secs >= step {
                            st.elapsed_secs -= step;
                            st.frame_idx = (st.frame_idx + 1) % frames.len();
                        }
                    }
                }
                ComponentKind::Typewriter => {
                    let entry = self.states.entry(cont.name.clone()).or_insert_with(|| {
                        ComponentAnimState::Typewriter(TypewriterState {
                            elapsed_secs: 0.0,
                            progress: 0.0,
                        })
                    });
                    if let ComponentAnimState::Typewriter(st) = entry {
                        let text_len = cont
                            .content
                            .text
                            .as_deref()
                            .unwrap_or("EgoTop")
                            .chars()
                            .count()
                            .max(1);
                        let duration = (text_len as f32 / (14.0 * speed)).max(0.4);
                        st.elapsed_secs += dt_secs;
                        if anim_cfg.loop_anim {
                            let cycle = duration + 1.0;
                            let t = st.elapsed_secs % cycle;
                            st.progress = (t / duration).clamp(0.0, 1.0);
                        } else {
                            st.progress = (st.elapsed_secs / duration).clamp(0.0, 1.0);
                        }
                    }
                }
                ComponentKind::Frames => {
                    let fps = anim_cfg.fps.unwrap_or(8).clamp(1, 60) as f32;
                    let frame_count = cont.content.frames.len().max(1);
                    let entry = self.states.entry(cont.name.clone()).or_insert_with(|| {
                        ComponentAnimState::Frames(FramesState {
                            elapsed_secs: 0.0,
                            frame_idx: 0,
                        })
                    });
                    if let ComponentAnimState::Frames(st) = entry {
                        st.elapsed_secs += dt_secs * speed;
                        let step = 1.0 / fps;
                        while st.elapsed_secs >= step {
                            st.elapsed_secs -= step;
                            if anim_cfg.loop_anim {
                                st.frame_idx = (st.frame_idx + 1) % frame_count;
                            } else if st.frame_idx + 1 < frame_count {
                                st.frame_idx += 1;
                            }
                        }
                    }
                }
                ComponentKind::Matrix => {
                    let bg_cfg = component_matrix_bg_config(config, &anim_cfg);
                    let entry = self.states.entry(cont.name.clone()).or_insert_with(|| {
                        let mut eff = MatrixEffect::new();
                        eff.resize(w, h, &bg_cfg);
                        ComponentAnimState::Matrix(MatrixComponentState {
                            effect: eff,
                            width: w,
                            height: h,
                        })
                    });
                    if let ComponentAnimState::Matrix(st) = entry {
                        if st.width != w || st.height != h {
                            st.effect.resize(w, h, &bg_cfg);
                            st.width = w;
                            st.height = h;
                        }
                        st.effect.update(dt_secs, &bg_cfg);
                    }
                }
                ComponentKind::Particles => {
                    let bg_cfg = component_particles_bg_config(config, &anim_cfg);
                    let entry = self.states.entry(cont.name.clone()).or_insert_with(|| {
                        let mut eff = ParticlesEffect::new();
                        eff.resize(w, h, &bg_cfg);
                        ComponentAnimState::Particles(ParticlesComponentState {
                            effect: eff,
                            width: w,
                            height: h,
                        })
                    });
                    if let ComponentAnimState::Particles(st) = entry {
                        if st.width != w || st.height != h {
                            st.effect.resize(w, h, &bg_cfg);
                            st.width = w;
                            st.height = h;
                        }
                        st.effect.update(dt_secs, &bg_cfg);
                    }
                }
                ComponentKind::AsciiObject => {
                    let entry = self.states.entry(cont.name.clone()).or_insert_with(|| {
                        ComponentAnimState::AsciiObject(AsciiObjectState {
                            clock: TimelineClock::new(
                                2400,
                                crate::animation::LoopConfig::default(),
                                speed,
                                30,
                            ),
                            phase: 0.0,
                        })
                    });
                    if let ComponentAnimState::AsciiObject(st) = entry {
                        st.clock.advance(dt_secs);
                        st.phase = (st.clock.cycle_elapsed_secs / st.clock.duration_secs.max(0.01))
                            .clamp(0.0, 1.0);
                    }
                }
                ComponentKind::Greeting => {
                    let marquee_speed = cont
                        .animation
                        .as_ref()
                        .map(|a| a.speed)
                        .unwrap_or(config.typography.marquee_speed)
                        .clamp(0.5, 60.0);
                    let entry = self.states.entry(cont.name.clone()).or_insert_with(|| {
                        ComponentAnimState::Marquee(MarqueeState { offset_cols: 0.0 })
                    });
                    if let ComponentAnimState::Marquee(st) = entry {
                        st.offset_cols += dt_secs * marquee_speed;
                    }
                }
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_animation_node(
        &mut self,
        state_key: &str,
        owner_name: &str,
        node: &AnimationNode,
        w: u16,
        h: u16,
        dt_secs: f32,
        config: &Config,
    ) {
        let speed = node.speed.clamp(0.05, 20.0);
        match node.kind {
            AnimationNodeKind::Spinner => {
                let fps = node.fps.unwrap_or(10).clamp(1, 120) as f32;
                let frames = spinner_frames(node.style.as_deref());
                let entry = self.states.entry(state_key.to_string()).or_insert_with(|| {
                    ComponentAnimState::Spinner(SpinnerState {
                        elapsed_secs: 0.0,
                        frame_idx: 0,
                    })
                });
                if !matches!(entry, ComponentAnimState::Spinner(_)) {
                    *entry = ComponentAnimState::Spinner(SpinnerState {
                        elapsed_secs: 0.0,
                        frame_idx: 0,
                    });
                }
                if let ComponentAnimState::Spinner(st) = entry {
                    st.elapsed_secs += dt_secs * speed;
                    let step = 1.0 / fps;
                    while st.elapsed_secs >= step {
                        st.elapsed_secs -= step;
                        st.frame_idx = (st.frame_idx + 1) % frames.len();
                    }
                }
            }
            AnimationNodeKind::Typewriter => {
                let entry = self.states.entry(state_key.to_string()).or_insert_with(|| {
                    ComponentAnimState::Typewriter(TypewriterState {
                        elapsed_secs: 0.0,
                        progress: 0.0,
                    })
                });
                if !matches!(entry, ComponentAnimState::Typewriter(_)) {
                    *entry = ComponentAnimState::Typewriter(TypewriterState {
                        elapsed_secs: 0.0,
                        progress: 0.0,
                    });
                }
                if let ComponentAnimState::Typewriter(st) = entry {
                    let text_len = node
                        .text
                        .as_deref()
                        .unwrap_or("EgoTop")
                        .chars()
                        .count()
                        .max(1);
                    let fps_factor = node.fps.map(|f| (f as f32) / 14.0).unwrap_or(1.0);
                    let duration = (text_len as f32 / (14.0 * speed * fps_factor)).max(0.2);
                    st.elapsed_secs += dt_secs;
                    if node.loop_anim {
                        let cycle = duration + 1.0;
                        let t = st.elapsed_secs % cycle;
                        st.progress = (t / duration).clamp(0.0, 1.0);
                    } else {
                        st.progress = (st.elapsed_secs / duration).clamp(0.0, 1.0);
                    }
                }
            }
            AnimationNodeKind::Frames => {
                let fps = node.fps.unwrap_or(8).clamp(1, 120) as f32;
                let frame_count = if node.frames.is_empty() {
                    4
                } else {
                    node.frames.len()
                };
                let entry = self.states.entry(state_key.to_string()).or_insert_with(|| {
                    ComponentAnimState::Frames(FramesState {
                        elapsed_secs: 0.0,
                        frame_idx: 0,
                    })
                });
                if !matches!(entry, ComponentAnimState::Frames(_)) {
                    *entry = ComponentAnimState::Frames(FramesState {
                        elapsed_secs: 0.0,
                        frame_idx: 0,
                    });
                }
                if let ComponentAnimState::Frames(st) = entry {
                    st.elapsed_secs += dt_secs * speed;
                    let step = 1.0 / fps;
                    while st.elapsed_secs >= step {
                        st.elapsed_secs -= step;
                        if node.loop_anim {
                            st.frame_idx = (st.frame_idx + 1) % frame_count;
                        } else if st.frame_idx + 1 < frame_count {
                            st.frame_idx += 1;
                        }
                    }
                }
            }
            AnimationNodeKind::Matrix => {
                let anim_cfg = ComponentAnimationConfig {
                    fps: node.fps,
                    speed,
                    loop_anim: node.loop_anim,
                    style: node.style.clone(),
                    charset: None,
                    density: node.density,
                };
                let bg_cfg = component_matrix_bg_config(config, &anim_cfg);
                let entry = self.states.entry(state_key.to_string()).or_insert_with(|| {
                    let mut eff = MatrixEffect::new();
                    eff.resize(w, h, &bg_cfg);
                    ComponentAnimState::Matrix(MatrixComponentState {
                        effect: eff,
                        width: w,
                        height: h,
                    })
                });
                if let ComponentAnimState::Matrix(st) = entry {
                    if st.width != w || st.height != h {
                        st.effect.resize(w, h, &bg_cfg);
                        st.width = w;
                        st.height = h;
                    }
                    st.effect.update(dt_secs, &bg_cfg);
                }
            }
            AnimationNodeKind::Particles => {
                let anim_cfg = ComponentAnimationConfig {
                    fps: node.fps,
                    speed,
                    loop_anim: node.loop_anim,
                    style: node.style.clone(),
                    charset: None,
                    density: node.density,
                };
                let bg_cfg = component_particles_bg_config(config, &anim_cfg);
                let entry = self.states.entry(state_key.to_string()).or_insert_with(|| {
                    let mut eff = ParticlesEffect::new();
                    eff.resize(w, h, &bg_cfg);
                    ComponentAnimState::Particles(ParticlesComponentState {
                        effect: eff,
                        width: w,
                        height: h,
                    })
                });
                if let ComponentAnimState::Particles(st) = entry {
                    if st.width != w || st.height != h {
                        st.effect.resize(w, h, &bg_cfg);
                        st.width = w;
                        st.height = h;
                    }
                    st.effect.update(dt_secs, &bg_cfg);
                }
            }
            AnimationNodeKind::AsciiObject => {
                let fps = node.fps.unwrap_or(30).clamp(1, 120);
                let entry = self.states.entry(state_key.to_string()).or_insert_with(|| {
                    ComponentAnimState::AsciiObject(AsciiObjectState {
                        clock: TimelineClock::new(
                            2400,
                            crate::animation::LoopConfig::default(),
                            speed,
                            fps,
                        ),
                        phase: 0.0,
                    })
                });
                if let ComponentAnimState::AsciiObject(st) = entry {
                    st.clock.advance(dt_secs);
                    st.phase = (st.clock.cycle_elapsed_secs / st.clock.duration_secs.max(0.01))
                        .clamp(0.0, 1.0);
                }
            }
            AnimationNodeKind::Script => {
                let fps = node
                    .fps
                    .unwrap_or(config.general.animation_fps)
                    .clamp(1, 60);
                let density = node.density.unwrap_or(0.65);
                let theme = Theme::from_config(&config.theme);
                let script_key = node
                    .script
                    .as_deref()
                    .or(node.style.as_deref())
                    .unwrap_or("delorean")
                    .to_string();
                let needs_recreate = match self.states.get(state_key) {
                    Some(ComponentAnimState::LuaCanvas(st)) => st.script_key != script_key,
                    _ => true,
                };
                if needs_recreate {
                    let mut instance = LuaCanvasInstance::from_script_name_named(
                        owner_name,
                        state_key,
                        &script_key,
                        w,
                        h,
                        fps,
                        speed,
                        density,
                        theme,
                    );
                    instance.update(dt_secs, speed);
                    self.states.insert(
                        state_key.to_string(),
                        ComponentAnimState::LuaCanvas(LuaCanvasState {
                            instance,
                            script_key,
                            width: w,
                            height: h,
                        }),
                    );
                } else if let Some(ComponentAnimState::LuaCanvas(st)) =
                    self.states.get_mut(state_key)
                {
                    st.instance.set_theme(theme);
                    if st.width != w || st.height != h {
                        st.instance.resize(w, h);
                        st.width = w;
                        st.height = h;
                    }
                    st.instance.update(dt_secs, speed);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn upsert_lua_canvas_entry(
    map: &mut HashMap<String, LuaCanvasState>,
    cont: &ContainerConfig,
    script_key: &str,
    inline: Option<&crate::ui::container::InlineLuaScript>,
    w: u16,
    h: u16,
    fps: u32,
    speed: f32,
    density: f32,
    dt_secs: f32,
    theme: Theme,
) {
    let needs_recreate = match map.get(&cont.name) {
        Some(st) => st.script_key != script_key,
        None => true,
    };
    if needs_recreate {
        let mut instance = if let Some(in_lua) = inline {
            LuaCanvasInstance::from_inline_named(
                &cont.name,
                &cont.description,
                in_lua,
                w,
                h,
                fps,
                theme,
            )
        } else {
            LuaCanvasInstance::from_script_name_named(
                &cont.name,
                &cont.description,
                script_key,
                w,
                h,
                fps,
                speed,
                density,
                theme,
            )
        };
        instance.update(dt_secs, speed);
        map.insert(
            cont.name.clone(),
            LuaCanvasState {
                instance,
                script_key: script_key.to_string(),
                width: w,
                height: h,
            },
        );
    } else if let Some(st) = map.get_mut(&cont.name) {
        st.instance.set_theme(theme);
        if st.width != w || st.height != h {
            st.instance.resize(w, h);
            st.width = w;
            st.height = h;
        }
        st.instance.update(dt_secs, speed);
    }
}

pub fn spinner_frames(style: Option<&str>) -> &'static [&'static str] {
    match style.map(|s| s.to_ascii_lowercase()).as_deref() {
        Some("line") | Some("ascii") => SPINNER_LINE,
        Some("dots") => SPINNER_DOTS,
        Some("pulse") => SPINNER_PULSE,
        _ => SPINNER_BRAILLE,
    }
}

pub fn component_matrix_bg_config(
    config: &Config,
    anim: &ComponentAnimationConfig,
) -> BackgroundConfig {
    let mut bg = config.background.clone();
    bg.enabled = true;
    bg.matrix.enabled = true;
    bg.speed = anim.speed.clamp(0.1, 10.0);
    if let Some(d) = anim.density {
        bg.density = d.clamp(0.05, 1.0);
        bg.matrix.density = bg.density;
    }
    if let Some(cs) = anim.charset {
        bg.matrix.charset = cs;
    }
    bg
}

pub fn component_particles_bg_config(
    config: &Config,
    anim: &ComponentAnimationConfig,
) -> BackgroundConfig {
    let mut bg = config.background.clone();
    bg.enabled = true;
    bg.particles.enabled = true;
    bg.speed = anim.speed.clamp(0.1, 10.0);
    if let Some(d) = anim.density {
        bg.density = d.clamp(0.05, 1.0);
        bg.particles.density = bg.density;
    }
    bg
}

/// Renders into an isolated local `Buffer` sized to `target_rect`, then blits strictly
/// within `target_rect` on `dest` so no container can ever draw outside its bounds.
pub fn blit_isolated_canvas<F>(dest: &mut Buffer, target_rect: Rect, draw_fn: F)
where
    F: FnOnce(&mut Buffer, Rect),
{
    let clipped = target_rect.intersection(*dest.area());
    if clipped.width == 0 || clipped.height == 0 {
        return;
    }
    let local_area = Rect::new(0, 0, clipped.width, clipped.height);
    let mut scratch = Buffer::empty(local_area);
    draw_fn(&mut scratch, local_area);

    for dy in 0..clipped.height {
        // Validation rule: on any row inside a container that renders foreground text,
        // strip underlying animated background glyphs (preserving only the background color)
        // so background ASCII characters never bleed into or blur text lines.
        let row_has_text = (0..clipped.width).any(|dx| scratch[(dx, dy)].symbol() != " ");
        for dx in 0..clipped.width {
            let src_cell = &scratch[(dx, dy)];
            if let Some(dst_cell) = dest.cell_mut((clipped.x + dx, clipped.y + dy)) {
                if src_cell.symbol() == " " && src_cell.bg == Color::Reset {
                    if row_has_text {
                        dst_cell.set_symbol(" ");
                    }
                    continue;
                }
                let preserved_bg = if src_cell.bg == Color::Reset {
                    dst_cell.bg
                } else {
                    src_cell.bg
                };
                *dst_cell = src_cell.clone();
                dst_cell.set_bg(preserved_bg);
            }
        }
    }
}

/// Compatibility helper rendering via `Frame::buffer_mut()` strictly within `target_rect`.
pub fn render_clipped<F>(frame: &mut ratatui::Frame, target_rect: Rect, draw_fn: F)
where
    F: FnOnce(&mut Buffer, Rect),
{
    blit_isolated_canvas(frame.buffer_mut(), target_rect, draw_fn);
}

/// Renders animated/procedural/Lua container content into a strictly local `[0..local.width, 0..local.height)` canvas buffer.
pub fn render_animated_to_canvas(
    buf: &mut Buffer,
    local: Rect,
    cont: &ContainerConfig,
    store: &ComponentAnimationStore,
    config: &Config,
    theme: &Theme,
) {
    if local.width == 0 || local.height == 0 {
        return;
    }

    let anim_cfg = cont.animation.clone().unwrap_or_default();
    let fg = cont
        .color
        .as_deref()
        .map(|c| parse_color(c, theme.primary))
        .unwrap_or(theme.primary);
    let bg = cont
        .background
        .as_deref()
        .map(|c| parse_color(c, Color::Reset))
        .unwrap_or(Color::Reset);

    if cont.inline_lua.is_some() || cont.kind == ComponentKind::Canvas {
        fill_bg(buf, local, bg);
        if let Some(ComponentAnimState::LuaCanvas(st)) = store.get(&cont.name) {
            st.instance.render(buf, local, theme);
        }
        return;
    }

    match cont.kind {
        ComponentKind::Spinner => {
            let custom_style = anim_cfg.style.as_deref();
            let glyph_owned: String;
            let glyph = if custom_style == Some("none") {
                ""
            } else if custom_style == Some("activity") {
                let frames = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█", "▇", "▆", "▅", "▄"];
                let idx = match store.get(&cont.name) {
                    Some(ComponentAnimState::Spinner(st)) => st.frame_idx % frames.len(),
                    _ => 0,
                };
                glyph_owned = frames[idx].to_string();
                &glyph_owned
            } else {
                let frames = spinner_frames(custom_style);
                let idx = match store.get(&cont.name) {
                    Some(ComponentAnimState::Spinner(st)) => st.frame_idx % frames.len(),
                    _ => 0,
                };
                frames[idx]
            };
            let label = cont.content.text.as_deref().unwrap_or("");
            let line = if glyph.is_empty() {
                label.to_string()
            } else if label.is_empty() {
                glyph.to_string()
            } else {
                format!("{glyph} {label}")
            };
            let align = cont.align;
            let left_pad = u16::from(
                cont.border.as_ref().is_some_and(|border| border.enabled)
                    && align == crate::config::Align::Left,
            );
            fill_bg(buf, local, bg);
            let line_w = unicode_width::UnicodeWidthStr::width(line.as_str()) as u16;
            let x = match align {
                crate::config::Align::Center => local.width.saturating_sub(line_w) / 2,
                crate::config::Align::Right => local.width.saturating_sub(line_w),
                crate::config::Align::Left => left_pad.min(local.width),
            };
            buf.set_stringn(
                x,
                0,
                &line,
                local.width.saturating_sub(x) as usize,
                Style::default().fg(fg).bg(bg).add_modifier(Modifier::BOLD),
            );
        }
        ComponentKind::Typewriter => {
            let text = cont.content.text.as_deref().unwrap_or("EgoTop");
            let (progress, elapsed_secs) = match store.get(&cont.name) {
                Some(ComponentAnimState::Typewriter(st)) => (st.progress, st.elapsed_secs),
                _ => (1.0, 0.0),
            };
            fill_bg(buf, local, bg);
            let palette = [fg, theme.accent];
            let params = TextRenderParams {
                text,
                effect: TextEffectKind::Typewriter,
                direction: TextDirection::Left,
                center_x: (local.width as f32) * 0.5,
                center_y: (local.height as f32) * 0.5,
                progress,
                elapsed_secs,
                speed: anim_cfg.speed.max(0.1),
                intensity: 1.0,
                opacity: 1.0,
                base_color: fg,
                palette: &palette,
                bg_fallback: bg,
                charset: "",
            };
            let cells = evaluate_text_cells(&params, local);
            for cell in cells {
                if let Some(target) = buf.cell_mut((cell.x, cell.y)) {
                    target.set_char(cell.ch);
                    target.set_fg(cell.fg);
                    target.set_bg(bg);
                }
            }
        }
        ComponentKind::Frames => {
            let fallback_frames = ["[●  ]", "[ ● ]", "[  ●]", "[ ● ]"];
            let (raw_frame, _) = if cont.content.frames.is_empty() {
                let idx = match store.get(&cont.name) {
                    Some(ComponentAnimState::Frames(st)) => st.frame_idx % fallback_frames.len(),
                    _ => 0,
                };
                (fallback_frames[idx], fallback_frames.len())
            } else {
                let idx = match store.get(&cont.name) {
                    Some(ComponentAnimState::Frames(st)) => {
                        st.frame_idx % cont.content.frames.len()
                    }
                    _ => 0,
                };
                (cont.content.frames[idx].as_str(), cont.content.frames.len())
            };
            fill_bg(buf, local, bg);
            for (row, line) in raw_frame.lines().take(local.height as usize).enumerate() {
                buf.set_stringn(
                    0,
                    row as u16,
                    line,
                    local.width as usize,
                    Style::default().fg(fg).bg(bg),
                );
            }
        }
        ComponentKind::Matrix => {
            let bg_cfg = component_matrix_bg_config(config, &anim_cfg);
            fill_bg(buf, local, bg);
            if let Some(ComponentAnimState::Matrix(st)) = store.get(&cont.name) {
                st.effect.render(buf, local, &bg_cfg, theme);
            }
        }
        ComponentKind::Particles => {
            let bg_cfg = component_particles_bg_config(config, &anim_cfg);
            fill_bg(buf, local, bg);
            if let Some(ComponentAnimState::Particles(st)) = store.get(&cont.name) {
                st.effect.render(buf, local, &bg_cfg, theme);
            }
        }
        ComponentKind::AsciiObject => {
            let phase = match store.get(&cont.name) {
                Some(ComponentAnimState::AsciiObject(st)) => st.phase,
                _ => 0.0,
            };
            let (primitive, sides) = match anim_cfg.style.as_deref() {
                Some("circle") => (ShapePrimitive::Circle, 16),
                Some("square") => (ShapePrimitive::Square, 4),
                Some("triangle") => (ShapePrimitive::Triangle, 3),
                _ => (ShapePrimitive::Polygon, 6),
            };
            fill_bg(buf, local, bg);
            let spec = ShapeSpec::from_primitive(primitive, sides, Vec::new());
            let contour = spec.normalized_contour();
            let params = ShapeDrawParams {
                center_x: (local.width as f32) * 0.5,
                center_y: (local.height as f32) * 0.5,
                half_w: (local.width as f32 * 0.35).max(1.0),
                half_h: (local.height as f32 * 0.35).max(1.0),
                rotation_deg: phase * 360.0,
                scale: 0.85 + 0.15 * (phase * std::f32::consts::TAU).sin(),
                stroke: true,
                fill: false,
                closed: spec.closed,
                stroke_color: fg,
                fill_color: fg,
                opacity: 1.0,
                renderer: GeometryRenderer::Braille,
                stroke_char: '✦',
                fill_char: '·',
                truecolor: true,
            };
            rasterize_contour(&contour, &params, local, buf);
        }
        _ => {}
    }
}

/// Renders a single `AnimationNode` strictly within its Canvas-allocated local `Rect`,
/// reusing the existing animation engine state stored under `state_key`.
pub fn render_animation_node_in_allocation(
    buf: &mut Buffer,
    local: Rect,
    node: &AnimationNode,
    state_key: &str,
    store: &ComponentAnimationStore,
    ctx: &RenderContext,
) {
    if local.width == 0 || local.height == 0 {
        return;
    }

    let theme = ctx.theme;
    let config = ctx.config;
    let fg = node
        .color
        .as_deref()
        .map(|c| parse_color(c, theme.primary))
        .unwrap_or(theme.primary);
    let effective_align = node.layout.align.unwrap_or(node.alignment);

    match node.kind {
        AnimationNodeKind::Spinner => {
            let custom_style = node.style.as_deref();
            let glyph_owned: String;
            let glyph = if custom_style == Some("none") {
                ""
            } else if custom_style == Some("activity") {
                let frames = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█", "▇", "▆", "▅", "▄"];
                let idx = match store.get(state_key) {
                    Some(ComponentAnimState::Spinner(st)) => st.frame_idx % frames.len(),
                    _ => 0,
                };
                glyph_owned = frames[idx].to_string();
                &glyph_owned
            } else {
                let frames = spinner_frames(custom_style);
                let idx = match store.get(state_key) {
                    Some(ComponentAnimState::Spinner(st)) => st.frame_idx % frames.len(),
                    _ => 0,
                };
                frames[idx]
            };
            let label = node.text.as_deref().unwrap_or("");
            let line = if glyph.is_empty() {
                label.to_string()
            } else if label.is_empty() {
                glyph.to_string()
            } else {
                format!("{glyph} {label}")
            };
            let line_w = unicode_width::UnicodeWidthStr::width(line.as_str()) as u16;
            let x = match effective_align {
                TextAlignment::Center => local.width.saturating_sub(line_w) / 2,
                TextAlignment::Right => local.width.saturating_sub(line_w),
                TextAlignment::Left | TextAlignment::Justify => 0,
            };
            let y = local.height / 2;
            buf.set_stringn(
                local.x.saturating_add(x),
                local.y.saturating_add(y),
                &line,
                local.width.saturating_sub(x) as usize,
                Style::default().fg(fg).add_modifier(Modifier::BOLD),
            );
        }
        AnimationNodeKind::Typewriter => {
            let text = node.text.as_deref().unwrap_or("EgoTop");
            let (progress, elapsed_secs) = match store.get(state_key) {
                Some(ComponentAnimState::Typewriter(st)) => (st.progress, st.elapsed_secs),
                _ => (1.0, 0.0),
            };
            let palette = [fg, theme.accent];
            let params = TextRenderParams {
                text,
                effect: TextEffectKind::Typewriter,
                direction: TextDirection::Left,
                center_x: (local.width as f32) * 0.5,
                center_y: (local.height as f32) * 0.5,
                progress,
                elapsed_secs,
                speed: node.speed.max(0.1),
                intensity: 1.0,
                opacity: 1.0,
                base_color: fg,
                palette: &palette,
                bg_fallback: Color::Reset,
                charset: "",
            };
            let cells = evaluate_text_cells(&params, local);
            for cell in cells {
                if cell.x >= local.x
                    && cell.x < local.right()
                    && cell.y >= local.y
                    && cell.y < local.bottom()
                    && let Some(target) = buf.cell_mut((cell.x, cell.y))
                {
                    target.set_char(cell.ch);
                    target.set_fg(cell.fg);
                }
            }
        }
        AnimationNodeKind::Frames => {
            let fallback_frames = ["[●  ]", "[ ● ]", "[  ●]", "[ ● ]"];
            let raw_frame = if node.frames.is_empty() {
                let idx = match store.get(state_key) {
                    Some(ComponentAnimState::Frames(st)) => st.frame_idx % fallback_frames.len(),
                    _ => 0,
                };
                fallback_frames[idx]
            } else {
                let idx = match store.get(state_key) {
                    Some(ComponentAnimState::Frames(st)) => st.frame_idx % node.frames.len(),
                    _ => 0,
                };
                node.frames[idx].as_str()
            };
            for (row, line) in raw_frame.lines().take(local.height as usize).enumerate() {
                let line_w = unicode_width::UnicodeWidthStr::width(line) as u16;
                let x = match effective_align {
                    TextAlignment::Center => local.width.saturating_sub(line_w) / 2,
                    TextAlignment::Right => local.width.saturating_sub(line_w),
                    TextAlignment::Left | TextAlignment::Justify => 0,
                };
                buf.set_stringn(
                    local.x.saturating_add(x),
                    local.y.saturating_add(row as u16),
                    line,
                    local.width.saturating_sub(x) as usize,
                    Style::default().fg(fg),
                );
            }
        }
        AnimationNodeKind::Matrix => {
            let anim_cfg = ComponentAnimationConfig {
                fps: node.fps,
                speed: node.speed,
                loop_anim: node.loop_anim,
                style: node.style.clone(),
                charset: None,
                density: node.density,
            };
            let bg_cfg = component_matrix_bg_config(config, &anim_cfg);
            if let Some(ComponentAnimState::Matrix(st)) = store.get(state_key) {
                st.effect.render(buf, local, &bg_cfg, theme);
            }
        }
        AnimationNodeKind::Particles => {
            let anim_cfg = ComponentAnimationConfig {
                fps: node.fps,
                speed: node.speed,
                loop_anim: node.loop_anim,
                style: node.style.clone(),
                charset: None,
                density: node.density,
            };
            let bg_cfg = component_particles_bg_config(config, &anim_cfg);
            if let Some(ComponentAnimState::Particles(st)) = store.get(state_key) {
                st.effect.render(buf, local, &bg_cfg, theme);
            }
        }
        AnimationNodeKind::AsciiObject => {
            let phase = match store.get(state_key) {
                Some(ComponentAnimState::AsciiObject(st)) => st.phase,
                _ => 0.0,
            };
            let (primitive, sides) = match node.style.as_deref() {
                Some("circle") => (ShapePrimitive::Circle, 16),
                Some("square") => (ShapePrimitive::Square, 4),
                Some("triangle") => (ShapePrimitive::Triangle, 3),
                _ => (ShapePrimitive::Polygon, 6),
            };
            let spec = ShapeSpec::from_primitive(primitive, sides, Vec::new());
            let contour = spec.normalized_contour();
            let params = ShapeDrawParams {
                center_x: (local.width as f32) * 0.5,
                center_y: (local.height as f32) * 0.5,
                half_w: (local.width as f32 * 0.35).max(1.0),
                half_h: (local.height as f32 * 0.35).max(1.0),
                rotation_deg: phase * 360.0,
                scale: 0.85 + 0.15 * (phase * std::f32::consts::TAU).sin(),
                stroke: true,
                fill: false,
                closed: spec.closed,
                stroke_color: fg,
                fill_color: fg,
                opacity: 1.0,
                renderer: GeometryRenderer::Braille,
                stroke_char: '✦',
                fill_char: '·',
                truecolor: true,
            };
            rasterize_contour(&contour, &params, local, buf);
        }
        AnimationNodeKind::Script => {
            if let Some(ComponentAnimState::LuaCanvas(st)) = store.get(state_key) {
                st.instance.render(buf, local, theme);
            }
        }
    }
}

fn fill_bg(buf: &mut Buffer, area: Rect, bg: Color) {
    if bg == Color::Reset {
        return;
    }
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_bg(bg);
            }
        }
    }
}
