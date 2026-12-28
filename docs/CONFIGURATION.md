# Configuration

clipargo has two optional config files: one for the history service `clipargod`, the background program that records what you copy, and one for the popup `clipargo-default-gui`, which shows your history. Without them everything runs on the defaults.

## `clipargod` (history service)

Run it once per session. It records every copy, keeps the last 100 entries (pinned ones don't count) in `$XDG_STATE_HOME/clipargo`, and puts the latest entry back on the clipboard when the app you copied from exits or clears it, and at startup if the clipboard is empty. Only one instance runs per user: a second one exits with code 69.

Start it with the session, either from systemd or from your compositor (on distros without systemd, such as Alpine, Chimera or Void, use your compositor's line):

| | |
| --- | --- |
| systemd | `systemctl --user enable --now clipargod`. The [service](../dist/systemd/clipargod.service) comes with the package, or with the [source install](../README.md#build-and-install-from-source). It needs a compositor that starts `graphical-session.target` (Hyprland, KDE Plasma, COSMIC, niri with `niri-session`, sway with sway-systemd or uwsm, labwc with `systemctl --user --no-block start labwc-session.target` in its autostart file, Wayfire with uwsm, river with uwsm and `uwsm finalize` in its init). sway, river and Wayfire started directly, without uwsm or sway-systemd, never starts that target: use its `exec` line instead |
| Hyprland | `hl.on("hyprland.start", function() hl.exec_cmd("clipargod") end)` |
| sway | `exec clipargod` (not `exec_always`: every sway reload would start a second instance, which exits at once because one is running) |
| niri | `spawn-at-startup "clipargod"` |
| labwc | `clipargod &` in `~/.config/labwc/autostart` |
| river | `riverctl spawn clipargod` in `~/.config/river/init` |
| Wayfire | `clipargod = clipargod` in the `[autostart]` section of `~/.config/wayfire.ini` |

To stop it: `systemctl --user stop clipargod` with the unit, otherwise `pkill -x clipargod`. Both send SIGTERM, which writes and syncs the history before the exit.

### Config

Every setting is optional. The first file found is used: `clipargod --config <path>`, then `$XDG_CONFIG_HOME/clipargo/config.toml`, `~/.config/clipargo/config.toml`, and `/etc/xdg/clipargo/config.toml` (or the other `$XDG_CONFIG_DIRS`). A typo or a bad value stops `clipargod` from starting, with an error that names the setting. It doesn't fall back to the defaults, because a default `limit` smaller than yours would delete entries for good on the next copy. After an edit, `systemctl --user reload clipargod` (or `pkill -HUP clipargod`) checks the file and restarts into it, about a second and a half after the last signal; a broken file is logged and the running config kept.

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
                         # of 100 entries in one message to the popup

[thumbnails]
quality = 70             # 1 to 100: JPEG quality of new thumbnails

[paste]
# terminals = ["kitty", "foot", ...]   # replaces the built-in list
extra_terminals = []     # added to it
unknown_app = "ctrl+v"   # or "ctrl+shift+v", "none": when the compositor doesn't say which app has the focus
v_keycode = 47           # 1 to 767: the evdev code of the key in V's place (Dvorak, bépo, Workman...)
# ctrl_keycode = 29      # 1 to 767: the Ctrl key pressed with V; by default the keymap's first Ctrl key
# shift_keycode = 42     # the same for Shift, in Ctrl+Shift+V
num_lock_mask = "auto"   # or "Mod1".."Mod5" when the keymap puts NumLock elsewhere
delay_ms = 0             # 0 to 1000: wait before typing, for compositors that give the focus back late (COSMIC: 200)

[ipc]
max_connections = 32     # 1 to 256
```

`recording.record_passwords`: password managers such as KeePassXC mark the passwords they copy with `x-kde-passwordManagerHint`. By default `clipargod` doesn't read those copies at all, so they never reach the history. Turned on, they are recorded, shown and searched like any other entry, in plain text, and stored on disk with the rest of the history. The mark is kept, so a restored password is still marked as secret for other apps.

`history.limit` has no practical maximum. `clipargod` keeps only a preview of each entry (at most `inline_max_bytes` per type), its thumbnail and some metadata in memory; larger content stays in files on disk. So memory grows with the limit: 100 everyday text entries take under 1 MiB, while text entries with 10 types of at least `inline_max_bytes` each take about 5 MiB per 100 entries at the default (8 MiB at 8192), so about 500 MiB for 10 000. An image entry adds its thumbnail, usually tens of KiB, at most 128 KiB.

For debug output in the log, start it with `CLIPARGO_LOG=debug`.

Exit codes: 0 after a signal (SIGTERM, SIGINT), 1 on an error, 64 bad arguments, 69 the compositor has no data-control protocol or another `clipargod` runs, 70 an internal thread ended, 78 a bad config. On a stop the history is written and synced before the exit. A paste of more than 1 MiB that an app is still reading at that moment is cut off, also on a reload.

## `clipargo-default-gui` (popup)

A popup that stays running hidden and appears instantly on a keybinding. Bind the toggle command, which starts the popup if it isn't running. To make the first toggle instant too, start the popup hidden with the session:

| | Key binding | Start hidden with the session |
| --- | --- | --- |
| Hyprland | `hl.bind("SUPER + V", hl.dsp.exec_cmd("clipargo-default-gui-ctl toggle"))` | `hl.on("hyprland.start", function() hl.exec_cmd("clipargo-default-gui") end)` |
| sway | `bindsym --to-code --no-warn $mod+v exec clipargo-default-gui-ctl toggle` (sway's default config binds `$mod+v` too) | `exec clipargo-default-gui` |
| niri | `Mod+V { spawn "clipargo-default-gui-ctl" "toggle"; }` in `binds`, replacing niri's default `Mod+V { toggle-window-floating; }` | `spawn-at-startup "clipargo-default-gui"` |
| labwc | `<keybind key="W-v"><action name="Execute" command="clipargo-default-gui-ctl toggle" /></keybind>` in the `<keyboard>` section of `~/.config/labwc/rc.xml` | `clipargo-default-gui &` in `~/.config/labwc/autostart` |
| river | `riverctl map normal Super V spawn "clipargo-default-gui-ctl toggle"` in `~/.config/river/init` | `riverctl spawn clipargo-default-gui` |
| Wayfire | `binding_clipargo = <super> KEY_V` and `command_clipargo = clipargo-default-gui-ctl toggle` in the `[command]` section of `~/.config/wayfire.ini` | `clipargo_gui = clipargo-default-gui` in `[autostart]` |
| COSMIC | a custom shortcut in COSMIC Settings, under Keyboard, with the command `clipargo-default-gui-ctl toggle` | `~/.config/autostart/clipargo-default-gui.desktop`, below |

The autostart file for COSMIC, or any desktop that runs XDG autostart entries:

```ini
[Desktop Entry]
Type=Application
Name=clipargo popup
Exec=clipargo-default-gui
```

`clipargo-default-gui-ctl [show|hide|toggle|quit]` (no argument = toggle). Esc or a click outside the popup closes it. Pick an entry with a click, or with the arrow keys and Enter: it goes back on the clipboard, the popup closes, and `clipargod` pastes it into the app that had focus. The paste button at the bottom turns auto-paste on and off, and remembers it.

Settings go in `config.toml` next to `style.css`: the first of `$XDG_CONFIG_HOME/clipargo-default-gui/config.toml`, `~/.config/clipargo-default-gui/config.toml` and `/etc/xdg/clipargo-default-gui/config.toml` (or the other `$XDG_CONFIG_DIRS`). A typo or a bad value doesn't stop the popup: it uses the defaults and shows a warning, with the line and the reason on hover. Settings apply at the next start (`clipargo-default-gui-ctl quit`). The paste button in the popup changes `auto_paste` at once and saves it to this file:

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
                         # preview clipargod keeps: inline_max_bytes, about 5000 characters of English
thumb_height = 200       # 32 to 256, in pixels
```

With `position = "pointer"` the popup opens with its top-left corner at the mouse pointer, on the pointer's monitor. It needs `zwlr_layer_shell_v1` and `wl_output` version 4. If the compositor doesn't report the pointer within 250 ms, the popup opens centered; without `zwlr_layer_shell_v1` it always opens centered. A click on another monitor goes to the app there.

Styles go in `style.css`, found like `config.toml`: see [Styling](STYLING.md) for the class names, states and color variables.

### Hyprland

Hyprland fades layer surfaces in and out by default, so the popup fades in instead of appearing at once. A layer rule for its namespace, `clipargo-default-gui`, turns that off (Lua config, Hyprland 0.57):

```lua
hl.layer_rule({
    name    = "clipargo-no-anim",
    match   = { namespace = "^clipargo-default-gui$" },
    no_anim = true,
})
```

## Auto-paste

After a pick, `clipargod` types the paste shortcut into the focused app on a virtual keyboard of its own: Ctrl+Shift+V in terminals, Ctrl+V everywhere else. It presses Ctrl (and Shift) around V like a real keyboard and uses the compositor's own keymap, so apps get the right keys, and it keeps your current layout and Caps Lock and NumLock state. It needs only standard Wayland protocols, no compositor-specific IPC.

Known limits:
- It needs `zwp_virtual_keyboard_manager_v1` (Hyprland, sway, niri, labwc, river, Wayfire and others). KDE Plasma doesn't have it: there a pick only puts the entry on the clipboard.
- COSMIC (1.12) gives the keyboard back to the app up to 150 ms after the popup closes, and keys typed before that are lost. Set `paste.delay_ms = 200` there; without it a pick only puts the entry on the clipboard.
- The app is found through `zwlr_foreign_toplevel_manager_v1`. Without it (COSMIC), every app gets the `paste.unknown_app` keys, Ctrl+V by default, which terminals don't treat as paste.
- Terminals are recognized by their app id (kitty, ghostty, foot, Alacritty, WezTerm, Konsole, GNOME Console and others); add yours with `paste.extra_terminals`, otherwise it gets Ctrl+V.
- The key sent is the one where V is on a QWERTY keyboard. In layouts that move V (Dvorak, bépo, Neo, Workman) set `paste.v_keycode` to the key that types V.
- ghostty ignores Ctrl+Shift+V while a non-Latin layout (Cyrillic, for example) is active, the same as when you press it yourself.
- A compositor binding on Ctrl+V or Ctrl+Shift+V stops the keys before they reach the app.
