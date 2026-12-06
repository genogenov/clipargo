# Configuration

clipleaf has two optional config files: one for the history service `clipleafd`, the background program that records what you copy, and one for the popup `clipleaf-default-gui`, which shows your history. Without them everything runs on the defaults.

## `clipleafd` (history service)

Run it once per session. It records every copy, keeps the last 100 entries (pinned ones don't count) in `$XDG_STATE_HOME/clipleaf`, and puts the latest entry back on the clipboard when the app you copied from exits or clears it, and at startup if the clipboard is empty. Only one instance runs per session.

Start it with the session, either from systemd or from your compositor:

| | |
| --- | --- |
| systemd | copy [dist/systemd/clipleafd.service](../dist/systemd/clipleafd.service) to `~/.config/systemd/user/` (set `ExecStart` to where `clipleafd` is), then `systemctl --user enable --now clipleafd`. It needs a compositor that starts `graphical-session.target` (Hyprland, niri with `niri-session`, KDE Plasma, sway with sway-systemd or uwsm) |
| Hyprland | `exec-once = clipleafd`, or `hl.on("hyprland.start", function() hl.exec_cmd("clipleafd") end)` in a Lua config |
| sway | `exec clipleafd` (not `exec_always`: a second instance only exits on the lock) |
| niri | `spawn-at-startup "clipleafd"` |

To stop it: `systemctl --user stop clipleafd` with the unit, otherwise `pkill -x clipleafd`. Both send SIGTERM, which writes and syncs the history before the exit.

### Config

Every setting is optional. The first file found is used: `clipleafd --config <path>`, then `$XDG_CONFIG_HOME/clipleaf/config.toml`, `~/.config/clipleaf/config.toml`, and `/etc/xdg/clipleaf/config.toml` (or the other `$XDG_CONFIG_DIRS`). A typo or a bad value stops `clipleafd` from starting, with an error that names the setting: a fallback history limit would delete entries for good on the next copy. After an edit, `systemctl --user reload clipleafd` (or `pkill -HUP clipleafd`) checks the file and restarts into it, about a second and a half after the last signal; a broken file is logged and the running config kept.

```toml
[history]
limit = 100              # 1 to 4294967295: unpinned entries kept; pinned ones never count
restore_on_clear = true  # put the latest entry back when the clipboard empties
restore_on_start = true
track_primary = false    # record and restore the primary selection too

[recording]
idle_timeout_ms = 5000   # 100 to 600000: a source that sends nothing for this long loses its entry
record_passwords = false # also record copies a password manager marks as secret

[storage]
inline_max_bytes = 5120  # 1024 to 8192, per type: larger types go to files (new entries).
                         # Also how much of an entry the history shows and searches.
                         # 8192 keeps an entry's 10 types in one history record and a page
                         # of 100 entries in one message to the GUI

[thumbnails]
quality = 70             # 1 to 100: JPEG quality of new thumbnails

[paste]
# terminals = ["kitty", "foot", ...]   # replaces the built-in list
extra_terminals = []     # added to it
unknown_app = "ctrl+v"   # or "ctrl+shift+v", "none": when the compositor doesn't say which app has the focus
v_keycode = 47           # 1 to 767: the evdev code of the key in V's place (Dvorak, bépo, Colemak...)
num_lock_mask = "auto"   # or "Mod1".."Mod5" when the keymap puts NumLock elsewhere

[ipc]
max_connections = 32     # 1 to 256
```

`recording.record_passwords`: password managers such as KeePassXC mark the passwords they copy with `x-kde-passwordManagerHint`. By default `clipleafd` doesn't read those copies at all, so they never reach the history. Turned on, they are recorded, shown and searched like any other entry, in plain text, and stored on disk with the rest of the history. The mark is kept, so a restored password is still marked as secret for other apps.

`history.limit` has no maximum. `clipleafd` keeps only a preview of each entry (at most `inline_max_bytes` per type), its thumbnail and some metadata in memory; larger content stays in files on disk. So memory grows with the limit: 100 everyday text entries take under 1 MiB, while the worst case, every entry with 10 types of at least 5 KiB each, is about 5 MiB for 100 entries and about 500 MiB for 10 000.

Exit codes: 0 after a signal (SIGTERM, SIGINT), 1 on an error, 64 bad arguments, 69 the compositor has no data-control protocol or another `clipleafd` runs, 70 an internal thread ended, 78 a bad config. On a stop the history is written and synced before the exit. A paste of more than 1 MiB that an app is still reading at that moment is cut off, also on a reload.

## `clipleaf-default-gui` (popup)

A popup that stays running hidden and appears instantly on a keybinding. Bind the toggle command, which starts the GUI if it isn't running:

```
bind = SUPER, V, exec, clipleaf-default-gui-ctl toggle   # Hyprland
```

To make the first toggle instant too, start the GUI hidden with the session: `exec-once = clipleaf-default-gui` (Hyprland; sway: `exec`, niri: `spawn-at-startup`).

`clipleaf-default-gui-ctl [show|hide|toggle|quit]` (no argument = toggle). Esc or a click outside the popup closes it. Pick an entry with a click, or with the arrow keys and Enter: it goes back on the clipboard, the popup closes, and the daemon pastes it into the app that had focus. The paste button at the bottom turns auto-paste on and off, and remembers it.

Settings go in `config.toml` next to `style.css` (same lookup as the daemon's, under `clipleaf-default-gui/`). A typo or a bad value doesn't stop the GUI: it runs on the defaults and the popup shows a warning, with the line and the reason on hover. They apply at the next start (`clipleaf-default-gui-ctl quit`), except `auto_paste`:

```toml
auto_paste = true        # also the button in the popup
position = "pointer"     # or "center": on the monitor the compositor picks
renderer = "gl"          # "cairo", "vulkan", or "auto" for GTK's pick; GSK_RENDERER wins
search_mode = "literal"  # or "all_words": every word anywhere, in any order
type_switcher = false    # true: ← → and the dots switch an entry between its types

[rows]
text_lines = 7           # 1 to 50: lines of text a row shows, or file names of a file entry;
                         # a long line that wraps is cut at this many lines too
text_chars = 700         # 50 to 5000: characters a row shows; an emoji or accented letter counts as one.
                         # A row ends with … where either limit cuts it. It shows at most the
                         # preview clipleafd keeps: inline_max_bytes, about 5000 characters of English
thumb_height = 200       # 32 to 256, in pixels
```

With `position = "pointer"` the popup opens with its top-left corner at the mouse pointer, on the pointer's monitor. It needs `zwlr_layer_shell_v1` and `wl_output` version 4. If the compositor doesn't report the pointer within 250 ms (for example while sway's or niri's hide-when-typing option hides it), the popup opens centered; without `zwlr_layer_shell_v1` (GNOME) it always opens centered. A click beside the card or Esc closes it; a click on another monitor goes to the app there.

Styles can be overridden in `$XDG_CONFIG_HOME/clipleaf-default-gui/style.css` (or `~/.config/clipleaf-default-gui/style.css`): see [crates/gui/STYLING.md](../crates/gui/STYLING.md) for the class names, states and color variables.

### Hyprland

Hyprland fades layer surfaces in and out by default, so the popup fades in instead of appearing at once. A layer rule for its namespace, `clipleaf-default-gui`, turns that off (Lua config, Hyprland 0.57):

```lua
hl.layer_rule({
    name    = "clipleaf-no-anim",
    match   = { namespace = "^clipleaf-default-gui$" },
    no_anim = true,
})
```

## Auto-paste

After a pick, `clipleafd` types the paste shortcut into the focused app on a virtual keyboard of its own: Ctrl+Shift+V in terminals, Ctrl+V everywhere else. It uses the compositor's own keymap, apps get the right keys, and it keeps your current layout and Caps Lock and NumLock state. It needs only standard Wayland protocols, no compositor-specific IPC.

Known limits:
- It needs `zwp_virtual_keyboard_manager_v1` (Hyprland, sway, niri, labwc, river, Wayfire, COSMIC and others). KDE Plasma doesn't have it: there a pick only puts the entry on the clipboard.
- The app is found through `zwlr_foreign_toplevel_manager_v1`. Without it (COSMIC), every app gets Ctrl+V, which terminals don't treat as paste.
- Terminals are recognized by their app id (kitty, ghostty, foot, Alacritty, WezTerm, Konsole, GNOME Console and others); add yours with `paste.extra_terminals`, otherwise it gets Ctrl+V.
- The key sent is the one where V is on a QWERTY keyboard. In layouts that move V (Dvorak, bépo, Neo, Colemak-DH, Workman) set `paste.v_keycode` to the key that types V.
- ghostty ignores Ctrl+Shift+V while a non-Latin layout (e.g. Cyrillic and others) is active, the same as when you press it yourself.
- A compositor binding on Ctrl+V or Ctrl+Shift+V, or Hyprland's `enforce_permissions`, stops the keys before they reach the app.
- With GTK older than 4.18 the GUI can't tell your active layout, so the paste uses the first one.
