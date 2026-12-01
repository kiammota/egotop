//! Full Lua environment reload lifecycle tests.

use egotop::animation::{AnimationCatalog, BackgroundPipeline, TransitionPlayer};
use egotop::config::Config;
use egotop::runtime::{
    ConfigurationRuntime, ManagedAppTarget, RuntimePaths, RuntimeResourceManager,
};
use egotop::ui::theme::Theme;
use ratatui::layout::Rect;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn unique_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("egotop-reload-{label}-{nanos}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("themes")).unwrap();
    fs::create_dir_all(root.join("animations")).unwrap();
    fs::create_dir_all(root.join("layouts")).unwrap();
    fs::create_dir_all(root.join("fonts")).unwrap();
    root
}

fn write(path: &std::path::Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, body).unwrap();
}

fn start_runtime(root: PathBuf) -> ConfigurationRuntime {
    let paths = RuntimePaths::from_root_dir(root);
    ConfigurationRuntime::start(paths, Config::default(), false)
}

#[test]
fn full_reload_applies_new_main_config() {
    let root = unique_root("main-cfg");
    let cfg_path = root.join("egotop.lua");
    write(
        &cfg_path,
        r##"
egotop.config({ name = "alpha", refresh_rate_ms = 1000 })
egotop.theme({ name = "matrix", primary = "#11AA22" })
"##,
    );

    let mut runtime = start_runtime(root.clone());
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    assert!(commit.full_reload);
    assert!(commit.config_updated);
    assert_eq!(runtime.state().config.general.name, "alpha");

    write(
        &cfg_path,
        r##"
egotop.config({ name = "beta", refresh_rate_ms = 1500 })
egotop.theme({ name = "matrix", primary = "#FF00AA" })
"##,
    );
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    assert_eq!(runtime.state().config.general.name, "beta");
    assert_eq!(runtime.state().config.general.refresh_rate_ms, 1500);
    assert_eq!(
        runtime.state().config.theme.primary.to_ascii_lowercase(),
        "#ff00aa"
    );
}

#[test]
fn failed_reload_preserves_last_known_good() {
    let root = unique_root("lkg");
    let cfg_path = root.join("egotop.lua");
    write(
        &cfg_path,
        r##"
egotop.config({ name = "good-config", refresh_rate_ms = 1000 })
egotop.theme({ name = "bamboo", primary = "#39FF88" })
"##,
    );
    let mut runtime = start_runtime(root.clone());
    let ok = runtime.reload_all();
    assert!(!ok.had_errors);
    let gen_before = runtime.state().generation;
    let name_before = runtime.state().config.general.name.clone();

    write(&cfg_path, "egotop.config({ name = ");
    let bad = runtime.reload_all();
    assert!(bad.had_errors);
    assert_eq!(runtime.state().generation, gen_before);
    assert_eq!(runtime.state().config.general.name, name_before);

    write(
        &cfg_path,
        r##"
egotop.config({ name = "recovered", refresh_rate_ms = 1000 })
egotop.theme({ name = "bamboo" })
"##,
    );
    let recovered = runtime.reload_all();
    assert!(!recovered.had_errors, "summary={}", recovered.summary);
    assert!(runtime.state().generation > gen_before);
    assert_eq!(runtime.state().config.general.name, "recovered");
}

#[test]
fn lua_theme_module_changes_are_picked_up_on_reload() {
    let root = unique_root("theme-lua");
    let theme_path = root.join("themes/custom.lua");
    write(
        &theme_path,
        r##"
local theme = {}
function theme.setup()
  return {
    name = "custom",
    background = "#111111",
    primary = "#AAAAAA",
    border = "#222222",
    text = "#FFFFFF",
  }
end
return theme
"##,
    );
    write(
        &root.join("egotop.lua"),
        r#"
egotop.config({ name = "theme-test" })
egotop.theme({ name = "custom" })
"#,
    );

    let mut runtime = start_runtime(root.clone());
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    let entry = runtime
        .state()
        .themes
        .get("custom")
        .expect("custom theme must be registered");
    assert!(
        entry
            .source_path
            .as_ref()
            .is_some_and(|p| p.ends_with("custom.lua"))
    );

    write(
        &theme_path,
        r##"
local theme = {}
function theme.setup()
  return {
    name = "custom",
    background = "#000000",
    primary = "#FF00FF",
    border = "#00FF00",
    text = "#FFFFFF",
  }
end
return theme
"##,
    );
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    assert!(
        commit.themes_updated || commit.full_reload,
        "theme catalog must be marked updated"
    );
    let entry = runtime.state().themes.get("custom").unwrap();
    assert!(entry.source_path.is_some());
    assert_eq!(entry.name.to_ascii_lowercase(), "custom");
}

#[test]
fn removed_theme_file_does_not_survive_full_reload() {
    let root = unique_root("theme-remove");
    let theme_path = root.join("themes/ephemeral.lua");
    write(
        &theme_path,
        r##"
return {
  name = "ephemeral",
  primary = "#123456",
  background = "#000000",
  text = "#FFFFFF",
  border = "#333333",
}
"##,
    );
    write(
        &root.join("egotop.lua"),
        r#"egotop.config({ name = "rm-test" })"#,
    );

    let mut runtime = start_runtime(root.clone());
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    assert!(
        runtime.state().themes.contains_key("ephemeral"),
        "theme should be present after first reload"
    );

    fs::remove_file(&theme_path).unwrap();
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    assert!(
        !runtime.state().themes.contains_key("ephemeral"),
        "deleted theme must not remain after full reload"
    );
}

#[test]
fn container_definitions_replace_on_config_reload() {
    let root = unique_root("containers");
    write(
        &root.join("egotop.lua"),
        r#"
egotop.config({ name = "c1" })
egotop.layout({
  containers = {
    { id = "left", title = "Left", text = "A" },
    { id = "right", title = "Right", text = "B" },
  }
})
"#,
    );
    let mut runtime = start_runtime(root.clone());
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    let names: Vec<_> = runtime
        .state()
        .config
        .ui
        .containers
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert!(names.iter().any(|n| n == "left"));
    assert!(names.iter().any(|n| n == "right"));

    write(
        &root.join("egotop.lua"),
        r#"
egotop.config({ name = "c2" })
egotop.layout({
  containers = {
    { id = "only", title = "Only", text = "Z" },
  }
})
"#,
    );
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    let names: Vec<_> = runtime
        .state()
        .config
        .ui
        .containers
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(names, vec!["only".to_string()]);
}

#[test]
fn repeated_full_reloads_are_idempotent_and_monotonic() {
    let root = unique_root("repeat");
    write(
        &root.join("egotop.lua"),
        r#"
egotop.config({ name = "stable", refresh_rate_ms = 1000 })
egotop.theme({ name = "matrix" })
"#,
    );
    let mut runtime = start_runtime(root.clone());
    let mut last_gen = 0;
    for i in 0..5 {
        let commit = runtime.reload_all();
        assert!(!commit.had_errors, "iter {i}: {}", commit.summary);
        assert!(commit.full_reload);
        assert!(runtime.state().generation > last_gen);
        last_gen = runtime.state().generation;
        assert_eq!(runtime.state().config.general.name, "stable");
    }
}

#[test]
fn apply_commit_refuses_error_commits() {
    let root = unique_root("apply-refuse");
    write(
        &root.join("egotop.lua"),
        r#"egotop.config({ name = "ok" })"#,
    );
    let mut runtime = start_runtime(root.clone());
    let _ = runtime.reload_all();

    write(&root.join("egotop.lua"), "this is {{{ not lua");
    let bad = runtime.reload_all();
    assert!(bad.had_errors);

    let mut cfg = runtime.state().config.clone();
    let name_before = cfg.general.name.clone();
    let mut theme = Theme::from_config(&cfg.theme);
    let mut themes_map = runtime.state().themes.clone();
    let mut theme_list: Vec<_> = themes_map.values().cloned().collect();
    let mut anims = AnimationCatalog::load();
    let mut layout_names = Vec::new();
    let mut layouts_map = BTreeMap::new();
    let mut bg = BackgroundPipeline::from_config(&cfg.background, 80, 24);
    let mut transition = TransitionPlayer::new("none", &anims, 0);

    {
        let mut target = ManagedAppTarget {
            config: &mut cfg,
            theme: &mut theme,
            themes_map: &mut themes_map,
            theme_list: &mut theme_list,
            animations: &mut anims,
            layout_names: &mut layout_names,
            layouts_map: &mut layouts_map,
            background: &mut bg,
            transition: &mut transition,
            viewport: Rect::new(0, 0, 80, 24),
        };
        RuntimeResourceManager::apply_commit(&bad, runtime.state(), &mut target);
    }
    assert_eq!(cfg.general.name, name_before);
}

#[test]
fn full_reload_marks_all_resource_flags() {
    let root = unique_root("flags");
    write(
        &root.join("egotop.lua"),
        r#"egotop.config({ name = "flags" })"#,
    );
    let mut runtime = start_runtime(root);
    let commit = runtime.reload_all();
    assert!(!commit.had_errors, "summary={}", commit.summary);
    assert!(commit.full_reload);
    assert!(commit.themes_updated);
    assert!(commit.animations_updated);
    assert!(commit.layouts_updated);
    assert!(commit.fonts_updated);
}

#[test]
fn full_reload_replaces_global_border_and_discards_removed_container_overrides() {
    use egotop::config::{BorderStyle, ViewMode};
    use egotop::ui::layout::compute_dashboard_layout;

    let root = unique_root("border-reload");
    let cfg_path = root.join("egotop.lua");
    write(
        &cfg_path,
        r#"
        egotop.config({ border = { enabled = true, style = "rounded" } })
        local registry = egotop.container_registry()
        registry:register("inherited", { text = "Inherited" })
        registry:register("overridden", { border = { style = "double" } })
        registry:register("disabled", { border = { enabled = false } })
        registry:start({ "inherited", "overridden", "disabled" })
        "#,
    );

    let mut runtime = start_runtime(root.clone());
    let first = runtime.reload_all();
    assert!(!first.had_errors, "summary={}", first.summary);
    let first_config = &runtime.state().config;
    assert!(first_config.border.enabled);
    assert_eq!(first_config.border.style, Some(BorderStyle::Rounded));
    assert!(
        first_config
            .ui
            .containers
            .iter()
            .find(|c| c.name == "inherited")
            .unwrap()
            .border
            .is_none()
    );
    assert_eq!(
        first_config
            .ui
            .containers
            .iter()
            .find(|c| c.name == "overridden")
            .unwrap()
            .border
            .as_ref()
            .unwrap()
            .style,
        Some(BorderStyle::Double)
    );

    write(
        &cfg_path,
        r#"
        egotop.config({ border = { enabled = true, style = "thick" } })
        local registry = egotop.container_registry()
        registry:register("inherited", { text = "Inherited" })
        registry:register("overridden", { border = { style = "ascii" } })
        registry:register("disabled", { text = "Override removed" })
        registry:start({ "inherited", "overridden", "disabled" })
        "#,
    );

    let second = runtime.reload_all();
    assert!(!second.had_errors, "summary={}", second.summary);
    let second_config = &runtime.state().config;
    assert!(second_config.border.enabled);
    assert_eq!(second_config.border.style, Some(BorderStyle::Thick));
    assert!(
        second_config
            .ui
            .containers
            .iter()
            .all(|c| { (c.name != "inherited" && c.name != "disabled") || c.border.is_none() })
    );
    assert_eq!(
        second_config
            .ui
            .containers
            .iter()
            .find(|c| c.name == "overridden")
            .unwrap()
            .border
            .as_ref()
            .unwrap()
            .style,
        Some(BorderStyle::Ascii)
    );

    let layout = compute_dashboard_layout(
        ratatui::layout::Rect::new(0, 0, 100, 40),
        second_config,
        ViewMode::Dashboard,
    );
    let inherited = layout
        .find_container("inherited")
        .unwrap()
        .config
        .border
        .as_ref()
        .unwrap();
    let disabled = layout
        .find_container("disabled")
        .unwrap()
        .config
        .border
        .as_ref()
        .unwrap();
    let overridden = layout
        .find_container("overridden")
        .unwrap()
        .config
        .border
        .as_ref()
        .unwrap();
    assert!(
        inherited.enabled,
        "inherited container must use the new global enablement"
    );
    assert!(
        disabled.enabled,
        "removing an explicit disable must restore global inheritance"
    );
    assert_eq!(inherited.style, Some(BorderStyle::Thick));
    assert!(
        overridden.enabled,
        "new local override must take precedence"
    );
    assert_eq!(overridden.style, Some(BorderStyle::Ascii));
}
