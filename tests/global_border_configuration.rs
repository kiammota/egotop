//! Global container-border inheritance and isolation tests.

use egotop::config::{BorderStyle, ViewMode};
use egotop::lua::load_lua_config_str;
use egotop::ui::container::ContainerBorderConfig;
use egotop::ui::layout::compute_dashboard_layout;
use ratatui::layout::Rect;

fn load(source: &str) -> egotop::config::Config {
    load_lua_config_str(source, "global-border-test", None)
        .expect("Lua border configuration should load")
        .config
}

fn resolved_border(config: &egotop::config::Config, id: &str) -> ContainerBorderConfig {
    let layout = compute_dashboard_layout(Rect::new(0, 0, 100, 40), config, ViewMode::Dashboard);
    layout
        .find_container(id)
        .unwrap_or_else(|| panic!("container '{id}' should be in the layout"))
        .config
        .border
        .clone()
        .expect("dashboard layout resolves each container border")
}

#[test]
fn global_enabled_border_is_inherited_when_container_omits_override() {
    let config = load(
        r#"
        egotop.config({ border = { enabled = true, style = "rounded" } })
        local registry = egotop.container_registry()
        registry:register("inherited", { text = "Inherited" })
        registry:start({ "inherited" })
        "#,
    );

    assert!(config.ui.containers[0].border.is_none());
    let border = resolved_border(&config, "inherited");
    assert!(border.enabled);
    assert_eq!(border.style, Some(BorderStyle::Rounded));
}

#[test]
fn omitted_global_border_configuration_defaults_to_disabled() {
    let config = load(
        r#"
        local registry = egotop.container_registry()
        registry:register("inherited", { text = "Inherited" })
        registry:start({ "inherited" })
        "#,
    );

    assert!(!config.border.enabled);
    assert!(!resolved_border(&config, "inherited").enabled);
}

#[test]
fn omitted_style_keeps_theme_glyph_fallback_unresolved() {
    let config = load(
        r#"
        egotop.config({ border = { enabled = true } })
        local registry = egotop.container_registry()
        registry:register("themed", {})
        registry:start({ "themed" })
        "#,
    );

    let border = resolved_border(&config, "themed");
    assert!(border.enabled);
    assert_eq!(border.style, None);
}

#[test]
fn global_disabled_border_is_inherited_when_container_omits_override() {
    let config = load(
        r#"
        egotop.config({ border = { enabled = false, style = "rounded" } })
        local registry = egotop.container_registry()
        registry:register("inherited", { text = "Inherited" })
        registry:start({ "inherited" })
        "#,
    );

    let border = resolved_border(&config, "inherited");
    assert!(!border.enabled);
    assert_eq!(border.style, Some(BorderStyle::Rounded));
}

#[test]
fn local_style_replaces_global_style_without_changing_global_config() {
    let config = load(
        r#"
        egotop.config({ border = { enabled = true, style = "rounded" } })
        local registry = egotop.container_registry()
        registry:register("double", { border = { style = "double" } })
        registry:start({ "double" })
        "#,
    );

    assert_eq!(config.border.style, Some(BorderStyle::Rounded));
    let border = resolved_border(&config, "double");
    assert!(border.enabled, "a local border table defaults to enabled");
    assert_eq!(border.style, Some(BorderStyle::Double));
}

#[test]
fn explicit_local_disable_wins_over_enabled_global_border() {
    let config = load(
        r#"
        egotop.config({ border = { enabled = true, style = "rounded" } })
        local registry = egotop.container_registry()
        registry:register("quiet", { border = { enabled = false } })
        registry:start({ "quiet" })
        "#,
    );

    let border = resolved_border(&config, "quiet");
    assert!(!border.enabled);
    assert_eq!(
        border.style, None,
        "a complete local table does not inherit the global style"
    );
}

#[test]
fn multiple_local_overrides_are_independent_and_do_not_mutate_global_border() {
    let config = load(
        r##"
        egotop.config({ border = { enabled = true, style = "rounded", color = "#FFFFFF" } })
        local registry = egotop.container_registry()
        registry:register("double", { border = { style = "double" } })
        registry:register("thick", { border = { style = "thick" } })
        registry:register("quiet", { border = { enabled = false } })
        registry:register("inherited", {})
        registry:start({ "double", "thick", "quiet", "inherited" })
        "##,
    );

    assert_eq!(config.border.style, Some(BorderStyle::Rounded));
    assert_eq!(config.border.color.as_deref(), Some("#FFFFFF"));
    let double = resolved_border(&config, "double");
    assert_eq!(double.style, Some(BorderStyle::Double));
    assert_eq!(
        double.color, None,
        "a local table replaces the global table"
    );
    assert_eq!(
        resolved_border(&config, "thick").style,
        Some(BorderStyle::Thick)
    );
    assert!(!resolved_border(&config, "quiet").enabled);
    let inherited = resolved_border(&config, "inherited");
    assert!(inherited.enabled);
    assert_eq!(inherited.style, Some(BorderStyle::Rounded));
    assert_eq!(inherited.color.as_deref(), Some("#FFFFFF"));
}

#[test]
fn invalid_global_and_local_border_settings_are_rejected() {
    let global = load_lua_config_str(
        r#"egotop.config({ border = { style = "diagonal" } })"#,
        "invalid-global-border",
        None,
    );
    assert!(global.is_err());

    let local = load_lua_config_str(
        r#"
        local registry = egotop.container_registry()
        registry:register("invalid", { border = { style = "diagonal" } })
        "#,
        "invalid-local-border",
        None,
    );
    assert!(local.is_err());

    let invalid_color = load_lua_config_str(
        r#"egotop.config({ border = { color = "not-a-color" } })"#,
        "invalid-global-border-color",
        None,
    );
    assert!(invalid_color.is_err());

    let invalid_local_color = load_lua_config_str(
        r#"
        local registry = egotop.container_registry()
        registry:register("invalid", { border = { color = "not-a-color" } })
        "#,
        "invalid-local-border-color",
        None,
    );
    assert!(invalid_local_color.is_err());

    let invalid_style_override = load_lua_config_str(
        r#"egotop.container_styles({ invalid = { border_style = "diagonal" } })"#,
        "invalid-container-border-style-override",
        None,
    );
    assert!(invalid_style_override.is_err());
}
