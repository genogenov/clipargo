# Todo

- History daemon `clipleafd`
  - Case-insensitive search over the full content of every entry, file names included
  - More settings: a per-entry size limit, image type preferences, extra fetched types, BLAKE3 hashing, preview length
  - Restart into a changed `config.toml` on its own, without `systemctl --user reload`
  - Password manager copies: keep them in memory only, with an expiry, masked in the UIs
  - Larger histories (tens of thousands of entries) need a leaner in-memory index
  - Thumbnails made in a separate helper process with kernel memory and time limits, so a bad image can't take the daemon down
  - WebP thumbnails
  - Tests and benchmarks: copy-to-recorded time, pastes served by the daemon, memory
- GUI `clipleaf-default-gui`
  - Open centered or at the mouse pointer
  - Daemon status (entry count, history limit) in the pop-up
  - Restart into a changed `config.toml` on its own
  - Live reload of `style.css` (re-measure the pages row height, taken at realize)
  - Large preview of the original image
  - Switch between an entry's types (for example the text and the image of a browser copy, or the paths and the file list) and restore only the one shown
- TUI
  - Runs in any terminal, started from a keybinding; the user's window rules decide whether it floats
  - Search, pin, delete and restore entries, then paste into the focused app (Ctrl+Shift+V in terminals)
  - Text, image and file entries
  - The copy and paste options that make sense: primary selection, paste as plain text, pick a MIME type
  - A few styling options in TOML
- `clipleafctl`
  - Control the daemon from scripts: status, list, search, print, restore, pin, delete and clear entries
  - `clipleafctl start [--include-gui]`: start the daemon if it isn't running and warm up the GUI, one line for an autostart
  - Output for dmenu-style pickers like fuzzel, rofi and wofi
- `copy`
  - `--file`: copy files the way a file manager does, so they paste into Nautilus, Dolphin or an upload dialog
  - MIME type inferred from the input
  - Several pastes at once
- Multiple seats: `--seat` for `copy` and `paste`, `seat` in the daemon and GUI configs (the first seat by default)
- Trim the public API of `clipleaf-core` to what the tools use
- Configuration reference: every daemon and GUI setting, its range and why, in its own file
- Packaging for the major distros

## Nice to have

- Older compositors: fallback to `zwlr_data_control_manager_v1` (river, Wayfire, sway before 1.11)
- Search: full case folding, so "strasse" finds "Straße" and "file" finds "ﬁle" (ligatures from PDFs)
- Clipboard syncing across devices
- `clipleafctl --json` output for scripts
- `paste -t text`: the best text type
- `paste -t image`: the first offered type with that prefix, like `wl-paste`
- `paste > shot.png`: pick the MIME type from the output file name
