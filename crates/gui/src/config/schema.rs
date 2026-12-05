use std::path::PathBuf;

use clipleaf_ipc::search::MatchMode;
use serde::Deserialize;

/// How much of an entry a row shows. GTK CSS can't express these.
#[derive(Deserialize, Clone, Copy, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct RowLimits {
    pub text_lines: Bounded<1, 50>,
    pub text_chars: Bounded<50, 5000>,
    pub thumb_height: Bounded<32, 256>,
}

/// The GUI's settings. Unlike the daemon, a bad file only warns and the GUI runs on the defaults:
/// nothing is lost by a default.
#[derive(Deserialize, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Typed into the app after a pick; the popup's toggle changes it and saves it here.
    pub auto_paste: bool,
    /// GSK_RENDERER when the environment doesn't set it.
    pub renderer: Renderer,
    #[serde(with = "MatchModeDef")]
    pub search_mode: MatchMode,
    pub rows: RowLimits,
    pub position: Position,
    /// Left/Right and the kind dots switch an entry between its types (image, HTML, files, text).
    pub type_switcher: bool,
    /// Why the file was not used, shown in the popup.
    #[serde(skip)]
    pub load_error: Option<String>,
    // where a save goes: the user's file read, else the user's own path
    #[serde(skip)]
    pub(super) user_config_path: Option<PathBuf>,
    // the file read, so a save keeps its other settings and comments
    #[serde(skip)]
    pub(super) source_path: Option<PathBuf>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    Gl,
    Cairo,
    Vulkan,
    /// Lets GTK pick.
    Auto,
}

impl Renderer {
    pub fn gsk_name(self) -> Option<&'static str> {
        match self {
            Renderer::Gl => Some("gl"),
            Renderer::Cairo => Some("cairo"),
            Renderer::Vulkan => Some("vulkan"),
            Renderer::Auto => None,
        }
    }
}

/// Where the popup opens.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    /// Centered on the output the compositor picks.
    Center,
    /// With the card's top-left corner at the pointer, on the pointer's output. Centered when the pointer is hidden.
    Pointer,
}

// MatchMode belongs to clipleaf-ipc, which knows nothing of config files
#[derive(Deserialize)]
#[serde(remote = "MatchMode", rename_all = "snake_case")]
enum MatchModeDef {
    Literal,
    AllWords,
}

/// An integer that must be in MIN..=MAX - checked while parsing, so the error points at the value.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(try_from = "u32")]
pub struct Bounded<const MIN: u32, const MAX: u32>(u32);

impl<const MIN: u32, const MAX: u32> Bounded<MIN, MAX> {
    pub(super) const fn new(value: u32) -> Self {
        assert!(value >= MIN && value <= MAX);
        Self(value)
    }

    pub fn get(self) -> u32 {
        self.0
    }
}

impl<const MIN: u32, const MAX: u32> TryFrom<u32> for Bounded<MIN, MAX> {
    type Error = String;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        if (MIN..=MAX).contains(&value) {
            Ok(Self(value))
        } else {
            Err(format!("{value} is out of range, expected {MIN} to {MAX}"))
        }
    }
}

/// A setting the pop-up changes and saves into the config file.
#[derive(Clone, Copy, Debug)]
pub enum Setting {
    AutoPaste(bool),
}

impl Setting {
    pub(super) fn key(self) -> &'static str {
        match self {
            Setting::AutoPaste(_) => "auto_paste",
        }
    }

    pub(super) fn value(self) -> toml_edit::Value {
        match self {
            Setting::AutoPaste(on) => on.into(),
        }
    }

    pub(super) fn apply(self, config: &mut Config) {
        match self {
            Setting::AutoPaste(on) => config.auto_paste = on,
        }
    }
}
