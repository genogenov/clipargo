use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

/// Gets the best user config directory that is set in env, in order:
/// `$XDG_CONFIG_HOME/<relative_config_path>`, then `~/.config/<relative_config_path>`
pub fn get_best_user_config_path(relative_config_path: &str) -> Option<PathBuf> {
    resolve_file_path_from_env(env::var_os("XDG_CONFIG_HOME"), relative_config_path)
        .or_else(|| env::var_os("HOME").and_then(|h| resolve_file_path(Path::new(&h).join(".config"), relative_config_path)))
}

/// Looks for a config file, in order:
/// `$XDG_CONFIG_HOME/<relative_config_path>`, then `~/.config/<relative_config_path>`, then each `$XDG_CONFIG_DIRS/<relative_config_path>` (default
/// `/etc/xdg`). The first one that exists is used. Unset, empty or relative values are skipped -
/// the XDG spec says to ignore relative paths.
/// Returns the best found file path, and a boolean indicating if its a user config path.
pub fn get_best_config_file(relative_config_path: &str) -> Option<(PathBuf, bool)> {
    let user = resolve_file_path_from_env(env::var_os("XDG_CONFIG_HOME"), relative_config_path)
        .filter(|p| p.is_file())
        .or_else(|| {
            env::var_os("HOME")
                .and_then(|h| resolve_file_path(Path::new(&h).join(".config"), relative_config_path))
                .filter(|p| p.is_file())
        });
    if let Some(path) = user {
        return Some((path, true));
    }
    let xdg_config_dirs = env::var_os("XDG_CONFIG_DIRS")
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| OsString::from("/etc/xdg"));
    env::split_paths(&xdg_config_dirs)
        .find_map(|d| resolve_file_path(d, relative_config_path).filter(|p| p.is_file()))
        .map(|path| (path, false))
}

fn resolve_file_path_from_env(dir: Option<OsString>, rel: &str) -> Option<PathBuf> {
    dir.map(PathBuf::from).and_then(|d| resolve_file_path(d, rel))
}

fn resolve_file_path(path: PathBuf, rel: &str) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let path = path.join(rel);
    Some(path)
}
