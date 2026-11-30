use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

static ACTIVE_RESOURCE_ROOT: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn active_root_lock() -> &'static RwLock<Option<PathBuf>> {
    ACTIVE_RESOURCE_ROOT.get_or_init(|| RwLock::new(None))
}

/// Returns the user's original Egotop configuration directory (`~/.config/egotop`).
/// This path never changes when an external configuration profile is activated.
pub fn original_root_path() -> PathBuf {
    dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .map(|d| d.join("egotop"))
        .unwrap_or_else(|| PathBuf::from(".egotop"))
}

/// Sets or clears the isolated resource root for an active external configuration profile.
/// Pass `None` to restore the original user resource paths.
pub fn set_active_resource_root(root: Option<PathBuf>) {
    if let Ok(mut guard) = active_root_lock().write() {
        *guard = root;
    }
}

/// Returns the currently active isolated resource root override, if an external config is active.
pub fn active_resource_root_override() -> Option<PathBuf> {
    active_root_lock().read().ok().and_then(|g| g.clone())
}

/// Returns the active resource root: the isolated external config directory when active,
/// or the user's original `~/.config/egotop` directory otherwise.
pub fn root_path() -> PathBuf {
    active_resource_root_override().unwrap_or_else(original_root_path)
}

/// Directory storing installed external configurations (`~/.config/egotop/configs`).
pub fn installed_configs_path() -> PathBuf {
    original_root_path().join("configs")
}

/// Directory storing locally published ZIP archives (`~/.config/egotop-publishes`).
pub fn publishes_path() -> PathBuf {
    dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .map(|d| d.join("egotop-publishes"))
        .unwrap_or_else(|| PathBuf::from(".egotop-publishes"))
}

/// Global user publisher metadata manifest (`~/.config/egotop/manifest.toml`).
pub fn user_manifest_path() -> PathBuf {
    original_root_path().join("manifest.toml")
}

/// Installed configuration registry (`~/.config/egotop/registry.toml`).
pub fn registry_path() -> PathBuf {
    original_root_path().join("registry.toml")
}

/// Legacy name retained for call sites; points to the active Lua primary config.
pub fn main_config_path() -> PathBuf {
    main_lua_path()
}

pub fn main_lua_path() -> PathBuf {
    root_path().join("egotop.lua")
}

pub fn original_main_lua_path() -> PathBuf {
    original_root_path().join("egotop.lua")
}

pub fn themes_path() -> PathBuf {
    root_path().join("themes")
}

pub fn animations_path() -> PathBuf {
    root_path().join("animations")
}

pub fn fonts_path() -> PathBuf {
    root_path().join("fonts")
}

pub fn effects_path() -> PathBuf {
    root_path().join("effects")
}

pub fn layouts_path() -> PathBuf {
    root_path().join("layouts")
}
