## [0.1.3] - 2026-12-28
New packages for Debian, Ubuntu and openSUSE. No changes to the programs themselves.

### 📚 Documentation

- Fedora install instructions ([#10](https://github.com/genogenov/clipargo/pull/10))
- Add AUR install instructions in Readme ([#15](https://github.com/genogenov/clipargo/pull/15))
- Update Readme and configuration instructions for installation and configuration ([#16](https://github.com/genogenov/clipargo/pull/16))
- Install clarification for AUR -cli package ([#17](https://github.com/genogenov/clipargo/pull/17))

### 🧪 Testing

- Fix flaky tests - wait for the serve workers before filling the queue ([#12](https://github.com/genogenov/clipargo/pull/12))

### ⚙️ Miscellaneous Tasks

- *(doc)* Update readme tagline ([#13](https://github.com/genogenov/clipargo/pull/13))
- Add AUR packaging ([#14](https://github.com/genogenov/clipargo/pull/14))
- Add Nix flake packaging ([#18](https://github.com/genogenov/clipargo/pull/18))
- Add source+vendor deps archive; add OBS packaging; adjust Fedora to use the vendored archive ([#19](https://github.com/genogenov/clipargo/pull/19))
## [0.1.2] - 2026-12-10

### 📚 Documentation

- Update Readme;move Roadmap to docs/ ([#6](https://github.com/genogenov/clipargo/pull/6))

### 🧪 Testing

- Fix flaky tests - wait for IPC event before assuming change is done ([#8](https://github.com/genogenov/clipargo/pull/8))

### ⚙️ Miscellaneous Tasks

- Change release license generation to txt; add Fedora packaging machinery ([#7](https://github.com/genogenov/clipargo/pull/7))

## [0.1.1] - 2026-12-08

First release of clipargo! 🎉

- Clipboard history that survives reboots
- Text, rich text, images and files
- Popup with search, pins, delete and CSS styling
- Auto-paste, terminals included
- Command-line copy and paste
- daemon
- IPC protocol for daemon <-> GUI
- configuration files support
