use clipleaf_ipc::search::MatchMode;

use super::schema::{Bounded, Config, Position, Renderer, RowLimits};

impl Default for RowLimits {
    fn default() -> Self {
        Self {
            text_lines: Bounded::new(7),
            text_chars: Bounded::new(700),
            thumb_height: Bounded::new(200),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto_paste: true,
            renderer: Renderer::Gl,
            search_mode: MatchMode::Literal,
            rows: RowLimits::default(),
            position: Position::Pointer,
            type_switcher: false,
            load_error: None,
            user_config_path: None,
            source_path: None,
        }
    }
}
