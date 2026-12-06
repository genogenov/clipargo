# clipleaf

**The ultimate clipboard manager for Linux on Wayland.**<br>
Up and running in minutes, with a look and behavior you can tailor to fit your needs perfectly.

[![CI](https://github.com/genogenov/clipleaf/actions/workflows/ci.yml/badge.svg)](https://github.com/genogenov/clipleaf/actions/workflows/ci.yml)
[![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-blue)](#license)

[Quick start](#quick-start) · [Configuration](docs/CONFIGURATION.md) · [Command line](docs/CLI.md) · [Benchmarks](BENCHMARKS.md) · [More docs](#documentation)

<p align="center">
  <img src="docs/demos/rich-text.gif" alt="Copy text, a link and an image, then paste them back from the clipleaf popup" width="900">
</p>

- **Your clipboard history, one shortcut away.** It pops up where you want it, at your mouse or in the middle of the screen: pick an entry and it's pasted into the app you were using, even a terminal.
- **Nothing gets lost.** Formatted text, images and files paste back exactly as you copied them.
- **Ridiculously fast.** Everyday pastes land in under a millisecond and the popup opens in about 7 ms, both faster than your screen can redraw. When you're not copying, it uses no CPU at all.

## Everything you need, in one package

- **Auto-paste that just works.** Pick an entry and it's pasted straight into the app you were using. clipleaf handles the details: browsers, apps like VS Code, and terminals, which need a different key combination. It works with your keyboard layout, with no setup and no delays to tune.
- **Nothing lost.** Rich text, images and files come back in every format the app offered, and you choose whether text pastes formatted or plain.
- **Find anything.** Type to search, flip through pages, pin favorites, delete what you don't need. Your history survives reboots, and what you copied stays available after the app you copied it from closes.
- **Looks the way you want.** Every color and size is easy to change with regular CSS.
- **Fast and light.** Small pastes take under a millisecond, the background service that keeps your history uses under 1 MB of its own memory and never wakes up while idle, and a copy stays available from a background process using 1 MB of its own memory, even for 100 MB of data. All measured with a script you can run yourself ([benchmarks](BENCHMARKS.md)).
- **Works from the command line too.** Copy and paste tools for your scripts and terminal.

### Make it yours with CSS

<p align="center">
  <img src="docs/demos/screenshot-dark.png" alt="The clipleaf popup with a dark style" width="380">
  <img src="docs/demos/screenshot-light.png" alt="The clipleaf popup with the default light style" width="380">
</p>

### Search your whole history

<p align="center">
  <img src="docs/demos/search.gif" alt="Searching the clipboard history" width="450">
</p>

### Choose what gets pasted

Apps often put several formats on the clipboard at once: rich and plain text, an image and its HTML, files and their paths. clipleaf keeps them all, and a key press picks which one gets pasted. *(Opt-in: `type_switcher = true`, see [Configuration](docs/CONFIGURATION.md#clipleaf-default-gui-popup).)*

<p align="center">
  <img src="docs/demos/type-switch.gif" alt="The same entry pasted into a document twice: formatted, then as plain text after pressing the left arrow key" width="900">
</p>

### Auto-paste, terminals included

Pick an entry and press Enter: clipleaf pastes it into the app you were using, with the key combination that app expects. *(Details and limits: [Auto-paste](docs/CONFIGURATION.md#auto-paste).)*

<p align="center">
  <img src="docs/demos/terminal-paste.gif" alt="A command copied in the browser is picked from the clipleaf popup and appears at a terminal prompt" width="900">
</p>

## What's included

clipleaf is a set of small programs:

| Program | What it does |
| --- | --- |
| `clipleafd` | The history service: runs in the background, records what you copy and keeps your history |
| `clipleaf-default-gui` | The popup that shows your history |
| `clipleaf-default-gui-ctl` | Opens and closes the popup; bind a key to it |
| `clipleaf-copy`, `clipleaf-paste` | Copy and paste from the command line and scripts; they work without the others |

## Quick start

**1. Install clipleaf:** see [Installation](#installation).

**2. Start the history service** with your session. It's `clipleafd`, the background program that records what you copy, so it must run for clipleaf to remember anything. There are two ways to set it up: 1. as a systemd service, or 2. with your compositor's autostart.

<details>
<summary><b>1. systemd</b></summary>

For a compositor that starts `graphical-session.target`: Hyprland, KDE Plasma, niri with `niri-session`, sway with sway-systemd or uwsm.

```sh
mkdir -p ~/.config/systemd/user
sed "s|/usr/bin/clipleafd|$HOME/.local/bin/clipleafd|" dist/systemd/clipleafd.service > ~/.config/systemd/user/clipleafd.service
systemctl --user daemon-reload && systemctl --user enable --now clipleafd
```

</details>

<details>
<summary><b>2. Your compositor's autostart</b></summary>

Hyprland:

```ini
exec-once = clipleafd
```

or in a Lua config:

```lua
hl.on("hyprland.start", function() hl.exec_cmd("clipleafd") end)
```

sway:

```
exec clipleafd
```

niri:

```kdl
spawn-at-startup "clipleafd"
```

Anything else: run it once when your session starts:

```sh
clipleafd
```

</details>

More details in [Configuration](docs/CONFIGURATION.md#clipleafd-history-service).

**3. Bind a key to the popup.** `clipleaf-default-gui-ctl toggle` opens the popup, or closes it if it's open:

| Compositor | Config line |
| --- | --- |
| Hyprland | `bind = SUPER, V, exec, clipleaf-default-gui-ctl toggle` |
| sway | `bindsym $mod+v exec clipleaf-default-gui-ctl toggle` |
| niri | `Mod+V { spawn "clipleaf-default-gui-ctl" "toggle"; }` (in the `binds` block) |

That's it: copy something, press the key, pick an entry.

**4. Optional: make the first open instant too.** The key starts the popup if it isn't running, and once started it stays in the background, so only the very first open waits for it to start. Starting it hidden with your session removes that wait:

- **Hyprland:**

  ```ini
  exec-once = clipleaf-default-gui
  ```

  or in a Lua config:

  ```lua
  hl.on("hyprland.start", function() hl.exec_cmd("clipleaf-default-gui") end)
  ```

- **sway:**

  ```
  exec clipleaf-default-gui
  ```

- **niri:**

  ```kdl
  spawn-at-startup "clipleaf-default-gui"
  ```

- **Anything else:** run it once when your session starts:

  ```sh
  clipleaf-default-gui
  ```

## Installation

Distro packages are on the way. Until then, build from source: you need a recent Rust toolchain and the GTK 4 and gtk4-layer-shell development files ([versions](#requirements)). This installs all the programs into `~/.local/bin`; make sure it's on your `PATH`:

```sh
git clone https://github.com/genogenov/clipleaf && cd clipleaf
cargo build --release -p clipleafd -p clipleaf-copy -p clipleaf-paste -p clipleaf-default-gui
install -Dm755 -t ~/.local/bin target/release/{clipleafd,clipleaf-copy,clipleaf-paste,clipleaf-default-gui,clipleaf-default-gui-ctl}
```

## Requirements

| Compositor | Clipboard history | Auto-paste |
| --- | :---: | :---: |
| Hyprland | ✅ | ✅ |
| sway | ✅ | ✅ |
| niri | ✅ | ✅ |
| river | ✅ | ✅ |
| Wayfire | ✅ | ✅ |
| labwc | ✅ | ✅ |
| COSMIC | ✅ | ⚠️ everywhere except terminals ([why](docs/CONFIGURATION.md#auto-paste)) |
| KDE Plasma | ✅ | ❌ picks go on the clipboard, paste them yourself |
| GNOME | ❌ | ❌ |

clipleaf needs a compositor with a data-control protocol: `ext_data_control_manager_v1` (Hyprland, sway 1.11+, COSMIC, KDE Plasma and others) or its wlroots predecessor `zwlr_data_control_manager_v1` (river, Wayfire, older sway). The primary selection needs version 2 of the latter, which wlroots has had since 0.12. GNOME has neither. Auto-paste needs `zwp_virtual_keyboard_manager_v1`; see [Auto-paste](docs/CONFIGURATION.md#auto-paste) for the details and limits.

Dependencies:

- The command-line tools (`clipleaf-copy`, `clipleaf-paste`) and the history service (`clipleafd`) need no libraries beyond the base system at runtime, and Rust ≥ 1.88 to build.
- The popup, `clipleaf-default-gui`, also needs GTK ≥ 4.18 and gtk4-layer-shell ≥ 1.0.4, and Rust ≥ 1.93 to build. Arch and Debian 13 have them (both checked in CI); Debian 12 and Ubuntu 24.04 are too old.
- systemd is optional: the [quick start](#quick-start) can use it to start the history service, but any way of starting it at login works.

## Documentation

- [Configuration](docs/CONFIGURATION.md): the history service, the popup and auto-paste
- [Styling](crates/gui/STYLING.md): the CSS classes, states and color variables of the popup
- [Command line](docs/CLI.md): the copy and paste tools, `clipleaf-copy` and `clipleaf-paste`
- [Benchmarks](BENCHMARKS.md): how fast it is, and how to measure it yourself
- [Architecture](docs/ARCHITECTURE.md): the components, the tech stack and the engineering choices behind them
- [Control protocol](crates/ipc/PROTOCOL.md): build your own UI or script on top of the history service

## Styling

See [Styling](crates/gui/STYLING.md) for the popup's CSS classes, states and color variables.

## IPC protocol

See [IPC protocol](crates/ipc/PROTOCOL.md) to build your own UI or scripts on top of the history service.

## How it works

For a detailed explanation, see [Architecture](docs/ARCHITECTURE.md).

- **Its own Wayland client**: written in Rust, speaking the wire protocol directly, with no libwayland. The core library, `copy` and `paste` have zero dependencies, and `unsafe` is limited to a small, documented FFI module.
- **Zero-copy transfers**: large copies are moved with `splice`, so the data never passes through clipleaf's memory, and the process that keeps a copy available uses about 1 MB of its own memory, whatever its size; large data waits in a temporary file.
- **A history service that never blocks**: one `poll` loop owns the Wayland connection, while fetching, storage, thumbnails and pastes run on their own threads. A slow or stuck app delays only its own entry, and when idle the service doesn't wake up at all.
- **Its own storage**: an in-memory index backed by a checksummed write-ahead log and payload files, instead of a database.
- **Auto-paste with standard protocols only**: a virtual keyboard using the compositor's own keymap, with no compositor-specific code.
- **Every architecture**: CI tests x86_64 and aarch64 and type-checks 8 more targets, from i686 to big-endian s390x and sparc64.

## Roadmap

See [Roadmap](ROADMAP.md).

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

Inspired by [wl-clipboard](https://github.com/bugaevc/wl-clipboard).
