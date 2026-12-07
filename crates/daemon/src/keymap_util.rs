//! Reads what auto-paste needs from the XKB text keymap the compositor sends (libxkbcommon's serialized form).

const REAL_MODS: [&[u8]; 8] = [b"Shift", b"Lock", b"Control", b"Mod1", b"Mod2", b"Mod3", b"Mod4", b"Mod5"];

/// The keycodes are evdev codes, as `wl_keyboard.key` and the virtual keyboard use them.
pub struct KeymapScan {
    /// The real modifier NumLock is mapped to, from "modifier_map Mod2 { <NMLK> };" or "{ Num_Lock }".
    pub num_lock_mask: Option<u32>,
    /// The first key of "modifier_map Control { <LCTL>, <RCTL> };", from its "<LCTL> = 37;".
    pub ctrl_key: Option<u32>,
    pub shift_key: Option<u32>,
}

/// One walk over the modifier maps, then one over the keycodes that stops once both keys are found.
pub fn scan(keymap: &[u8]) -> KeymapScan {
    let mut num_lock_mask = None;
    let (mut ctrl_name, mut shift_name) = (None, None);
    for (name, keys) in modifier_maps(keymap) {
        if name.eq_ignore_ascii_case(b"Control") {
            ctrl_name = ctrl_name.or_else(|| first_key_name(keys));
        } else if name.eq_ignore_ascii_case(b"Shift") {
            shift_name = shift_name.or_else(|| first_key_name(keys));
        }
        if num_lock_mask.is_none() && entries(keys).any(|k| k == b"<NMLK>" || k == b"Num_Lock") {
            num_lock_mask = REAL_MODS.iter().position(|m| m.eq_ignore_ascii_case(name)).map(|i| 1 << i);
        }
    }
    let (mut ctrl_key, mut shift_key) = (None, None);
    for (name, code) in keycodes(keymap) {
        if (ctrl_name.is_none() || ctrl_key.is_some()) && (shift_name.is_none() || shift_key.is_some()) {
            break;
        }
        // XKB keycodes are evdev codes + 8.
        if ctrl_name == Some(name) {
            ctrl_key = code.checked_sub(8);
        }
        if shift_name == Some(name) {
            shift_key = code.checked_sub(8);
        }
    }
    KeymapScan {
        num_lock_mask,
        ctrl_key,
        shift_key,
    }
}

// (NAME, KEYS) of every "modifier_map NAME { KEYS };".
fn modifier_maps(keymap: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    const TAG: &[u8] = b"modifier_map";
    let mut rest = keymap;
    std::iter::from_fn(move || {
        let start = rest.windows(TAG.len()).position(|w| w == TAG)?;
        rest = &rest[start + TAG.len()..];
        let open = rest.iter().position(|&b| b == b'{')?;
        let close = open + rest[open..].iter().position(|&b| b == b'}')?;
        let map = (rest[..open].trim_ascii(), &rest[open + 1..close]);
        rest = &rest[close..];
        Some(map)
    })
}

// ("<NAME>", N) of every "<NAME> = N;" in xkb_keycodes. Other statements start with a word ("key", "alias",
// "indicator", "map[Shift]") or, like an alias "<A> = <B>;", have no number.
fn keycodes(keymap: &[u8]) -> impl Iterator<Item = (&[u8], u32)> {
    keymap.split(|&b| matches!(b, b';' | b'{' | b'}')).filter_map(|statement| {
        let eq = statement.iter().position(|&b| b == b'=')?;
        let name = statement[..eq].trim_ascii();
        if !is_key_name(name) {
            return None;
        }
        let code = std::str::from_utf8(statement[eq + 1..].trim_ascii()).ok()?.parse().ok()?;
        Some((name, code))
    })
}

// An entry given as a keysym ("{ Control_L }") isn't looked up.
fn first_key_name(keys: &[u8]) -> Option<&[u8]> {
    entries(keys).next().filter(|k| is_key_name(k))
}

fn entries(keys: &[u8]) -> impl Iterator<Item = &[u8]> {
    keys.split(|&b| b == b',').map(<[u8]>::trim_ascii)
}

fn is_key_name(name: &[u8]) -> bool {
    name.len() > 2 && name.starts_with(b"<") && name.ends_with(b">")
}
