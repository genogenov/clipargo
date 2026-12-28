# clipargo

**All-in-one clipboard manager for Linux on Wayland.**

GTK4 popup, persistent history and command-line tools, with configurable look and behavior. Auto-paste that works even in terminals. Stores multiple data formats per copy. IPC protocol for extending it with your own scripts and UI.

[![CI](https://github.com/genogenov/clipargo/actions/workflows/ci.yml/badge.svg)](https://github.com/genogenov/clipargo/actions/workflows/ci.yml)
[![License: MIT or Apache-2.0](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-blue)](#license)

[Quick start](#quick-start) · [Configuration](docs/CONFIGURATION.md) · [Command line](docs/CLI.md) · [Benchmarks](BENCHMARKS.md) · [Architecture](docs/ARCHITECTURE.md) · [More docs](#documentation)

<p align="center">
  <img src="docs/demos/rich-text.gif" alt="Copy text, a link and an image, then paste them back from the clipargo popup" width="900">
</p>

- **Your clipboard history, one shortcut away.** It pops up where you want it, at your mouse or in the middle of the screen: pick an entry and it's pasted into the app you were using, even a terminal.
- **Nothing gets lost.** Formatted text, images and files paste back with their formatting.
- **Ridiculously fast.** The popup opens in about 7 ms, faster than a 60 Hz screen redraws, and copying and pasting adapt how they move data, so they stay fast at any size ([benchmarks](BENCHMARKS.md)). When you're not copying, it uses no CPU at all.

## Everything you need, in one package

- **Auto-paste that just works.** Pick an entry and it's pasted straight into the app you were using. clipargo handles the details: browsers, apps like VS Code, and terminals, which need a different key combination. It types with your keyboard layout and needs no delays tuned; layouts that move the V key, such as Dvorak, need one setting.
- **Multiple formats kept.** clipargo keeps the plain text, the HTML or Markdown, the image and the file list of every copy, and you choose whether text pastes formatted or plain.
- **Find anything.** Type to search, flip through pages, pin favorites, delete what you don't need. Your history survives reboots, and what you copied stays available after the app you copied it from closes.
- **Looks the way you want.** Colors, fonts and spacing are plain GTK CSS, and row sizes are settings.
- **Fast and light.** The background service that keeps your history uses under 1 MB of its own memory and never wakes up while idle, and a copy stays available from a background process using 1 MB of its own memory, even for 100 MB of data. All measured with a script you can run yourself ([benchmarks](BENCHMARKS.md)).
- **Works from the command line too.** Copy and paste tools for your scripts and terminal.

### Make it yours with CSS

<p align="center">
  <img src="docs/demos/screenshot-dark.png" alt="The clipargo popup with a dark style" width="380">
  <img src="docs/demos/screenshot-light.png" alt="The clipargo popup with the default light style" width="380">
</p>

### Search your whole history

<p align="center">
  <img src="docs/demos/search.gif" alt="Searching the clipboard history" width="450">
</p>

### Choose what gets pasted

Apps often put several formats on the clipboard at once: rich and plain text, an image and its HTML, files and their paths. clipargo keeps them all, and a key press picks which one gets pasted. *(Opt-in: `type_switcher = true`, see [Configuration](docs/CONFIGURATION.md#clipargo-default-gui-popup).)*

<p align="center">
  <img src="docs/demos/type-switch.gif" alt="The same entry pasted into a document twice: formatted, then as plain text after pressing the left arrow key" width="900">
</p>

### Auto-paste, terminals included

Pick an entry and press Enter: clipargo pastes it into the app you were using, with the key combination that app expects. *(Details and limits: [Auto-paste](docs/CONFIGURATION.md#auto-paste).)*

<p align="center">
  <img src="docs/demos/terminal-paste.gif" alt="A command copied in the browser is picked from the clipargo popup and appears at a terminal prompt" width="900">
</p>

## What's included

clipargo is a set of small programs:

| Program | What it does |
| --- | --- |
| `clipargod` | The history service: runs in the background, records what you copy and keeps your history |
| `clipargo-default-gui` | The popup that shows your history |
| `clipargo-default-gui-ctl` | Opens and closes the popup; bind a key to it |
| `clipargo-copy`, `clipargo-paste` | Copy and paste from the command line and scripts; they work without the others |

## Installation

### Arch Linux

From the AUR, with an AUR helper such as yay:

```sh
yay -S clipargo-bin    # prebuilt binaries, the command-line tools included
```

Or built from source:

```sh
yay -S clipargo
yay -S clipargo-cli    # optional: the command-line tools clipargo-copy and clipargo-paste
```

### Fedora

For Fedora 44, 45 and Rawhide, on x86_64 and aarch64, from [COPR](https://copr.fedorainfracloud.org/coprs/ggenov/clipargo/):

```sh
sudo dnf copr enable ggenov/clipargo
sudo dnf install clipargo
```

Only want the command-line tools? `sudo dnf install clipargo-cli` installs just `clipargo-copy` and `clipargo-paste`.

### Debian-based distros (Ubuntu, Pop!_OS, Raspberry Pi OS, Linux Mint, ...)

For Debian 13+, Ubuntu 26.04+ and distros based on them, on x86_64 and aarch64.

<details>
<summary><b>From the custom repository (updates supported)</b></summary>

Add the repository on the [openSUSE Build Service](https://build.opensuse.org/project/show/home:ggenov:clipargo) once, and updates come with your system's:

```sh
repo=https://download.opensuse.org/repositories/home:/ggenov:/clipargo/Debian_13    # Ubuntu-based: .../xUbuntu_26.04
sudo apt install curl
sudo curl -fsSL -o /etc/apt/keyrings/clipargo.asc "$repo/Release.key"
echo "deb [signed-by=/etc/apt/keyrings/clipargo.asc] $repo/ /" | sudo tee /etc/apt/sources.list.d/clipargo.list
sudo apt update
sudo apt install clipargo
```

Only want the command-line tools? `sudo apt install clipargo-cli` installs just `clipargo-copy` and `clipargo-paste`.

</details>

<details>
<summary><b>From the latest release .deb</b></summary>

Download `clipargo` and, for the command-line tools, `clipargo-cli` for your machine (amd64 or arm64) from the [latest release](https://github.com/genogenov/clipargo/releases/latest), then install them:

```sh
sudo apt install ./clipargo*.deb
```

To update, install the files of a newer release the same way.

</details>

### openSUSE

For Tumbleweed, from the [openSUSE Build Service](https://build.opensuse.org/project/show/home:ggenov:clipargo):

```sh
sudo zypper addrepo --refresh https://download.opensuse.org/repositories/home:/ggenov:/clipargo/openSUSE_Tumbleweed/home:ggenov:clipargo.repo    # aarch64: openSUSE_Factory_ARM instead of openSUSE_Tumbleweed
sudo zypper refresh
sudo zypper install clipargo
```

Only want the command-line tools? `sudo zypper install clipargo-cli` installs just `clipargo-copy` and `clipargo-paste`.

### NixOS and Nix

From this repository's flake, on x86_64 and aarch64 ([flakes enabled](https://wiki.nixos.org/wiki/Flakes)):

```sh
nix profile install github:genogenov/clipargo
```

Only want the command-line tools? `nix profile install github:genogenov/clipargo#clipargo-cli` installs just `clipargo-copy` and `clipargo-paste`. Install one or the other: `clipargo` already includes them.

On NixOS, add the flake's `clipargo` package to `environment.systemPackages` instead; for the systemd service ([Quick start](#quick-start)), add it to `systemd.packages` too.

### Other distros

Use the prebuilt binaries or build from source.

### Prebuilt binaries

<details>
<summary>For any distro with glibc ≥ 2.34, on x86_64 and aarch64</summary>

Each [release](https://github.com/genogenov/clipargo/releases/latest) has a tarball for x86_64 and one for aarch64, for any distro with glibc ≥ 2.34. The popup also needs GTK ≥ 4.18 and gtk4-layer-shell ≥ 1.0.4 installed ([details](#requirements)).

Download the tarball for your machine from the release, then unpack it and install it into `/usr/local`:

```sh
tar xf clipargo-*-x86_64-linux.tar.gz && cd clipargo-*-x86_64-linux    # aarch64: clipargo-*-aarch64-linux
sudo install -Dm755 -t /usr/local/bin clipargod clipargo-copy clipargo-paste clipargo-default-gui clipargo-default-gui-ctl
sudo install -Dm644 -t /usr/local/lib/systemd/user clipargod.service
```

To update, install a newer release's tarball the same way, then restart both programs. The files are where a build from source puts them, so the restart and uninstall steps under "Update or uninstall" below apply as they are.

</details>

### Build and install from source

<details>
<summary>With Rust ≥ 1.93 and the GTK development files</summary>

**1. Install the build dependencies:** Rust ≥ 1.93, a C compiler, pkg-config, git, and the development files of GTK ≥ 4.18 and gtk4-layer-shell ≥ 1.0.4 ([details](#requirements)).

Arch:

```sh
sudo pacman -S --needed git rust pkgconf gtk4 gtk4-layer-shell
```

Debian 13: its own Rust (1.85) is too old, so this installs Rust through rustup:

```sh
sudo apt install build-essential pkg-config git libgtk-4-dev libgtk4-layer-shell-dev rustup
rustup default stable
```

Other distros: the same packages under their names there, and Rust from [rustup](https://rustup.rs) if the distro's is older than 1.93.

**2. Build and install.** This puts the programs into `/usr/local/bin` and the systemd service into `/usr/local/lib/systemd/user`:

```sh
git clone https://github.com/genogenov/clipargo && cd clipargo
cargo build --release -p clipargod -p clipargo-copy -p clipargo-paste -p clipargo-default-gui
sudo install -Dm755 -t /usr/local/bin target/release/{clipargod,clipargo-copy,clipargo-paste,clipargo-default-gui,clipargo-default-gui-ctl}
sudo install -Dm644 -t /usr/local/lib/systemd/user dist/systemd/clipargod.service
```

<details>
<summary><b>Update or uninstall</b></summary>

To update, go to the `clipargo` folder you cloned, pull, then build and install again as above, and restart both programs:

```sh
git pull
# the cargo build and the two sudo install lines from step 2
systemctl --user daemon-reload
systemctl --user restart clipargod   # or restart it the way you started it
clipargo-default-gui-ctl quit        # the popup starts again on the next key press
```

To uninstall:

```sh
systemctl --user disable --now clipargod
clipargo-default-gui-ctl quit
sudo rm /usr/local/bin/{clipargod,clipargo-copy,clipargo-paste,clipargo-default-gui,clipargo-default-gui-ctl} /usr/local/lib/systemd/user/clipargod.service
```

Also remove the lines you added to your compositor's config: the key binding, and any `clipargod` or `clipargo-default-gui` autostart lines. This keeps your history (`~/.local/state/clipargo`) and settings (`~/.config/clipargo`): delete those folders too to remove everything.

</details>

</details>

## Quick start

**1. Install clipargo:** see [Installation](#installation).

**2. Start the history service** with your session. It's `clipargod`, the background program that records what you copy, so it must run for clipargo to remember anything. There are two ways to set it up: 1. as a systemd service, or 2. with your compositor's autostart.

<details>
<summary><b>1. systemd</b></summary>

For a compositor that starts `graphical-session.target`, such as Hyprland, KDE Plasma, COSMIC, niri with `niri-session` or sway with uwsm ([others](docs/CONFIGURATION.md#clipargod-history-service)):

```sh
systemctl --user enable --now clipargod
```

</details>

<details>
<summary><b>2. Your compositor's autostart</b></summary>

Hyprland:

```lua
hl.on("hyprland.start", function() hl.exec_cmd("clipargod") end)
```

sway:

```
exec clipargod
```

niri:

```kdl
spawn-at-startup "clipargod"
```

Anything else: run it once when your session starts:

```sh
clipargod
```

</details>

More details in [Configuration](docs/CONFIGURATION.md#clipargod-history-service).

**3. Bind a key to the popup.** `clipargo-default-gui-ctl toggle` opens the popup, or closes it if it's open. These examples use Super+V, but any key you like works:

| Compositor | Config line |
| --- | --- |
| Hyprland | `hl.bind("SUPER + V", hl.dsp.exec_cmd("clipargo-default-gui-ctl toggle"))` |
| sway | `bindsym --to-code --no-warn $mod+v exec clipargo-default-gui-ctl toggle` (`--to-code`: works while a second keyboard layout is active, too; `--no-warn`: sway's default config binds $mod+v too) |
| niri | `Mod+V { spawn "clipargo-default-gui-ctl" "toggle"; }` in `binds`, replacing niri's default `Mod+V` line |

Other compositors: see [Configuration](docs/CONFIGURATION.md#clipargo-default-gui-popup).

That's it: copy something, press the key, pick an entry. In the popup:

| Key | Action |
| --- | --- |
| ↑ ↓ | Move between entries (Page Up and Page Down jump further) |
| Enter | Pick the entry: it goes on the clipboard and is pasted into your app (auto-paste is on by default) |
| Ctrl+P | Pin or unpin the entry |
| Delete | Delete the entry (Shift+Delete when the search text has the cursor inside it) |
| Ctrl+Shift+Delete | Clear the history, except pinned entries (press it again to confirm) |
| Ctrl+Page Up, Ctrl+Page Down | Previous or next page |
| Esc | Clear the search; with no search text, close the popup |
| Any other key | Types into the search, which filters the history as you type |

**4. Optional: make the first open instant too.** The bound key starts the popup if it isn't running, and once started it stays in the background. The first start warms up the GUI, and is slower. Starting it hidden with your session eliminates that:

- **Hyprland:**

  ```lua
  hl.on("hyprland.start", function() hl.exec_cmd("clipargo-default-gui") end)
  ```

- **sway:**

  ```
  exec clipargo-default-gui
  ```

- **niri:**

  ```kdl
  spawn-at-startup "clipargo-default-gui"
  ```

- **Anything else:** run it once when your session starts:

  ```sh
  clipargo-default-gui
  ```

**5. Optional: make it yours.** Everything works without a config file. To change how it looks or behaves, see [Configuration](docs/CONFIGURATION.md) for the settings and [Styling](docs/STYLING.md) for colors, fonts and spacing.

## Requirements

Linux with a Wayland compositor. clipargo uses Linux kernel features directly.

| Compositor | Clipboard history | Auto-paste |
| --- | :---: | :---: |
| Hyprland | ✅ | ✅ |
| sway | ✅ | ✅ |
| niri | ✅ | ✅ |
| river | ✅ | ✅ |
| Wayfire | ✅ | ✅ |
| labwc | ✅ | ✅ |
| COSMIC | ✅ | ⚠️ **Only with the manual setting `paste.delay_ms = 200`** ([why](docs/CONFIGURATION.md#auto-paste)) |
| KDE Plasma | ✅ | ❌ picks go on the clipboard, paste them yourself |
| GNOME | ❌ | ❌ |

clipargo needs a compositor with a data-control protocol: `ext_data_control_manager_v1` or its wlroots predecessor `zwlr_data_control_manager_v1`. The primary selection needs version 2 of the latter. GNOME has neither. Auto-paste needs `zwp_virtual_keyboard_manager_v1`; see [Auto-paste](docs/CONFIGURATION.md#auto-paste) for the details and limits.

Dependencies:

- Building any of them needs Rust ≥ 1.93.
- The command-line tools (`clipargo-copy`, `clipargo-paste`) and the history service (`clipargod`) need no libraries beyond the base system at runtime.
- The popup, `clipargo-default-gui`, also needs GTK ≥ 4.18 and gtk4-layer-shell ≥ 1.0.4. Arch and Debian 13 have them (both checked in CI, Debian with Rust from rustup, since its own is 1.85); Debian 12 and Ubuntu 24.04 are too old.
- systemd is optional: the [quick start](#quick-start) can use it to start the history service, but any way of starting it at login works.

## Documentation

- [Configuration](docs/CONFIGURATION.md): the history service, the popup and auto-paste
- [Styling](docs/STYLING.md): the popup's CSS classes, states and color variables
- [Command line](docs/CLI.md): the copy and paste tools, `clipargo-copy` and `clipargo-paste`
- [IPC protocol](docs/PROTOCOL.md): build your own UI or scripts on top of the history service
- [Benchmarks](BENCHMARKS.md): how fast it is, and how to measure it yourself
- [Architecture](docs/ARCHITECTURE.md): the components, the tech stack and the engineering choices behind them

## How it works

For a detailed explanation, see [Architecture](docs/ARCHITECTURE.md).

- **Its own Wayland client**: written in Rust, speaking the wire protocol directly, with no libwayland. The core library, `copy` and `paste` have zero dependencies.
- **Zero-copy serving**: pastes of large data are served with `splice`, so the bytes never pass through the memory of the program serving them; the history service reads each copy once, to checksum and store it. The process that keeps a copy available uses about 1 MB of its own memory, whatever its size; large data waits in a temporary file.
- **A history service that never blocks**: one `poll` loop owns the Wayland connection, while fetching, storage, thumbnails and pastes run on their own threads. A slow or stuck app delays only its own entry, and when idle the service doesn't wake up at all.
- **Its own storage**: an in-memory index backed by a checksummed write-ahead log and payload files, instead of a database.
- **Auto-paste with standard protocols only**: a virtual keyboard using the compositor's own keymap, with no compositor-specific code.
- **Every architecture**: CI tests x86_64 and aarch64 and type-checks 8 more targets, from i686 to big-endian s390x and sparc64.

## Roadmap

See [Roadmap](docs/ROADMAP.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

If clipargo is useful in your project, a mention and a link back to this
repository are appreciated (not required).

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.

This software is based in part on the work of the Independent JPEG Group:
thumbnail encoding uses `jpeg-encoder`, which includes IJG-derived code.

Inspired by [wl-clipboard](https://github.com/bugaevc/wl-clipboard).
