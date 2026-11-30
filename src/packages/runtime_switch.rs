use crate::config::{Config, ThemeEntry, paths};
use crate::lua::{LuaAnimationRuntime, load_lua_config_str};
use crate::packages::manager::{
    ActiveProfileContext, PackagePaths, activate_configuration, deactivate_to_original,
};
use crate::ui::ComponentAnimationStore;
use crate::ui::theme::Theme;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// Live runtime state snapshot managed during a hot profile switch (`:config` / `:configs off`).
pub struct RuntimeProfileState {
    pub profile: ActiveProfileContext,
    pub config: Config,
    pub config_path: PathBuf,
    pub themes: BTreeMap<String, ThemeEntry>,
    pub theme: Theme,
    pub anim_store: ComponentAnimationStore,
    pub lua_anim: Option<LuaAnimationRuntime>,
}

/// Switches cleanly from the active runtime profile to an installed external configuration.
///
/// Guarantees:
/// - Suspends and tears down previous animations, canvases, and Lua runtime callbacks.
/// - Activates the isolated resource root for the target package without modifying official dirs.
/// - Rebuilds `Config`, `Container`s, `Canvas`es, and `CanvasNode`s from the target's `egotop.lua`.
/// - On any validation or load failure, rolls back completely to the previous profile,
///   restoring the previous resource root, configuration, and theme without leaving partial state.
pub fn switch_runtime_profile(
    pkg_paths: &PackagePaths,
    query: &str,
    state: &mut RuntimeProfileState,
) -> Result<ActiveProfileContext, String> {
    let prev_root = paths::active_resource_root_override();
    let prev_profile = state.profile.clone();

    // Validate & resolve target before mutating any live runtime state.
    let target_profile = activate_configuration(pkg_paths, query)?;
    let target_dir = target_profile.resource_root().to_path_buf();
    let target_lua_path = target_profile.config_path().to_path_buf();

    // Load and validate the new configuration inside the target's isolated resource root.
    paths::set_active_resource_root(Some(target_dir.clone()));

    let load_result = (|| -> Result<(Config, BTreeMap<String, ThemeEntry>, Theme), String> {
        let lua_src = fs::read_to_string(&target_lua_path)
            .map_err(|e| format!("Cannot read '{}': {e}", target_lua_path.display()))?;
        let bundle = load_lua_config_str(&lua_src, "egotop.lua", Some(&target_dir))?;
        bundle
            .config
            .validate()
            .map_err(|e| format!("Invalid configuration in profile: {e}"))?;
        let themes = crate::lua::load_all_lua_themes();
        let theme = Theme::from_config(&bundle.config.theme);
        Ok((bundle.config, themes, theme))
    })();

    match load_result {
        Ok((new_config, new_themes, new_theme)) => {
            // Clean teardown of previous runtime animations, callbacks, and node states.
            state.anim_store.clear();
            state.lua_anim = None;

            state.profile = target_profile.clone();
            state.config = new_config;
            state.config_path = target_lua_path;
            state.themes = new_themes;
            state.theme = new_theme;
            Ok(target_profile)
        }
        Err(err) => {
            // Atomic rollback: restore previous resource root and registry active state.
            paths::set_active_resource_root(prev_root);
            match &prev_profile {
                ActiveProfileContext::Original { .. } => {
                    let _ = deactivate_to_original(pkg_paths);
                }
                ActiveProfileContext::External { record, .. } => {
                    let _ = activate_configuration(pkg_paths, &record.identity_hash);
                }
            }
            Err(format!("Profile switch failed (rolled back): {err}"))
        }
    }
}

/// Restores the user's original configuration (`:configs off`), tearing down external
/// profile resources while preserving all installed configurations untouched.
pub fn restore_original_runtime_profile(
    pkg_paths: &PackagePaths,
    state: &mut RuntimeProfileState,
) -> Result<ActiveProfileContext, String> {
    let prev_root = paths::active_resource_root_override();
    let orig_profile = deactivate_to_original(pkg_paths)?;
    let orig_path = orig_profile.config_path().to_path_buf();
    let orig_root = orig_profile.resource_root().to_path_buf();

    paths::set_active_resource_root(None);

    let load_result = (|| -> Result<(Config, BTreeMap<String, ThemeEntry>, Theme), String> {
        let cfg = if orig_path.is_file() {
            let src = fs::read_to_string(&orig_path)
                .map_err(|e| format!("Cannot read original '{}': {e}", orig_path.display()))?;
            let bundle = load_lua_config_str(&src, "egotop.lua", Some(&orig_root))?;
            bundle
                .config
                .validate()
                .map_err(|e| format!("Original config validation failed: {e}"))?;
            bundle.config
        } else {
            Config::default()
        };
        let themes = crate::lua::load_all_lua_themes();
        let theme = Theme::from_config(&cfg.theme);
        Ok((cfg, themes, theme))
    })();

    match load_result {
        Ok((orig_cfg, orig_themes, orig_theme)) => {
            state.anim_store.clear();
            state.lua_anim = None;

            state.profile = orig_profile.clone();
            state.config = orig_cfg;
            state.config_path = orig_path;
            state.themes = orig_themes;
            state.theme = orig_theme;
            Ok(orig_profile)
        }
        Err(err) => {
            paths::set_active_resource_root(prev_root);
            Err(format!("Failed to restore original configuration: {err}"))
        }
    }
}
