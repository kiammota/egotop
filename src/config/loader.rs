use crate::config::paths;
use crate::config::schema::{Config, ConfigError};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub struct ConfigLoadResult {
    pub config: Config,
    pub path: PathBuf,
    pub created_default: bool,
}

pub fn default_config_path() -> PathBuf {
    paths::main_lua_path()
}

pub fn ensure_config_dirs() {
    crate::lua::ensure_lua_config_tree();
}

pub fn load_or_create(custom_path: Option<&Path>) -> Result<ConfigLoadResult, ConfigError> {
    if custom_path.is_none() {
        ensure_config_dirs();
    }
    let path = custom_path
        .map(Path::to_path_buf)
        .unwrap_or_else(default_config_path);

    let mut created_default = false;
    if !path.exists() {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        // Only Lua configuration is supported.
        if path.extension().and_then(|e| e.to_str()) != Some("lua") {
            return Err(ConfigError::Parse {
                path: path.clone(),
                message: "TOML configuration is no longer supported. Use a .lua configuration file (egotop.lua).".to_string(),
            });
        }
        fs::write(&path, crate::lua::builtins::DEFAULT_EGOTOP_LUA).map_err(|source| {
            ConfigError::Io {
                path: path.clone(),
                source,
            }
        })?;
        created_default = true;
    }

    let config = load_from_path(&path)?;
    Ok(ConfigLoadResult {
        config,
        path,
        created_default,
    })
}

pub fn load_from_path(path: &Path) -> Result<Config, ConfigError> {
    if path.extension().and_then(|e| e.to_str()) != Some("lua") {
        return Err(ConfigError::Parse {
            path: path.to_path_buf(),
            message: "TOML configuration is no longer supported. Use a .lua configuration file."
                .to_string(),
        });
    }

    let bundle =
        crate::lua::load_lua_config_from_path(path).map_err(|message| ConfigError::Parse {
            path: path.to_path_buf(),
            message,
        })?;
    bundle.config.validate()?;
    Ok(bundle.config)
}

pub fn save_config_to_path(path: &Path, config: &Config) -> Result<(), ConfigError> {
    if path.extension().and_then(|e| e.to_str()) != Some("lua") {
        return Err(ConfigError::Parse {
            path: path.to_path_buf(),
            message: "TOML configuration is no longer supported. Save as a .lua file.".to_string(),
        });
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let serialized =
        crate::lua::serialize_config_to_lua(config).map_err(|message| ConfigError::Parse {
            path: path.to_path_buf(),
            message,
        })?;
    write_atomic(path, serialized.as_bytes())
}

/// Writes beside the destination and renames only after the complete file is synced.
/// A failed serialization or write therefore leaves the previous configuration intact.
fn write_atomic(path: &Path, contents: &[u8]) -> Result<(), ConfigError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("egotop-config");
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temp_path = parent.join(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        sequence
    ));

    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .map_err(|source| ConfigError::Io {
                path: temp_path.clone(),
                source,
            })?;
        if let Ok(metadata) = fs::metadata(path) {
            file.set_permissions(metadata.permissions())
                .map_err(|source| ConfigError::Io {
                    path: temp_path.clone(),
                    source,
                })?;
        }
        file.write_all(contents).map_err(|source| ConfigError::Io {
            path: temp_path.clone(),
            source,
        })?;
        file.sync_all().map_err(|source| ConfigError::Io {
            path: temp_path.clone(),
            source,
        })?;
        drop(file);
        fs::rename(&temp_path, path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if let Ok(directory) = OpenOptions::new().read(true).open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

pub fn load_layout_names() -> Vec<String> {
    let mut names = Vec::new();
    let dir = paths::layouts_path();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            // Layouts may still use TOML or Lua; collect both for autocomplete.
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if (ext == "toml" || ext == "lua")
                    && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                {
                    names.push(stem.to_string());
                }
            }
        }
    }
    names.sort();
    names
}
