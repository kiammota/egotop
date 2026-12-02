use crate::packages::{
    ActiveProfileContext, PackagePaths, ProfileResolution, resolve_active_profile,
    resolve_installed_config, short_identity,
};
use std::path::{Path, PathBuf};

/// Purely lexical target classification (zero filesystem queries, zero fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Path,
    Name,
}

/// Classifies a `-c, --config` target strictly from its text:
/// - contains `'/'` or ends with `".lua"` -> filesystem path
/// - otherwise -> installed configuration name
pub fn classify_config_target(target: &str) -> TargetKind {
    if target.contains('/') || target.ends_with(".lua") {
        TargetKind::Path
    } else {
        TargetKind::Name
    }
}

/// Classifies an `-i, --install` target strictly from its text:
/// - contains `'/'` or ends with `".zip"` -> filesystem path (`.zip` archive or package directory)
/// - otherwise -> published package name in `~/.config/egotop-publishes/`
pub fn classify_install_target(target: &str) -> TargetKind {
    if target.contains('/') || target.ends_with(".zip") {
        TargetKind::Path
    } else {
        TargetKind::Name
    }
}

pub fn config_not_found_message(name: &str) -> String {
    format!("configuração '{name}' não encontrada (veja: egotop -l)")
}

/// Resolves `-c, --config` (or the active profile when omitted) without fallback between names and paths.
pub fn resolve_config_source(
    pkg_paths: &PackagePaths,
    config_arg: Option<&str>,
) -> Result<ActiveProfileContext, String> {
    let Some(raw) = config_arg else {
        return Ok(resolve_active_profile(pkg_paths));
    };

    match classify_config_target(raw) {
        TargetKind::Path => {
            let config_path = PathBuf::from(raw);
            let resource_root = config_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| pkg_paths.root_dir.clone());
            Ok(ActiveProfileContext::Original {
                config_path,
                resource_root,
            })
        }
        TargetKind::Name => match resolve_installed_config(pkg_paths, raw)? {
            ProfileResolution::Found(rec) => {
                let package_dir = pkg_paths.configs_dir.join(&rec.dir_name);
                Ok(ActiveProfileContext::External {
                    config_path: package_dir.join("egotop.lua"),
                    package_dir,
                    record: rec,
                })
            }
            ProfileResolution::NotFound(_) => Err(config_not_found_message(raw)),
            ProfileResolution::Ambiguous(candidates) => {
                let list = candidates
                    .iter()
                    .map(|c| {
                        format!(
                            "{}@{} ({})",
                            c.name,
                            c.version,
                            short_identity(&c.identity_hash)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                Err(format!(
                    "ambiguous configuration '{raw}'; specify name@version or identity hash: {list}"
                ))
            }
        },
    }
}
