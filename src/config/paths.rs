use std::path::PathBuf;

pub fn root_path() -> PathBuf {
    dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .map(|d| d.join("egotop"))
        .unwrap_or_else(|| PathBuf::from(".egotop"))
}

/// Legacy name retained for call sites; points to the Lua primary config.
pub fn main_config_path() -> PathBuf {
    main_lua_path()
}

pub fn main_lua_path() -> PathBuf {
    root_path().join("egotop.lua")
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
