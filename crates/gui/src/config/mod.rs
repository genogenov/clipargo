mod defaults;
mod save;
mod schema;

use std::{fs, path::Path};

use clipargo_core::{config_paths, log_debug, log_warn};

pub use schema::*;

const CONFIG_FILE: &str = "clipargo-default-gui/config.toml";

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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use clipargo_ipc::search::MatchMode;

    use super::*;

    fn parse_text(text: &str) -> Result<Config, String> {
        static N: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "clipargo-gui-config-{}-{}.toml",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, text).unwrap();
        let config = parse(&path);
        let _ = fs::remove_file(&path);
        config
    }

    #[test]
    fn every_key_is_read_and_a_missing_one_keeps_its_default() {
        let config = parse_text(
            "auto_paste = false\nrenderer = \"auto\"\nsearch_mode = \"all_words\"\n[rows]\ntext_lines = 3\ntext_chars = 50\nthumb_height = 256\n",
        )
        .unwrap();
        assert!(!config.auto_paste);
        assert_eq!(config.renderer.gsk_name(), None);
        assert_eq!(config.search_mode, MatchMode::AllWords);
        assert_eq!(
            (config.rows.text_lines.get(), config.rows.text_chars.get(), config.rows.thumb_height.get()),
            (3, 50, 256)
        );

        let config = parse_text("[rows]\ntext_lines = 3\n").unwrap();
        let defaults = Config::default();
        assert_eq!(config.auto_paste, defaults.auto_paste);
        assert_eq!(config.renderer, defaults.renderer);
        assert_eq!(config.rows.text_chars, defaults.rows.text_chars);
    }

    #[test]
    fn position_is_read_and_defaults_to_the_pointer() {
        assert_eq!(Config::default().position, Position::Pointer);
        assert_eq!(parse_text("position = \"center\"\n").unwrap().position, Position::Center);
        assert_eq!(parse_text("position = \"pointer\"\n").unwrap().position, Position::Pointer);
        assert_eq!(parse_text("auto_paste = true\n").unwrap().position, Position::Pointer);
    }

    #[test]
    fn an_invalid_file_is_an_error_that_shows_the_line_and_the_reason() {
        let cases = [
            (
                "auto_paste = true\n[rows]\ntext_lines = 500\n",
                "line 3: text_lines = 500",
                "out of range",
            ),
            ("auto_paste = true\nautopaste = false\n", "line 2: autopaste = false", "unknown field"),
            ("renderer = \"metal\"\n", "line 1: renderer = \"metal\"", "unknown variant"),
            ("search_mode = \"fuzzy\"\n", "line 1: search_mode = \"fuzzy\"", "unknown variant"),
            ("position = \"corner\"\n", "line 1: position = \"corner\"", "unknown variant"),
            ("[rows]\nthumb_height = \"big\"\n", "line 2: thumb_height = \"big\"", ""),
            ("auto_paste = \n", "line 1: auto_paste =", ""),
        ];
        for (text, line, reason) in cases {
            let error = parse_text(text).unwrap_err();
            assert!(error.starts_with(line), "{text:?}: {error}");
            assert!(error.contains(reason), "{text:?}: {error}");
        }
    }

    #[test]
    fn errors_at_the_end_of_the_file_or_after_multibyte_text_do_not_panic() {
        for text in [
            "auto_paste = \"é\"\n",
            "# ünïcode\n[rows",
            "renderer = \"gl",
            "\u{feff}auto_paste = 1",
            "\0",
        ] {
            assert!(parse_text(text).is_err(), "{text:?}");
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_an_error() {
        let error = parse(Path::new("/nonexistent/clipargo-default-gui/config.toml")).unwrap_err();
        assert!(error.starts_with("failed to read it"), "{error}");
    }
}
