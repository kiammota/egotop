use egotop::config::ViewMode;
use egotop::lua::load_lua_config_str;
use egotop::ui::container::{
    ComponentAnimationConfig, ComponentKind, InlineLuaScript, MosaicDirection, MosaicNode,
};
use egotop::ui::layout::compute_dashboard_layout;
use ratatui::layout::Rect;

const REGISTRY_CONFIG: &str = r#"
local c = egotop.container_registry()
for _, id in ipairs({"system", "processes", "network", "clock"}) do
  if id == "clock" then
    c:register(id, {
      title = id,
      init = function() error("register must not initialize a container") end,
      render = function() end,
    })
  else
    c:register(id, { title = id, content = { kind = "text", text = id } })
  end
end
c:layout({
  gap = 1,
  split = "horizontal",
  default_ratio = 0.5,
  children = {
    "system",
    { direction = "vertical", children = { "processes", "network", "clock" } },
  },
})
c:start({ "system", "processes" })
"#;

fn configured() -> egotop::config::Config {
    load_lua_config_str(REGISTRY_CONFIG, "registry-test", None)
        .expect("declarative Lua registry should load")
        .config
}

#[test]
fn registration_is_inert_and_start_selects_by_id() {
    let cfg = configured();
    assert_eq!(
        cfg.ui.containers.len(),
        4,
        "all registered definitions remain available"
    );
    assert_eq!(
        cfg.ui.active_containers.as_ref().unwrap(),
        &vec!["system".to_string(), "processes".to_string()]
    );

    let layout = compute_dashboard_layout(Rect::new(0, 0, 100, 40), &cfg, ViewMode::Dashboard);
    assert_eq!(
        layout.containers.len(),
        2,
        "only explicitly started containers participate"
    );
    assert!(layout.find_container("system").is_some());
    assert!(layout.find_container("processes").is_some());
    assert!(layout.find_container("network").is_none());
    assert!(layout.find_container("clock").is_none());
}

#[test]
fn register_without_start_keeps_definitions_out_of_the_layout() {
    let cfg = load_lua_config_str(
        r#"
        local c = egotop.container_registry()
        c:register("declared", { title = "Declared", text = "not active" })
        "#,
        "inert-registry-test",
        None,
    )
    .expect("inert registration should load")
    .config;
    assert_eq!(cfg.ui.containers.len(), 1);
    assert_eq!(cfg.ui.active_containers, Some(Vec::new()));
    assert!(
        compute_dashboard_layout(Rect::new(0, 0, 80, 24), &cfg, ViewMode::Dashboard)
            .containers
            .is_empty()
    );
}

#[test]
fn inactive_nested_siblings_are_pruned_and_space_is_reclaimed() {
    let cfg = configured();
    let layout = compute_dashboard_layout(Rect::new(0, 0, 100, 40), &cfg, ViewMode::Dashboard);
    let system = layout.find_container("system").unwrap().outer_rect;
    let processes = layout.find_container("processes").unwrap().outer_rect;
    assert!(system.width > 40);
    assert!(
        processes.width > 40,
        "processes expands into the inactive network/clock branch"
    );
    assert_eq!(system.x, layout.area.x);
    assert_eq!(processes.right(), layout.area.right());
}

#[test]
fn mosaic_geometry_reflows_on_resize_without_manual_coordinates() {
    let cfg = configured();
    for (width, height) in [(80, 24), (160, 50), (42, 18)] {
        let layout =
            compute_dashboard_layout(Rect::new(0, 0, width, height), &cfg, ViewMode::Dashboard);
        assert_eq!(layout.containers.len(), 2);
        for panel in &layout.containers {
            assert!(panel.outer_rect.width > 0 && panel.outer_rect.height > 0);
            assert!(panel.outer_rect.right() <= layout.area.right());
            assert!(panel.outer_rect.bottom() <= layout.area.bottom());
        }
        let left = layout.find_container("system").unwrap().outer_rect;
        let right = layout.find_container("processes").unwrap().outer_rect;
        assert_eq!(left.x, layout.area.x);
        assert_eq!(right.right(), layout.area.right());
    }
}

#[test]
fn nested_mosaic_splits_every_active_registered_container() {
    let mut cfg = configured();
    cfg.ui.active_containers = None;
    let layout = compute_dashboard_layout(Rect::new(0, 0, 120, 40), &cfg, ViewMode::Dashboard);
    assert_eq!(layout.containers.len(), 4);
    let system = layout.find_container("system").unwrap().outer_rect;
    let processes = layout.find_container("processes").unwrap().outer_rect;
    let network = layout.find_container("network").unwrap().outer_rect;
    let clock = layout.find_container("clock").unwrap().outer_rect;
    assert!(system.x < processes.x);
    assert_eq!(processes.x, network.x);
    assert_eq!(network.x, clock.x);
    assert!(processes.y < network.y && network.y < clock.y);
    assert_eq!(processes.width, network.width);
    assert_eq!(network.width, clock.width);
}

#[test]
fn serialized_registry_round_trips_active_set_and_mosaic_tree() {
    let mut cfg = configured();
    cfg.ui.padding = 2;
    let source = egotop::lua::serialize_config_to_lua(&cfg).unwrap();
    let round_trip = load_lua_config_str(&source, "serialized-registry-test", None)
        .expect("serialized registry should reload")
        .config;
    assert_eq!(round_trip.ui.active_containers, cfg.ui.active_containers);
    assert_eq!(round_trip.ui.mosaic, cfg.ui.mosaic);
    assert_eq!(round_trip.ui.padding, cfg.ui.padding);
    assert_eq!(round_trip.ui.containers.len(), cfg.ui.containers.len());
    assert_eq!(
        round_trip
            .ui
            .containers
            .iter()
            .find(|container| container.name == "system")
            .unwrap()
            .content
            .fields,
        cfg.ui
            .containers
            .iter()
            .find(|container| container.name == "system")
            .unwrap()
            .content
            .fields
    );
}

#[test]
fn animation_catalog_keeps_startup_transitions_out_of_user_animation_items() {
    let catalog = egotop::animation::AnimationCatalog::load();
    assert!(catalog.entries.iter().any(|entry| {
        entry.id == "fade"
            && entry.package.definition.mode == egotop::config::AnimationRenderMode::Transition
    }));
    assert!(
        egotop::lua::list_scripts_for_slot(egotop::animation::AnimSlotKind::Intro)
            .iter()
            .any(|name| name == "fade")
    );
    assert!(!catalog.user_entries().any(|entry| entry.id == "fade"));
    assert!(
        !catalog
            .entries
            .iter()
            .any(|entry| entry.id == "greeting_fire")
    );
    assert!(
        catalog
            .user_entries()
            .any(|entry| entry.package.definition.mode
                != egotop::config::AnimationRenderMode::Transition)
    );
}

#[test]
fn deactivating_a_container_releases_its_animation_state() {
    let mut cfg = configured();
    let system = cfg
        .ui
        .containers
        .iter_mut()
        .find(|c| c.name == "system")
        .unwrap();
    system.kind = egotop::ui::container::ComponentKind::Spinner;
    system.category = egotop::ui::container::ComponentCategory::Animated;
    cfg.ui.active_containers = Some(vec!["system".to_string()]);
    let mut store = egotop::ui::ComponentAnimationStore::new();
    let catalog = egotop::animation::AnimationCatalog::load();
    let layout = compute_dashboard_layout(Rect::new(0, 0, 80, 24), &cfg, ViewMode::Dashboard);
    store.update_all(0.1, &layout, &cfg, &catalog);
    assert!(store.get("system").is_some());

    cfg.ui.active_containers = Some(Vec::new());
    let inactive_layout =
        compute_dashboard_layout(Rect::new(0, 0, 80, 24), &cfg, ViewMode::Dashboard);
    store.update_all(0.1, &inactive_layout, &cfg, &catalog);
    assert!(store.get("system").is_none());
}

#[test]
fn complete_runtime_configuration_round_trips_through_write_serializer() {
    let mut cfg = egotop::config::Config::default();
    cfg.general.name = "persisted-runtime-state".into();
    cfg.general.startup_duration_ms = 2468;
    cfg.general.startup_animation = "fade".into();
    cfg.general.view_mode = ViewMode::Compact;
    cfg.startup.cursor.character = "◆".into();
    cfg.startup.cursor.color = "#12ABEF".into();
    cfg.header.show_fps = true;
    cfg.header.format = Some("{name} / {cpu}".into());
    cfg.footer.text = "runtime footer".into();
    cfg.footer.animation = Some("pulse".into());
    cfg.footer.fps = 27;
    cfg.theme.primary = "#123456".into();
    cfg.theme.border_type = egotop::config::BorderStyle::Rounded;
    cfg.theme.borders.horizontal = Some("━".into());
    cfg.typography.ascii_fallback = true;
    cfg.background.speed = 2.75;
    cfg.background.density = 0.42;
    cfg.background.base.kind = egotop::config::schema::BackgroundBaseType::Solid;
    cfg.background.base.color = Some("#101820".into());
    cfg.background.base.opacity = 0.73;
    cfg.background.lua_effects = vec![egotop::lua::LuaEffectSpec {
        name: "matrix".into(),
        fps: 24,
        density: 0.42,
        speed: 1.75,
        color: Some("#00FF99".into()),
        head_color: Some("#FFFFFF".into()),
        charset: Some("01XYZ".into()),
        spacing: Some(2),
        char_glyph: Some("*".into()),
        count: Some(18),
    }];
    cfg.ui.padding = 2;
    cfg.ui.gap = 3;
    cfg.ui.min_container_width = 19;

    let first = egotop::ui::container::ContainerConfig {
        name: "persist_first".into(),
        category: egotop::ui::container::ComponentCategory::Animated,
        kind: ComponentKind::Frames,
        ..Default::default()
    };
    let second = egotop::ui::container::ContainerConfig {
        name: "persist_second".into(),
        ..Default::default()
    };
    cfg.ui.containers = vec![first, second];
    let first_id = "persist_first".to_string();
    let second_id = "persist_second".to_string();
    cfg.ui.active_containers = Some(vec![first_id.clone(), second_id.clone()]);
    cfg.ui.mosaic = Some(MosaicNode::Split {
        direction: MosaicDirection::Horizontal,
        ratio: 0.37,
        first: Box::new(MosaicNode::Leaf {
            id: first_id.clone(),
        }),
        second: Box::new(MosaicNode::Leaf { id: second_id }),
    });

    let container = cfg
        .ui
        .containers
        .iter_mut()
        .find(|item| item.name == first_id)
        .unwrap();
    container.description = "changed while running".into();
    container.kind = ComponentKind::Frames;
    container.order = 9;
    container.min_width = Some(24);
    container.min_height = Some(8);
    container.content.title = Some("runtime title".into());
    container.content.frames = vec!["frame A".into(), "frame B".into()];
    container.content.metric = Some("load".into());
    container.content.separator_char = Some("┃".into());
    let border = container.border.get_or_insert_with(Default::default);
    border.enabled = true;
    border.title = Some("container title".into());
    border.color = Some("#ABCDEF".into());
    container.color = Some("#EECC44".into());
    container.animation = Some(ComponentAnimationConfig {
        fps: Some(24),
        speed: 0.8,
        loop_anim: false,
        style: Some("wave".into()),
        charset: None,
        density: Some(0.35),
    });
    let lua = mlua::Lua::new();
    let bytecode = lua
        .load("return function() end")
        .eval::<mlua::Function>()
        .expect("compile inline Lua callback")
        .dump(false);
    container.inline_lua = Some(InlineLuaScript {
        init_chunk: Some(bytecode.clone()),
        update_chunk: Some(bytecode.clone()),
        render_chunk: Some(bytecode.clone()),
        resize_chunk: Some(bytecode),
        on_event_chunk: None,
        fields: None,
    });
    cfg.container_styles.insert(
        first_id,
        egotop::ui::container::ContainerStyle {
            background: egotop::ui::container::BackgroundFill::Solid("#102030".into()),
            foreground: Some("#EEEEEE".into()),
            border_color: Some("#AA5500".into()),
            border_style: Some(egotop::config::BorderStyle::Double),
            gradient: Some(egotop::ui::container::ContainerGradient {
                direction: egotop::ui::container::GradientDirection::Vertical,
                colors: vec!["#000000".into(), "#334455".into()],
            }),
            opacity: Some(0.68),
            backdrop: None,
            effects: egotop::ui::container::EffectPolicy::Isolated,
            animation: Some("pulse".into()),
        },
    );

    cfg.validate().expect("test runtime config must be valid");
    let path = std::env::temp_dir().join(format!(
        "egotop-write-roundtrip-{}-{}.lua",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    egotop::config::save_config_to_path(&path, &cfg).expect("write config atomically");
    let restored =
        egotop::lua::load_lua_config_from_path(&path).expect("restore serialized config");
    let _ = std::fs::remove_file(&path);

    assert_eq!(
        restored.config, cfg,
        "every configurable field must survive :write"
    );
    assert_eq!(restored.effect_specs, cfg.background.lua_effects);
}

#[test]
fn mosaic_respects_minimum_cell_geometry_and_falls_back_when_space_is_insufficient() {
    let mut cfg = configured();
    cfg.ui.active_containers = None;
    cfg.ui.min_container_width = 20;
    cfg.ui.gap = 2;
    for container in &mut cfg.ui.containers {
        container.min_width = Some(20);
        container.min_height = Some(6);
    }
    cfg.ui.mosaic = Some(MosaicNode::Split {
        direction: MosaicDirection::Horizontal,
        ratio: 0.05,
        first: Box::new(MosaicNode::Leaf {
            id: "system".into(),
        }),
        second: Box::new(MosaicNode::Split {
            direction: MosaicDirection::Vertical,
            ratio: 0.05,
            first: Box::new(MosaicNode::Leaf {
                id: "processes".into(),
            }),
            second: Box::new(MosaicNode::Split {
                direction: MosaicDirection::Vertical,
                ratio: 0.05,
                first: Box::new(MosaicNode::Leaf {
                    id: "network".into(),
                }),
                second: Box::new(MosaicNode::Leaf { id: "clock".into() }),
            }),
        }),
    });
    let large = compute_dashboard_layout(Rect::new(0, 0, 120, 40), &cfg, ViewMode::Dashboard);
    assert_eq!(large.containers.len(), 4);
    for panel in &large.containers {
        assert!(
            panel.outer_rect.width >= 20,
            "{} is too narrow: {:?}",
            panel.name,
            panel.outer_rect
        );
        assert!(
            panel.outer_rect.height >= 6,
            "{} is too short: {:?}",
            panel.name,
            panel.outer_rect
        );
        assert!(panel.outer_rect.right() <= large.area.right());
        assert!(panel.outer_rect.bottom() <= large.area.bottom());
    }

    let small = compute_dashboard_layout(Rect::new(0, 0, 52, 12), &cfg, ViewMode::Dashboard);
    assert!(!small.containers.is_empty());
    assert!(
        small.containers.len() < 4,
        "unusable cells should be omitted instead of squeezed"
    );
    for panel in &small.containers {
        assert!(panel.outer_rect.width >= 20 || small.area.width < 20);
        assert!(panel.outer_rect.height >= 6 || small.area.height < 6);
    }

    let tiny = compute_dashboard_layout(Rect::new(0, 0, 10, 4), &cfg, ViewMode::Dashboard);
    assert!(
        tiny.containers.is_empty(),
        "do not render panels below their configured minimums"
    );
}

#[test]
fn inherited_container_style_preserves_configured_background_transparency() {
    let mut cfg = configured();
    let container = cfg
        .ui
        .containers
        .iter_mut()
        .find(|container| container.name == "system")
        .unwrap();
    container.transparent = true;
    cfg.container_styles.insert(
        "system".into(),
        egotop::ui::container::ContainerStyle {
            background: egotop::ui::container::BackgroundFill::Inherit,
            ..Default::default()
        },
    );

    let layout = compute_dashboard_layout(Rect::new(0, 0, 100, 40), &cfg, ViewMode::Dashboard);
    let mask =
        egotop::ui::layout::ExclusionMask::from_layout_with_styles(&layout, &cfg.container_styles);
    let system = layout.find_container("system").unwrap().outer_rect;
    assert!(!mask.contains(system.x, system.y));
}

#[test]
fn disabling_borders_does_not_change_mosaic_outer_geometry() {
    let mut bordered = configured();
    bordered.ui.active_containers = Some(vec!["system".into(), "processes".into()]);
    bordered.ui.mosaic = Some(MosaicNode::Split {
        direction: MosaicDirection::Horizontal,
        ratio: 0.5,
        first: Box::new(MosaicNode::Leaf {
            id: "system".into(),
        }),
        second: Box::new(MosaicNode::Leaf {
            id: "processes".into(),
        }),
    });
    for container in &mut bordered.ui.containers {
        container.kind = ComponentKind::Activity;
        let border = container.border.get_or_insert_with(Default::default);
        border.enabled = true;
        border.title = Some(container.name.clone());
    }
    let mut borderless = bordered.clone();
    for container in &mut borderless.ui.containers {
        let border = container.border.get_or_insert_with(Default::default);
        border.enabled = false;
        border.style = Some(egotop::config::BorderStyle::None);
    }

    let a = compute_dashboard_layout(Rect::new(0, 0, 100, 32), &bordered, ViewMode::Dashboard);
    let b = compute_dashboard_layout(Rect::new(0, 0, 100, 32), &borderless, ViewMode::Dashboard);
    assert_eq!(a.containers.len(), b.containers.len());
    for panel in &a.containers {
        assert_eq!(
            panel.outer_rect,
            b.find_container(&panel.name).unwrap().outer_rect
        );
    }
}
