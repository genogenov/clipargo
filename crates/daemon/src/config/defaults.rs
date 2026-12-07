use super::schema::{Bounded, History, Ipc, NumLockMask, Paste, Recording, Storage, Thumbnails, UnknownAppPasteKeys};

// The app_ids that get Ctrl+Shift+V, compared case-insensitively.
pub(super) const DEFAULT_TERMINALS: [&str; 22] = [
    "kitty",
    "com.mitchellh.ghostty",
    "foot",
    "footclient",
    "alacritty",
    "org.wezfurlong.wezterm",
    "org.kde.konsole",
    "org.gnome.console",
    "org.gnome.terminal",
    "org.gnome.ptyxis",
    "com.gexperts.tilix",
    "com.raggesilver.blackbox",
    "io.elementary.terminal",
    "xfce4-terminal",
    "terminator",
    "xterm",
    "urxvt",
    "st",
    "st-256color",
    "rio",
    "contour",
    "lxterminal",
];

impl Default for History {
    fn default() -> Self {
        Self {
            limit: Bounded::new(100),
            restore_on_clear: true,
            restore_on_start: true,
            track_primary: false,
        }
    }
}

impl Default for Recording {
    fn default() -> Self {
        Self {
            idle_timeout_ms: Bounded::new(5000),
            record_passwords: false,
        }
    }
}

impl Default for Storage {
    fn default() -> Self {
        Self {
            inline_max_bytes: Bounded::new(5 * 1024),
        }
    }
}

impl Default for Thumbnails {
    fn default() -> Self {
        Self { quality: Bounded::new(70) }
    }
}

impl Default for Paste {
    fn default() -> Self {
        Self {
            terminals: None,
            extra_terminals: Vec::new(),
            unknown_app: UnknownAppPasteKeys::CtrlV,
            v_keycode: Bounded::new(47),
            ctrl_keycode: None,
            shift_keycode: None,
            num_lock_mask: NumLockMask::Auto,
            delay_ms: Bounded::new(0),
        }
    }
}

impl Default for Ipc {
    fn default() -> Self {
        Self {
            max_connections: Bounded::new(32),
        }
    }
}
