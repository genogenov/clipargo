# clipleaf

A lightweight, [blazing fast](BENCHMARKS.md), all-in-one clipboard manager for Linux on Wayland.

<p align="center">
  <img src="docs/demos/rich-text.gif" alt="Copy text, a link and an image, then paste them back from the clipleaf popup" width="900">
</p>

Customizable visual styles (via CSS):
<p align="center">
  <img src="docs/demos/screenshot-dark.png" alt="A dark themed look" width="450">
  <img src="docs/demos/screenshot-light.png" alt="A light themed look" width="450">
</p>

Search and page across the entire clipboard history:
<p align="center">
  <img src="docs/demos/search.gif" alt="Searching the clipboard history" width="450">
</p>

**Choose what gets pasted.** Apps often put several formats on the clipboard at once: rich and plain text, an image and its HTML, files and their paths. clipleaf keeps them all, and a key press picks which one gets pasted. *(Opt-in: `type_switcher = true`, see [Configuration](#clipleaf-default-gui-in-progress).)*
<p align="center">
  <img src="docs/demos/type-switch.gif" alt="The same entry pasted into a document twice: formatted, then as plain text after pressing the left arrow key" width="900">
</p>

**Auto-paste that works in terminals too.** Pick an entry and press Enter: clipleaf types the paste for you, Ctrl+Shift+V in terminals and Ctrl+V everywhere else, using your own keyboard layout. No keys to press, no delays to tune. *(See [Auto-paste](#auto-paste).)*
<p align="center">
  <img src="docs/demos/terminal-paste.gif" alt="A command copied in the browser is picked from the clipleaf popup and appears at a terminal prompt" width="900">
</p>

[![CI](https://github.com/genogenov/clipleaf/actions/workflows/ci.yml/badge.svg)](https://github.com/genogenov/clipleaf/actions/workflows/ci.yml)


- **CLI tools** to copy and paste text, images and any other data
- **Persistent history** that keeps every copy across reboots and keeps the clipboard alive after the source app closes (works today, control interface in progress)
- **A clean but rich UI**, as a GTK GUI and a TUI, to filter, search, preview, pin and delete entries, with user themes (GUI in progress, TUI planned)
- **Text, image, file and binary support**

Inspired by [wl-clipboard](https://github.com/bugaevc/wl-clipboard).

## What sets it apart

- **Auto-paste that works in Chromium, Electron apps (VS Code) and terminals.** The paste is typed with the compositor's own keymap, so apps that ignore a tool's private keymap still get Ctrl+V, and terminals get Ctrl+Shift+V. It keeps your layout and Caps Lock and NumLock state, works while a non-Latin layout such as Cyrillic is active, and needs no fixed delay: the keys arrive a few milliseconds after the pick.
- **Standard Wayland protocols only**, no compositor-specific IPC, so it behaves the same on every compositor that has them.
- **At least as fast as wl-clipboard in every benchmarked copy and paste**, and up to 1.8× faster for small copies and 2.7× for pastes, with zero dependencies ([BENCHMARKS.md](BENCHMARKS.md)).
- **No process per copy.** The daemon records copies itself instead of `wl-paste --watch` starting a new process for each one, and a slow or stuck app can't stop the recording.
- **Large copies stay on disk** and are served with `splice`: a 100 MiB entry pastes from the daemon in about 4 ms.
- **Restores every recorded type of an entry**, so an image, a file list or HTML pastes back as what it was.

## Roadmap

- [x] `clipleaf-core`: a hand-written Wayland protocol client: wire format, object routing, and file descriptor passing over the Unix socket (`SCM_RIGHTS`)
- [x] `clipleaf-copy`: copy text or any data to the clipboard or the primary selection, forking to the background and returning right away
- [x] `clipleaf-paste`: paste the best text type or any specific type, or list what's on offer
- [x] Zero dependencies for `clipleaf-core`, `clipleaf-copy` and `clipleaf-paste`: no libwayland, no libc crate, only Rust's standard library and hand-written bindings for the few system calls they need
- [x] At least as fast as wl-clipboard, with bounded memory for large copies ([benchmarks](BENCHMARKS.md))
- [ ] History daemon `clipleafd`
  - [x] Records every copy: the best text and image format plus file lists, without ever blocking the Wayland connection
  - [x] Persists the history across restarts and crashes: an in-memory index, an append-only log with compaction, and large payloads in their own files
  - [x] Keeps the last 100 entries and moves a repeated copy to the top instead of storing it twice
  - [x] Skips password manager copies
  - [x] Makes JPEG thumbnails of images in the background, so an entry appears before its thumbnail
  - [x] Keeps the clipboard alive: takes it over when the app you copied from exits or clears it, and at startup if it's empty
  - [x] Serves pastes from its own files with `splice`, without blocking on slow readers
  - [x] One instance per session, with a control socket and handshake
  - [x] Control interface: list, restore, pin, delete, clear and live updates for the UIs and scripts
  - [ ] Search over the full content of every entry
  - [x] Paste into the focused app, with the right keys in every app (Electron and terminals included)
  - [x] Config file, reload on SIGHUP, systemd user service, clean shutdown on every signal
- [ ] GUI `clipleaf-default-gui`
  - [x] Pop-up that stays running hidden and appears instantly, drawn once at startup so the first open is as fast as the rest
  - [x] Toggle command `clipleaf-default-gui-ctl` for a keybinding, which starts the GUI when it isn't running
  - [x] Closes with Esc or a click outside the pop-up
  - [x] Daemon connection status, reconnecting on its own
  - [x] Style overrides in your own `style.css`
  - [x] History list with text previews, image thumbnails and file lists
  - [x] Restore the picked entry with Enter or a click
  - [x] Paste into the focused app after picking
  - [x] Type to search: case-insensitive in every script, instant on every keystroke, over the text and file names in the list
  - [x] The whole history however large it is, in pages of 100
  - [x] Live updates while open
  - [x] Pin, delete and clear: pinned entries on top, keyboard shortcuts, a confirmation before clearing
  - [x] Open centered or at the mouse pointer
  - [x] Switch between an entry's types (text, image, files) and restore all of them or only the one shown, opt-in with `type_switcher`
  - [x] Documented CSS classes, states and colour variables
  - [ ] Live reload of `style.css`
- [ ] TUI: the same actions in any terminal
- [ ] `clipleafctl`: control from scripts and dmenu-style pickers (fuzzel, rofi, wofi)
- [ ] `clipleaf-copy --file`, automatic MIME type detection, several pastes at once
- [ ] Packages for the major distros

Full details are in [TODO.md](TODO.md).

## Goals

- **Fast:** as fast as possible, and at least as fast as the great `wl-copy` and `wl-paste` for the same behavior (see [BENCHMARKS.md](BENCHMARKS.md)). Every action should feel instant, in the CLI, the TUI and the GUI alike.
- **Light:** a dependency-free core, small processes, and large data kept out of memory.
- **All-in-one:** copy, paste, history and the UIs are designed and tested together.
- **Flexible and extensible, with sensible defaults:** everything a modern clipboard manager needs, with theming and settings that don't lock users into an opinionated setup, plus sensible defaults and a zero-setup first run.

Not a goal: implementing all of wl-clipboard's functionality or being command-line compatible with it.

## Requirements

A Wayland compositor with `ext_data_control_manager_v1` (Hyprland, sway 1.11+, KDE Plasma and others) or its wlroots predecessor `zwlr_data_control_manager_v1` (river, Wayfire, older sway). The primary selection needs version 2 of the latter, which wlroots has had since 0.12. GNOME has neither.

The GUI, `clipleaf-default-gui` (in progress), also needs GTK ≥ 4.18 and gtk4-layer-shell ≥ 1.0.4, for example Arch or Debian 13 (both checked in CI); Debian 12 and Ubuntu 24.04 are too old for it. The other tools need neither.

## Install

Build with `cargo build --release`: `clipleaf-copy`, `clipleaf-paste` and `clipleafd` end up in `./target/release/`. The GUI needs the GTK headers and is built separately with `cargo build --release -p clipleaf-default-gui`. Distro packages are planned.

## Usage

### `clipleaf-copy [options] [<text>...]`

Puts text or any data on the clipboard or the primary (middle-click) selection. It returns immediately while a background process keeps the data available, so other apps, Wayland and X11 alike, can paste it until something else is copied.

| Option | Meaning |
| --- | --- |
| `<text>...` | Copy the arguments, joined with spaces. Without arguments, stdin is copied. |
| `-t`, `--type <mime>` | Offer the data under this MIME type (default: the usual text types). |
| `-p`, `--primary` | Set the primary (middle-click) selection instead of the clipboard. |
| `-f`, `--foreground` | Keep serving in the foreground instead of returning right away. |
| `--temp-dir <dir>` | Where stdin over 128 KiB is kept (default: `$TMPDIR`, then `/tmp`). |
| `--` | Treat everything after it as text, even if it looks like an option. |
| `-h`, `--help` | Show help. |

### `clipleaf-paste [options]`

Writes the clipboard or the primary selection to stdout.

| Option | Meaning |
| --- | --- |
| `-t`, `--type <mime>` | Paste exactly this MIME type. If it isn't offered, the error lists what is. |
| `-p`, `--primary` | Paste the primary selection instead of the clipboard. |
| `-l`, `--list-types` | List the offered MIME types instead of pasting. |
| `-n`, `--no-newline` | Never add a trailing newline. By default one is added only when printing text to a terminal. |
| `-h`, `--help` | Show help. |

Without `--type`, `paste` picks the best text type (`text/plain;charset=utf-8` first), then other text such as HTML, then a file list, then an image, and otherwise the first offered type.

### `clipleafd` (history daemon)

Run it once per session. It records every copy, keeps the last 100 entries (pinned ones don't count) in `$XDG_STATE_HOME/clipleaf`, and puts the latest entry back on the clipboard when the app you copied from exits or clears it, and at startup if the clipboard is empty. Only one instance runs per session.

Start it with the session, either from systemd or from your compositor:

| | |
| --- | --- |
| systemd | copy [dist/systemd/clipleafd.service](dist/systemd/clipleafd.service) to `~/.config/systemd/user/` (set `ExecStart` to where `clipleafd` is), then `systemctl --user enable --now clipleafd`. It needs a compositor that starts `graphical-session.target` (Hyprland, niri with `niri-session`, KDE Plasma, sway with sway-systemd or uwsm) |
| Hyprland | `hl.on("hyprland.start", function() hl.exec_cmd("clipleafd") end)` in `hyprland.lua`, or `exec-once = clipleafd` in `hyprland.conf` |
| sway | `exec clipleafd` (not `exec_always`: a second instance only exits on the lock) |
| niri | `spawn-at-startup "clipleafd"` |

To stop it: `systemctl --user stop clipleafd` with the unit, otherwise `pkill -x clipleafd`. Both send SIGTERM, which writes and syncs the history before the exit.

#### Config

Every setting is optional. The first file found is used: `clipleafd --config <path>`, then `$XDG_CONFIG_HOME/clipleaf/config.toml`, `~/.config/clipleaf/config.toml`, and `/etc/xdg/clipleaf/config.toml` (or the other `$XDG_CONFIG_DIRS`). A typo or a bad value stops `clipleafd` from starting, with an error that names the setting: a fallback history limit would delete entries for good on the next copy. After an edit, `systemctl --user reload clipleafd` (or `pkill -HUP clipleafd`) checks the file and restarts into it, about a second and a half after the last signal; a broken file is logged and the running config kept.

```toml
[history]
limit = 100              # unpinned entries kept; pinned ones never count
restore_on_clear = true  # put the latest entry back when the clipboard empties
restore_on_start = true
track_primary = false    # record and restore the primary selection too

[recording]
idle_timeout_ms = 5000   # a source that sends nothing for this long loses its entry

[storage]
inline_max_bytes = 5120  # per type, 1024 to 8192; larger types go to files (new entries).
                         # Also how much of an entry the history shows and searches.
                         # 8192 keeps an entry's 10 types in one history record and a page
                         # of 100 entries in one message to the GUI

[thumbnails]
quality = 70             # JPEG quality of new thumbnails, 1-100

[paste]
# terminals = ["kitty", "foot", ...]   # replaces the built-in list
extra_terminals = []     # added to it
unknown_app = "ctrl+v"   # when the compositor doesn't say which app has the focus: "ctrl+shift+v", "none"
v_keycode = 47           # the evdev code of the key in V's place (Dvorak, bépo, Colemak...)
num_lock_mask = "auto"   # or "Mod1".."Mod5" when the keymap puts NumLock elsewhere

[ipc]
max_connections = 32
```

`history.limit` has no maximum, but the whole history is kept in memory and read at every start: above about 10 000 entries, expect more memory and a slower start.

Exit codes: 0 after a signal (SIGTERM, SIGINT), 1 on an error, 64 bad arguments, 69 the compositor has no data-control protocol or another `clipleafd` runs, 70 an internal thread ended, 78 a bad config. On a stop the history is written and synced before the exit. A paste of more than 1 MiB that an app is still reading at that moment is cut off, also on a reload.

### `clipleaf-default-gui` (in progress)

A pop-up that stays running hidden and appears instantly on a keybinding. Bind the toggle command, which starts the GUI if it isn't running:

```
bind = SUPER, V, exec, clipleaf-default-gui-ctl toggle   # Hyprland
```

To make the first toggle instant too, start the GUI hidden with the session: `exec-once = clipleaf-default-gui` (Hyprland; sway: `exec`, niri: `spawn-at-startup`).

`clipleaf-default-gui-ctl [show|hide|toggle|quit]` (no argument = toggle). Esc or a click outside the pop-up closes it. Pick an entry with a click, or with the arrow keys and Enter: it goes back on the clipboard, the pop-up closes, and the daemon pastes it into the app that had focus. The paste button at the bottom turns auto-paste on and off, and remembers it.

Settings go in `config.toml` next to `style.css` (same lookup as the daemon's, under `clipleaf-default-gui/`). A typo or a bad value doesn't stop the GUI: it runs on the defaults and the pop-up shows a warning, with the line and the reason on hover. They apply at the next start (`clipleaf-default-gui-ctl quit`), except `auto_paste`:

```toml
auto_paste = true        # also the button in the pop-up
position = "pointer"     # or "center": on the monitor the compositor picks
renderer = "gl"          # "cairo", "vulkan", or "auto" for GTK's pick; GSK_RENDERER wins
search_mode = "literal"  # or "all_words": every word anywhere, in any order
type_switcher = false    # true: ← → and the dots switch an entry between its types

[rows]
text_lines = 7
text_chars = 700
thumb_height = 200
```

With `position = "pointer"` the pop-up opens with its top-left corner at the mouse pointer, on the pointer's monitor. It needs `zwlr_layer_shell_v1` and `wl_output` version 4. If the compositor doesn't report the pointer within 250 ms (for example while sway's or niri's hide-when-typing option hides it), the pop-up opens centered; without `zwlr_layer_shell_v1` (GNOME) it always opens centered. A click beside the card or Esc closes it; a click on another monitor goes to the app there. Hyprland fades layer surfaces in by default: a layer rule for the namespace `clipleaf-default-gui` turns that off.

Styles can be overridden in `$XDG_CONFIG_HOME/clipleaf-default-gui/style.css` (or `~/.config/clipleaf-default-gui/style.css`): see [crates/gui/STYLING.md](crates/gui/STYLING.md) for the class names, states and colour variables.

### Auto-paste

After a pick, `clipleafd` types the paste shortcut into the focused app on a virtual keyboard of its own: Ctrl+Shift+V in terminals, Ctrl+V everywhere else. It uses the compositor's own keymap, apps get the right keys, and it keeps your current layout and Caps Lock and NumLock state. It needs only standard Wayland protocols, no compositor-specific IPC.

Known limits:
- It needs `zwp_virtual_keyboard_manager_v1` (Hyprland, sway, niri, labwc, river, Wayfire, COSMIC and others). KDE Plasma doesn't have it: there a pick only puts the entry on the clipboard.
- The app is found through `zwlr_foreign_toplevel_manager_v1`. Without it (COSMIC), every app gets Ctrl+V, which terminals don't treat as paste.
- Terminals are recognized by their app id (kitty, ghostty, foot, Alacritty, WezTerm, Konsole, GNOME Console and others); add yours with `paste.extra_terminals`, otherwise it gets Ctrl+V.
- The key sent is the one where V is on a QWERTY keyboard. In layouts that move V (Dvorak, bépo, Neo, Colemak-DH, Workman) set `paste.v_keycode` to the key that types V.
- ghostty ignores Ctrl+Shift+V while a non-Latin layout (e.g. Cyrillic and others) is active, the same as when you press it yourself.
- A compositor binding on Ctrl+V or Ctrl+Shift+V, or Hyprland's `enforce_permissions`, stops the keys before they reach the app.
- With GTK older than 4.18 the GUI can't tell your active layout, so the paste uses the first one.

### Examples

```sh
# copy an argument
./target/release/clipleaf-copy "hello world"

# or copy piped input
cat file.txt | ./target/release/clipleaf-copy

# copy an image under its MIME type
./target/release/clipleaf-copy -t image/png < screenshot.png

# copy to the primary selection (middle-click paste)
./target/release/clipleaf-copy -p "hello"

# stay in the foreground and serve until something else is copied (Ctrl+C clears the clipboard)
./target/release/clipleaf-copy -f "hello"

# keep large input on disk instead of /tmp (often RAM-backed)
./target/release/clipleaf-copy --temp-dir ~/.cache < big.iso

# copy text that would otherwise be read as a flag
./target/release/clipleaf-copy -- "--primary"

# paste to stdout
./target/release/clipleaf-paste

# list the offered types, then paste one of them
./target/release/clipleaf-paste -l
./target/release/clipleaf-paste -t image/png > shot.png

# paste the primary selection without a trailing newline
./target/release/clipleaf-paste -p -n
```

On Wayland the owner of the clipboard has to serve the data itself, which is why `copy` leaves a background process running until something else is copied.

For debug output, build without `--release`, run the binaries from `./target/debug/` instead, and pass `-f` to `copy` so the serving process keeps its stderr.

## How it works

- **Zero dependencies** for the core library, `copy` and `paste`: no libc crate, no libwayland. The history daemon and the UIs use crates where they pay off (hashing, image thumbnails, ratatui, GTK).
- **Hand-written Wayland wire protocol** over the Unix socket: message framing, object id routing, and file descriptor passing (`SCM_RIGHTS`) through hand-written `sendmsg`/`recvmsg` bindings.
- **Minimal `unsafe`**: limited to a small FFI module (`sendmsg`, `recvmsg`, `splice`, `fork`, `fcntl`, ...), each call with a `SAFETY` comment. Architecture-specific constants are checked against the kernel headers.
- **No helper processes**: `copy` and `paste` read, serve and receive the data themselves without starting other programs, which keeps small copies and pastes fast.
- **Zero-copy where the kernel allows it**: `copy` serves input over 128 KiB from its temp file with `splice`, and `paste` streams to stdout with `splice`, so large transfers never pass through user space. The pipes in between are enlarged from 64 KiB to 1 MiB so each `splice` moves more at once.
- **Bounded memory**: input over 128 KiB goes to an unnamed temp file (`O_TMPFILE`, or create + immediate unlink), so a 100 MiB copy uses ~2.3 MB of RAM and nothing is left on disk even if the process is killed.
- **A well-behaved background process**: `copy` forks only after the compositor confirms the selection, so `copy x && paste` always sees `x`. The child gets its own session, `/` as its working directory and `/dev/null` as stdio, so it survives its terminal closing and never blocks `$(copy x)` or pipes.
- **Other apps are untrusted**: MIME type names with control characters (terminal escape sequences) or invalid UTF-8 are skipped, offers are capped, and a malformed offer never stops `copy` or `paste`.

## Benchmarks

See [BENCHMARKS.md](BENCHMARKS.md).

## Platforms

Linux only. CI builds and tests on x86_64 and aarch64, and type-checks i686, armv7, powerpc64le, s390x, riscv64, loongarch64, sparc64 and x86_64 musl (architecture-specific constants such as `O_TMPFILE` and `SOL_SOCKET` differ between them).

## Layout

| Crate | Contents |
| --- | --- |
| `core/` (`clipleaf-core`) | Wayland protocol: socket + fd passing, message reader/writer, object id routing, session setup (registry, seat, data-control device) |
| `copy/` | `clipleaf-copy` |
| `paste/` | `clipleaf-paste` |
| `daemon/` | `clipleafd`: recording, storage (in-memory index + append-only log + payload files), thumbnails, restore, IPC server |
| `ipc/` (`clipleaf-ipc`) | The daemon's control protocol: framing, messages, blocking client |
| `gui/` | `clipleaf-default-gui` (GTK4 + layer-shell) and `clipleaf-default-gui-ctl` |
| `tests-common/` | Test-only: a Wayland test compositor and helpers for the integration tests |
| planned | TUI and `clipleafctl` |
| `bench/` | `bench.sh`: the benchmark in [BENCHMARKS.md](BENCHMARKS.md) |

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

If clipleaf is useful in your project, a mention and a link back to this
repository are appreciated (not required).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.

Thumbnail encoding uses `jpeg-encoder`, which includes code based on the
work of the Independent JPEG Group.
