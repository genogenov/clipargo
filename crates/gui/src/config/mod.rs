mod defaults;
mod save;
mod schema;

use std::{fs, path::Path};

use clipleaf_core::{config_paths, log_debug, log_warn};

pub use schema::*;

const CONFIG_FILE: &str = "clipleaf-default-gui/config.toml";

impl Config {
    /// The first config file found, or the defaults. A file that can't be read or parsed gives the
    /// defaults too, with `load_error` set.
    pub fn load() -> Self {
        let found = config_paths::get_best_config_file(CONFIG_FILE);
        let mut config = match &found {
            Some((path, _)) => parse(path).unwrap_or_else(|reason| {
                log_warn!("Invalid config {}, using the defaults: {reason}", path.display());
                Config {
                    load_error: Some(format!("{}\n{reason}", path.display())),
                    ..Config::default()
                }
            }),
            None => {
                log_debug!("No config file, using the defaults");
                Config::default()
            }
        };
        // a user file is saved in place, a system one (or none) to the user's own path
        config.user_config_path = match &found {
            Some((path, true)) => Some(path.clone()),
            _ => config_paths::get_best_user_config_path(CONFIG_FILE),
        };
        config.source_path = found.map(|(path, _)| path);
        config
    }
}

// toml's own message draws a caret under the value, which only lines up in a monospace font:
// the popup gets the line instead
fn parse(path: &Path) -> Result<Config, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("failed to read it: {e}"))?;
    toml::from_str(&text).map_err(|e| {
        let Some(before) = e.span().and_then(|span| text.get(..span.start)) else {
            return e.message().to_owned();
        };
        let line_no = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = text[line_start..].lines().next().unwrap_or_default().trim();
        format!("line {line_no}: {line}\n{}", e.message())
    })
}
