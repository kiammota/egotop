use egotop::animation::{AnimationCatalog, TransitionPlayer, create_effect};
use egotop::command::CommandLineState;
use egotop::config::{Config, EffectKind, ViewMode};
use egotop::lua::{builtins::DEFAULT_EGOTOP_LUA, load_lua_config_str};
use egotop::system::SystemCollector;
use egotop::terminal::renderer::{CursorStartupState, draw_frame};
use egotop::ui::canvas::{
    AnimationNode, AnimationNodeKind, Canvas, CanvasLayoutConfig, CanvasNode, CanvasNodeKind,
    ColorStyle, LayoutDirection, NodeLayout, TextAlignment, TextNode, compute_canvas_layout,
};
use egotop::ui::components::{ComponentAnimState, ComponentAnimationStore};
use egotop::ui::container::ContainerConfig;
use egotop::ui::customizer::CustomizerState;
use egotop::ui::layout::compute_dashboard_layout;
use egotop::ui::theme::Theme;
use egotop::ui::typography::RevealState;
use egotop::ui::widgets::RenderContext;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

fn make_text_node(content: &str, weight: f32) -> CanvasNode {
    CanvasNode::Text(TextNode {
        content: content.to_string(),
        layout: NodeLayout {
            weight,
            ..NodeLayout::default()
        },
        ..TextNode::default()
    })
}

fn assert_allocations_valid(area: Rect, allocs: &[egotop::ui::canvas::NodeAllocation]) {
    for (i, a) in allocs.iter().enumerate() {
        assert_eq!(a.index, i);
        assert!(a.rect.x >= area.x);
        assert!(a.rect.y >= area.y);
        assert!(a.rect.right() <= area.right());
        assert!(a.rect.bottom() <= area.bottom());
        for b in &allocs[i + 1..] {
            if a.rect.width > 0 && a.rect.height > 0 && b.rect.width > 0 && b.rect.height > 0 {
                let overlap_x = a.rect.x < b.rect.right() && b.rect.x < a.rect.right();
                let overlap_y = a.rect.y < b.rect.bottom() && b.rect.y < a.rect.bottom();
                assert!(
                    !(overlap_x && overlap_y),
                    "allocations {} ({:?}) and {} ({:?}) must not overlap",
                    a.index,
                    a.rect,
                    b.index,
                    b.rect
                );
            }
        }
    }
}

// ============================================================================
// 1. Ownership Tests
// ============================================================================

#[test]
fn container_owns_single_canvas_and_enforces_owner_invariants() {
    let mut container = ContainerConfig {
        name: "panel_a".to_string(),
        ..Default::default()
    };
    container.sync_canvas_owner();
    assert_eq!(container.canvas().owner_id(), "panel_a");

    container
        .canvas_mut()
        .add_node(make_text_node("Hello", 1.0))
        .unwrap();
    container
        .canvas_mut()
        .add_node(CanvasNode::Animation(AnimationNode::new(
            AnimationNodeKind::Spinner,
        )))
        .unwrap();
    assert_eq!(container.canvas().len(), 2);
    assert_eq!(container.canvas().nodes()[0].kind(), CanvasNodeKind::Text);
    assert_eq!(
        container.canvas().nodes()[1].kind(),
        CanvasNodeKind::Animation
    );

    // Unowned Canvas (empty owner_id) rejects nodes and rendering.
    let mut unowned = Canvas::new_for_container("");
    assert!(unowned.add_node(make_text_node("Orphan", 1.0)).is_err());
    assert!(
        unowned
            .set_nodes(vec![make_text_node("Orphan", 1.0)])
            .is_err()
    );

    let cfg = Config::default();
    let theme = Theme::from_config(&cfg.theme);
    let mut collector = SystemCollector::new();
    let snap = collector.collect(40, 10);
    let reveal = RevealState::complete();
    let store = ComponentAnimationStore::new();
    let ctx = RenderContext {
        config: &cfg,
        theme: &theme,
        snapshot: &snap,
        reveal: &reveal,
        view_mode: ViewMode::Dashboard,
        paused: false,
        show_help: false,
        fps: 30.0,
        status_toast: None,
        transparent_bg: false,
        config_error_count: 0,
    };
    let mut buf = Buffer::empty(Rect::new(0, 0, 20, 5));
    assert!(
        unowned
            .render(&mut buf, Rect::new(0, 0, 20, 5), Color::Black, &store, &ctx)
            .is_err()
    );
}

#[test]
fn lua_api_rejects_nested_containers_and_invalid_node_ownership() {
    let nested_children = r#"
egotop.layout({
    containers = {
        egotop.container({
            id = "outer",
            children = { egotop.container({ id = "inner" }) },
        }),
    },
})
"#;
    assert!(load_lua_config_str(nested_children, "nested_children.lua", None).is_err());

    let nested_in_content = r#"
egotop.layout({
    containers = {
        egotop.container({
            id = "outer",
            content = {
                egotop.container({ id = "inner" }),
            },
        }),
    },
})
"#;
    assert!(load_lua_config_str(nested_in_content, "nested_content.lua", None).is_err());

    let raw_string_node = r#"
egotop.layout({
    containers = {
        egotop.container({
            id = "bad_nodes",
            content = { "plain string is not a node" },
        }),
    },
})
"#;
    assert!(load_lua_config_str(raw_string_node, "raw_string.lua", None).is_err());

    let container_prop_on_text = r#"
local t = egotop.text({ content = "Hi", border = { enabled = true } })
"#;
    assert!(load_lua_config_str(container_prop_on_text, "bad_text.lua", None).is_err());
}

// ============================================================================
// 2. Node Construction & Validation Tests
// ============================================================================

#[test]
fn lua_constructs_typed_text_and_animation_nodes_with_validation() {
    let lua_src = r##"
local title = egotop.text({
    content = "Hello, world!",
    alignment = "center",
    foreground = { color = "#FFFFFF", opacity = 1.0 },
    background = { color = "#202020", opacity = 0.8 },
    layout = { weight = 70, min_size = 20 },
})
assert(title:type() == "text")
assert(title.node_type == "text")

local spin = egotop.animation({
    type = "spinner",
    style = "braille",
    fps = 12,
    layout = { weight = 30 },
})
assert(spin:type() == "animation")
assert(spin.node_type == "animation")

egotop.layout({
    containers = {
        egotop.container({
            id = "hero",
            layout = { direction = "horizontal", gap = 1 },
            content = { title, spin },
        }),
    },
})
"##;
    let bundle = load_lua_config_str(lua_src, "nodes.lua", None).unwrap();
    let hero = &bundle.config.ui.containers[0];
    assert_eq!(hero.name, "hero");
    assert_eq!(hero.canvas.owner_id(), "hero");
    assert_eq!(hero.canvas.layout.direction, LayoutDirection::Horizontal);
    assert_eq!(hero.canvas.layout.gap, 1);
    assert_eq!(hero.canvas.len(), 2);
    assert!(hero.canvas.nodes()[0].is_text());
    assert!(hero.canvas.nodes()[1].is_animation());

    // Invalid configurations rejected cleanly.
    assert!(load_lua_config_str(r#"egotop.text("not a table")"#, "err1.lua", None).is_err());
    assert!(
        load_lua_config_str(
            r#"egotop.text({ content = "x", alignment = "diagonal" })"#,
            "err2.lua",
            None
        )
        .is_err()
    );
    assert!(
        load_lua_config_str(
            r##"egotop.text({ content = "x", foreground = { color = "#FFFFFF", opacity = 1.5 } })"##,
            "err3.lua",
            None
        )
        .is_err()
    );
    assert!(
        load_lua_config_str(
            r#"egotop.animation({ type = "unknown_fx" })"#,
            "err4.lua",
            None
        )
        .is_err()
    );
    assert!(
        load_lua_config_str(
            r#"egotop.animation({ type = "spinner", fps = 0 })"#,
            "err5.lua",
            None
        )
        .is_err()
    );
    assert!(
        load_lua_config_str(
            r#"egotop.text({ content = "x", layout = { min_size = 30, max_size = 10 } })"#,
            "err6.lua",
            None
        )
        .is_err()
    );
}

// ============================================================================
// 3. Automatic Tiling Layout Algorithm Tests
// ============================================================================

#[test]
fn canvas_layout_covers_equal_weighted_gaps_constraints_and_edge_cases() {
    let area = Rect::new(0, 0, 100, 20);

    // One node fills 100%.
    let one = compute_canvas_layout(
        area,
        &[make_text_node("A", 1.0)],
        &CanvasLayoutConfig {
            direction: LayoutDirection::Horizontal,
            gap: 2,
        },
    );
    assert_allocations_valid(area, &one);
    assert_eq!(one[0].rect, Rect::new(0, 0, 100, 20));

    // Two equally weighted nodes: 50 / 50.
    let two = compute_canvas_layout(
        area,
        &[make_text_node("A", 1.0), make_text_node("B", 1.0)],
        &CanvasLayoutConfig {
            direction: LayoutDirection::Horizontal,
            gap: 0,
        },
    );
    assert_allocations_valid(area, &two);
    assert_eq!(two[0].rect.width, 50);
    assert_eq!(two[1].rect.width, 50);

    // Three equally weighted nodes in 100 cells: deterministic Hamilton rounding 34 / 33 / 33.
    let three = compute_canvas_layout(
        area,
        &[
            make_text_node("A", 1.0),
            make_text_node("B", 1.0),
            make_text_node("C", 1.0),
        ],
        &CanvasLayoutConfig {
            direction: LayoutDirection::Horizontal,
            gap: 0,
        },
    );
    assert_allocations_valid(area, &three);
    assert_eq!(three[0].rect.width, 34);
    assert_eq!(three[1].rect.width, 33);
    assert_eq!(three[2].rect.width, 33);

    // 70 / 30 weighted distribution in 100 cells -> exact 70 and 30.
    let weighted = compute_canvas_layout(
        area,
        &[make_text_node("A", 70.0), make_text_node("B", 30.0)],
        &CanvasLayoutConfig {
            direction: LayoutDirection::Horizontal,
            gap: 0,
        },
    );
    assert_allocations_valid(area, &weighted);
    assert_eq!(weighted[0].rect, Rect::new(0, 0, 70, 20));
    assert_eq!(weighted[1].rect, Rect::new(70, 0, 30, 20));

    // Vertical distribution with configurable gap.
    let vertical = compute_canvas_layout(
        Rect::new(0, 0, 40, 21),
        &[make_text_node("Top", 1.0), make_text_node("Bottom", 1.0)],
        &CanvasLayoutConfig {
            direction: LayoutDirection::Vertical,
            gap: 1,
        },
    );
    assert_allocations_valid(Rect::new(0, 0, 40, 21), &vertical);
    assert_eq!(vertical[0].rect, Rect::new(0, 0, 40, 10));
    assert_eq!(vertical[1].rect, Rect::new(0, 11, 40, 10));

    // Min/max size constraints.
    let constrained_nodes = vec![
        CanvasNode::Text(TextNode {
            content: "Min".into(),
            layout: NodeLayout {
                weight: 10.0,
                min_size: Some(30),
                max_size: None,
                align: None,
            },
            ..TextNode::default()
        }),
        CanvasNode::Text(TextNode {
            content: "Max".into(),
            layout: NodeLayout {
                weight: 90.0,
                min_size: None,
                max_size: Some(50),
                align: None,
            },
            ..TextNode::default()
        }),
    ];
    let constrained = compute_canvas_layout(
        area,
        &constrained_nodes,
        &CanvasLayoutConfig {
            direction: LayoutDirection::Horizontal,
            gap: 0,
        },
    );
    assert_allocations_valid(area, &constrained);
    assert!(constrained[0].rect.width >= 30);
    assert!(constrained[1].rect.width <= 50);

    // Insufficient space (min_size sum > width): predictable non-overlapping fallback.
    let tight = Rect::new(0, 0, 10, 5);
    let overflow_mins = vec![
        CanvasNode::Text(TextNode {
            content: "A".into(),
            layout: NodeLayout {
                weight: 1.0,
                min_size: Some(20),
                max_size: None,
                align: None,
            },
            ..TextNode::default()
        }),
        CanvasNode::Text(TextNode {
            content: "B".into(),
            layout: NodeLayout {
                weight: 1.0,
                min_size: Some(20),
                max_size: None,
                align: None,
            },
            ..TextNode::default()
        }),
    ];
    let fallback = compute_canvas_layout(
        tight,
        &overflow_mins,
        &CanvasLayoutConfig {
            direction: LayoutDirection::Horizontal,
            gap: 50,
        },
    );
    assert_allocations_valid(tight, &fallback);
    assert_eq!(fallback[0].rect.width + fallback[1].rect.width, 10);

    // Zero-sized region never panics.
    let zero = compute_canvas_layout(
        Rect::new(0, 0, 0, 0),
        &[make_text_node("A", 1.0)],
        &CanvasLayoutConfig::default(),
    );
    assert_eq!(zero[0].rect.width, 0);
    assert_eq!(zero[0].rect.height, 0);

    // Container resize recalculates cached allocations cleanly.
    let mut canvas = Canvas::new_for_container("resizable");
    canvas.set_layout(CanvasLayoutConfig {
        direction: LayoutDirection::Horizontal,
        gap: 0,
    });
    canvas.add_node(make_text_node("Left", 1.0)).unwrap();
    canvas.add_node(make_text_node("Right", 1.0)).unwrap();
    assert_eq!(
        canvas.resolve_layout(Rect::new(0, 0, 40, 10))[0].rect.width,
        20
    );
    assert_eq!(
        canvas.resolve_layout(Rect::new(0, 0, 80, 10))[0].rect.width,
        40
    );
}

// ============================================================================
// 4. TextNode Rendering, Unicode, Opacity & Boundary Tests
// ============================================================================

#[test]
fn text_node_renders_unicode_multiline_alignment_opacity_and_preserves_bg() {
    let cfg = Config::default();
    let theme = Theme::from_config(&cfg.theme);
    let mut collector = SystemCollector::new();
    let snap = collector.collect(60, 12);
    let reveal = RevealState::complete();
    let store = ComponentAnimationStore::new();
    let ctx = RenderContext {
        config: &cfg,
        theme: &theme,
        snapshot: &snap,
        reveal: &reveal,
        view_mode: ViewMode::Dashboard,
        paused: false,
        show_help: false,
        fps: 30.0,
        status_toast: None,
        transparent_bg: false,
        config_error_count: 0,
    };

    let container_bg = Color::Rgb(10, 20, 30);
    let mut canvas = Canvas::new_for_container("text_box");
    canvas.set_layout(CanvasLayoutConfig {
        direction: LayoutDirection::Vertical,
        gap: 0,
    });

    // Node 0: centered Unicode + combining character + explicit semi-transparent background
    canvas
        .add_node(CanvasNode::Text(TextNode {
            content: "Cafe\u{0301} 日本\n\nTrailing\n".to_string(),
            alignment: TextAlignment::Center,
            wrap: false,
            foreground: ColorStyle::new("#FFFFFF", 1.0).unwrap(),
            background: Some(ColorStyle::new("#202020", 0.5).unwrap()),
            layout: NodeLayout {
                weight: 50.0,
                ..NodeLayout::default()
            },
        }))
        .unwrap();

    // Node 1: right-aligned without background (must preserve Container background)
    canvas
        .add_node(CanvasNode::Text(TextNode {
            content: "OK".to_string(),
            alignment: TextAlignment::Right,
            wrap: false,
            foreground: ColorStyle::new("#39FF88", 1.0).unwrap(),
            background: None,
            layout: NodeLayout {
                weight: 50.0,
                ..NodeLayout::default()
            },
        }))
        .unwrap();

    let area = Rect::new(0, 0, 20, 8);
    let mut buf = Buffer::empty(area);
    for y in 0..area.height {
        for x in 0..area.width {
            buf[(x, y)].set_bg(container_bg);
        }
    }

    canvas
        .render(&mut buf, area, container_bg, &store, &ctx)
        .unwrap();

    // Node 0 background is composited (blended between container_bg and #202020 at 0.5).
    assert_ne!(buf[(0, 0)].bg, container_bg);
    // Node 1 (rows 4..8) has no background, so Container background is preserved.
    assert_eq!(buf[(0, 4)].bg, container_bg);
    // Right-aligned "OK" sits at columns 18 and 19 on row 4.
    assert_eq!(buf[(18, 4)].symbol(), "O");
    assert_eq!(buf[(19, 4)].symbol(), "K");

    // Verify combining mark attached to 'e' in the same cell (no cell drift).
    let row0: String = (0..20).map(|x| buf[(x, 0)].symbol().to_string()).collect();
    assert!(row0.contains("e\u{0301}"));
    assert!(row0.contains('日'));
}

// ============================================================================
// 5. AnimationNode Independent Updates & Lifecycle Cleanup Tests
// ============================================================================

#[test]
fn animation_nodes_update_independently_and_cleanup_on_container_removal() {
    let lua_src = r#"
egotop.layout({
    containers = {
        egotop.container({
            id = "anim_panel",
            layout = { direction = "horizontal", gap = 1 },
            content = {
                egotop.animation({
                    type = "spinner",
                    style = "braille",
                    fps = 20,
                    layout = { weight = 50 },
                }),
                egotop.animation({
                    type = "spinner",
                    style = "dots",
                    fps = 2,
                    layout = { weight = 50 },
                }),
            },
        }),
    },
})
"#;
    let bundle = load_lua_config_str(lua_src, "anim_nodes.lua", None).unwrap();
    let cfg = bundle.config;
    let catalog = AnimationCatalog::load();
    let mut store = ComponentAnimationStore::new();
    let layout = compute_dashboard_layout(Rect::new(0, 0, 80, 20), &cfg, ViewMode::Dashboard);

    store.update_all(0.3, &layout, &cfg, &catalog);
    let fast_key = Canvas::node_state_key("anim_panel", 0);
    let slow_key = Canvas::node_state_key("anim_panel", 1);

    let fast_idx = match store.get(&fast_key) {
        Some(ComponentAnimState::Spinner(st)) => st.frame_idx,
        _ => panic!("expected spinner state for node 0"),
    };
    let slow_idx = match store.get(&slow_key) {
        Some(ComponentAnimState::Spinner(st)) => st.frame_idx,
        _ => panic!("expected spinner state for node 1"),
    };
    assert!(
        fast_idx > slow_idx,
        "20 FPS node must advance faster than 2 FPS node"
    );

    // Removing the container cleans up both animation node states cleanly.
    let mut empty_cfg = Config::default();
    empty_cfg.ui.containers.clear();
    let empty_layout =
        compute_dashboard_layout(Rect::new(0, 0, 80, 20), &empty_cfg, ViewMode::Dashboard);
    store.update_all(0.1, &empty_layout, &empty_cfg, &catalog);
    assert!(store.get(&fast_key).is_none());
    assert!(store.get(&slow_key).is_none());
}

// ============================================================================
// 6. Default Lua Config & Full Frame Rendering Regression Test
// ============================================================================

#[test]
fn default_egotop_lua_renders_node_based_canvas_end_to_end() {
    let bundle = load_lua_config_str(DEFAULT_EGOTOP_LUA, "egotop.lua", None).unwrap();
    let cfg = bundle.config;
    let theme = Theme::from_config(&cfg.theme);
    let catalog = AnimationCatalog::load();
    let mut store = ComponentAnimationStore::new();
    let mut collector = SystemCollector::new();
    let snap = collector.collect(120, 36);
    let layout = compute_dashboard_layout(Rect::new(0, 0, 120, 36), &cfg, ViewMode::Dashboard);

    store.update_all(0.1, &layout, &cfg, &catalog);

    let reveal = RevealState::complete();
    let effect = create_effect(EffectKind::None, 120, 36, &cfg.background);
    let transition = TransitionPlayer::new("none", &catalog, 0);
    let mut customizer = CustomizerState::default();
    let cmd_line = CommandLineState::default();
    let startup = CursorStartupState::new(false);
    let themes = vec![];
    let rctx = RenderContext {
        config: &cfg,
        theme: &theme,
        snapshot: &snap,
        reveal: &reveal,
        view_mode: ViewMode::Dashboard,
        paused: false,
        show_help: false,
        fps: 30.0,
        status_toast: None,
        transparent_bg: false,
        config_error_count: 0,
    };

    let mut term = Terminal::new(TestBackend::new(120, 36)).unwrap();
    term.draw(|frame| {
        draw_frame(
            frame,
            &cfg,
            effect.as_ref(),
            &transition,
            &store,
            &mut customizer,
            &cmd_line,
            &startup,
            &themes,
            &catalog,
            &rctx,
        );
    })
    .unwrap();

    let buf = term.backend().buffer();
    let mut rendered_text = String::new();
    for y in 0..36 {
        for x in 0..120 {
            rendered_text.push_str(buf[(x, y)].symbol());
        }
    }
    assert!(rendered_text.contains("Background"));
    assert!(rendered_text.contains("Monitoring system telemetry"));
}
