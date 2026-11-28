use egotop::config::ViewMode;
use egotop::lua::load_lua_config_str;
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
    let source = egotop::lua::serialize_config_to_lua(&cfg);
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
