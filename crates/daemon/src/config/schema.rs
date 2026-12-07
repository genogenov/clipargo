use std::time::Duration;

use serde::Deserialize;

use super::defaults::DEFAULT_TERMINALS;

/// clipleafd's settings. Every key is optional: the defaults are the built-in behaviour. A typo or
/// a bad value refuses to start - a fallback `limit` would evict entries for good on the next copy.
#[derive(Deserialize, Default, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub history: History,
    pub recording: Recording,
    pub storage: Storage,
    pub thumbnails: Thumbnails,
    pub paste: Paste,
    pub ipc: Ipc,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct History {
    /// Unpinned entries kept; pinned ones are never evicted.
    pub limit: Bounded<1, { u32::MAX }>,
    pub restore_on_clear: bool,
    pub restore_on_start: bool,
    /// Record and restore the primary selection too.
    pub track_primary: bool,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Recording {
    /// A source that sends nothing for this long loses its entry.
    pub idle_timeout_ms: Bounded<100, 600_000>,
    /// Record copies a password manager marks as secret (x-kde-passwordManagerHint).
    pub record_passwords: bool,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Storage {
    /// Per type: larger types go to payload files. New entries only. The cap keeps an entry with
    /// every type inline inside one WAL record.
    /// Also the preview depends on the inline content, so it needs to be > 0.
    pub inline_max_bytes: Bounded<1024, 8192>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Thumbnails {
    /// JPEG quality of new thumbnails.
    pub quality: Bounded<1, 100>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Paste {
    /// The app_ids that get Ctrl+Shift+V; replaces the built-in list.
    pub terminals: Option<Vec<String>>,
    /// Added to `terminals`, so one more needs no copy of the whole list.
    pub extra_terminals: Vec<String>,
    /// What to type when the compositor doesn't say which app has the focus.
    pub unknown_app: UnknownAppPasteKeys,
    /// The evdev code of the key in the V position (Dvorak, bépo, Workman...).
    pub v_keycode: Bounded<1, 0x2ff>,
    /// The evdev codes of the Ctrl and Shift keys pressed around V. None: the keymap's first one.
    pub ctrl_keycode: Option<Bounded<1, 0x2ff>>,
    pub shift_keycode: Option<Bounded<1, 0x2ff>>,
    pub num_lock_mask: NumLockMask,
    /// Waited before typing, for compositors that give the focus back to the app late (COSMIC).
    pub delay_ms: Bounded<0, 1000>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Ipc {
    pub max_connections: Bounded<1, 256>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownAppPasteKeys {
    #[serde(rename = "ctrl+v")]
    CtrlV,
    #[serde(rename = "ctrl+shift+v")]
    CtrlShiftV,
    #[serde(rename = "none")]
    None,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumLockMask {
    #[serde(rename = "auto")]
    Auto,
    Mod1,
    Mod2,
    Mod3,
    Mod4,
    Mod5,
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

impl Recording {
    pub fn idle_timeout(&self) -> Duration {
        Duration::from_millis(self.idle_timeout_ms.get().into())
    }
}

impl Paste {
    pub fn all_terminals(&self) -> Vec<String> {
        let base = match &self.terminals {
            Some(list) => list.clone(),
            None => DEFAULT_TERMINALS.map(String::from).to_vec(),
        };
        base.into_iter().chain(self.extra_terminals.iter().cloned()).collect()
    }
}
