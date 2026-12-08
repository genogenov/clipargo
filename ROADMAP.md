# Roadmap

- History service `clipargod`
  - Search the full content of every entry, not only its preview (`inline_max_bytes`)
  - More settings: a per-entry size limit, image type preferences, extra fetched types, BLAKE3 hashing, a preview length separate from `inline_max_bytes`
  - Restart into a changed `config.toml` on its own, without `systemctl --user reload`
  - Password manager copies (with `record_passwords`): an option to keep them in memory only, with an expiry
  - Larger histories (tens of thousands of entries) need a leaner in-memory index
  - Thumbnails made in a separate helper process with kernel memory and time limits, so a bad image can't take the history service down
  - WebP thumbnails
  - Restore to the primary selection, and a status request, over the IPC protocol
  - Benchmarks: the time from a copy until it is recorded
  - Consider an xkb keymap parser, so auto-paste finds the V key in any layout and Dvorak, bépo or Workman need no `paste.v_keycode`
- Popup `clipargo-default-gui`
  - The history limit and the history service's state in the popup
  - Restart into a changed `config.toml` on its own
  - Live reload of `style.css`
  - Large preview of the original image
  - Auto-paste on COSMIC without `paste.delay_ms`: send the paste once the popup has really lost the keyboard
- TUI
  - Runs in any terminal, started from a keybinding; the user's window rules decide whether it floats
  - Search, pin, delete and restore entries, then paste into the focused app (Ctrl+Shift+V in terminals)
  - Text, image and file entries
  - The copy and paste options that make sense: primary selection, paste as plain text, pick a MIME type
  - A few styling options in TOML
- `clipargoctl`
  - Control the history service from scripts: status, list, search, print, restore, pin, delete and clear entries
  - Output for dmenu-style pickers like fuzzel, rofi and wofi
- `copy`
  - `--file`: copy files the way a file manager does, so they paste into Nautilus, Dolphin or an upload dialog
  - MIME type inferred from the input
  - Several pastes at once
- Multiple seats: `--seat` for `copy` and `paste`, `seat` in the history service and popup configs (the first seat by default)
- Packaging for the major distros

## Nice to have

- Search: full case folding, so "strasse" finds "Straße" and "file" finds "ﬁle" (ligatures from PDFs)
- Clipboard syncing across devices
- `clipargoctl --json` output for scripts
- `paste -t text`: the best text type
- `paste -t image`: the first offered type with that prefix
- `paste > shot.png`: pick the MIME type from the output file name
