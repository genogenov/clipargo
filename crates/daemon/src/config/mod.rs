mod defaults;
mod error;
mod schema;

use std::{fs, path::Path};

use clipargo_core::{config_paths, log_debug};

pub use error::ConfigError;
pub use schema::*;

const CONFIG_FILE: &str = "clipargo/config.toml";

/// `path`, else the best config file that exists; none means the defaults.
pub fn load(path: Option<&Path>) -> Result<Config, ConfigError> {
    let path = match path {
        Some(p) => Some(p.to_path_buf()),
        None => config_paths::get_best_config_file(CONFIG_FILE).map(|(path, _)| path),
    };
    let Some(path) = path else {
        log_debug!("No config file, using the defaults");
        return Ok(Config::default());
    };
    let config = parse(&path)?;
    log_debug!("Loaded the config from {}", path.display());
    Ok(config)
}

fn parse(path: &Path) -> Result<Config, ConfigError> {
    let text = fs::read_to_string(path).map_err(|e| ConfigError(format!("Failed to read {}: {e}", path.display())))?;
    toml::from_str(&text).map_err(|e| ConfigError(format!("Invalid config {}:\n{e}", path.display())))
}
