# Architecture

How clipleaf is built: the components, how a copy travels through them, and the engineering choices behind each part, with the reasons for them.

- [Components](#components)
- [Tech stack](#tech-stack)
- [The Wayland layer](#the-wayland-layer-clipleaf-core)
- [Copy and paste](#copy-and-paste)
- [The history service](#the-history-service-clipleafd)
- [The popup](#the-popup-clipleaf-default-gui)
- [Robustness](#robustness)
- [Testing](#testing)

## Components

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="diagrams/components-dark.svg">
  <img src="diagrams/components-light.svg" alt="clipleaf-copy, clipleaf-paste, the popup and clipleafd each talk to the Wayland compositor. Your key binding runs clipleaf-default-gui-ctl, which shows the popup. The popup talks to clipleafd over an IPC socket, and clipleafd keeps the history on disk." width="900">
</picture>

The green parts are clipleaf. Every component talks to the compositor on its own Wayland connection; they share no state except through the compositor and the daemon's IPC socket.

| Crate | Binary | What it does |
| --- | --- | --- |
| `crates/core` (`clipleaf-core`) | | The Wayland client: socket and fd passing, message reader and writer, object routing, the clipboard, keyboard and pointer sessions, `splice`-based serving. Zero dependencies. |
| `crates/copy` | `clipleaf-copy` | Copies stdin, arguments or files to the clipboard. |
| `crates/paste` | `clipleaf-paste` | Pastes the clipboard to stdout, or lists its types. |
| `crates/daemon` | `clipleafd` | Records every copy, stores the history, restores entries and auto-pastes them. |
| `crates/ipc` (`clipleaf-ipc`) | | The daemon's control protocol: framing, messages, a blocking client, search. |
| `crates/gui` | `clipleaf-default-gui`, `clipleaf-default-gui-ctl` | The popup and the command your key binding runs. |
| `crates/tests-common` | | Test only: a Wayland test compositor and process helpers. |
| `bench/` | | `bench.sh`, the benchmark behind [BENCHMARKS.md](../BENCHMARKS.md). |

## Tech stack

| Layer | Choice |
| --- | --- |
| Language | Rust 2024 edition, stable toolchain |
| Wayland | Own client in `clipleaf-core`, hand-written `extern "C"` bindings, `std` only, see [below](#the-wayland-layer-clipleaf-core) |
| Protocols | `ext-data-control-v1` (with `zwlr-data-control-v1` fallback), `zwp-virtual-keyboard-v1`, `zwlr-foreign-toplevel-management-v1`, `zwlr-layer-shell-v1`, `wp-viewporter` |
| Storage | Own write-ahead log (WAL) + payload files, see [Storage](#storage) |
| Hashing | XXH3 (`xxhash-rust`): 128-bit for duplicates, 64-bit salted for WAL checksums |
| Images | `image` (PNG, JPEG decode), `jpeg-encoder` |
| IPC | Unix socket, 12-byte frame header, MessagePack bodies (`rmp-serde`) |
| Config | TOML (`toml`, `toml_edit` for config edit via UI) |
| Popup | GTK 4.18+ and gtk4-layer-shell (`gtk4-rs`), no libadwaita |
| Service | systemd user unit, `Type=notify` with an own `sd_notify` |

## The Wayland layer (`clipleaf-core`)

Most Wayland programs use libwayland, a C library. clipleaf speaks the wire protocol itself:

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="diagrams/wayland-layers-dark.svg">
  <img src="diagrams/wayland-layers-light.svg" alt="The layers of clipleaf-core, from the programs down to the compositor: sessions, protocol objects, router, messages, buffered stream, Unix socket." width="900">
</picture>

- **Wire format by hand.** A Wayland message is an object id, a size and an opcode, then 32-bit arguments; strings and arrays are length-prefixed and padded to 4 bytes; file descriptors travel next to the bytes as `SCM_RIGHTS` ancillary data. fds arrive with the bytes of the `sendmsg` that carried them, which need not line up with message boundaries, so the reader queues them in order and hands each to the message that takes it.
- **One `sendmsg` per loop iteration.** Requests queue in the write buffer and go out in one syscall. In the daemon, writes are non-blocking: an unsent tail is kept, the loop waits for `POLLOUT`, and a full buffer means the compositor stopped reading, which ends the session with an error instead of a hang.
- **Object routing with slots.** Client-created and compositor-created ids live in separate tables; destroyed objects become `Destroyed` slots, so late events for them (normal in Wayland) are recognized and dropped, while an event for an id that was never announced is an error.
- **`unsafe` is confined** to `ffi/`: `sendmsg`, `recvmsg`, `splice`, `fork`, `fcntl`, `poll` and friends, each call with a `SAFETY` comment. Architecture constants (`O_TMPFILE`, `SOL_SOCKET`, `O_NONBLOCK`, ...) differ between architectures and are defined per target; CI type-checks 8 targets, including big-endian s390x and sparc64.
- **ext first, zwlr as fallback.** `ext_data_control_manager_v1` is the standard; its wlroots predecessor `zwlr_data_control_manager_v1` has the same opcodes and arguments, so the same objects serve both and only the bound name differs (river, Wayfire, sway before 1.11).

## Copy and paste

```mermaid
sequenceDiagram
    participant U as clipleaf-copy
    participant C as Compositor
    participant A as App that pastes
    U->>U: read stdin, up to 128 KiB in memory, beyond that an unnamed temp file
    U->>C: create data source, offer types, set selection
    C-->>U: selection confirmed by a sync round trip
    U->>U: fork, the parent exits, so the shell continues
    A->>C: receive a type with a pipe
    C->>U: send type and the pipe's write end
    U->>A: splice the temp file into the pipe
    C-->>U: cancelled when something else is copied, the child exits
```

- **Fork only after the compositor confirms.** The parent returns once the selection is really set, so `clipleaf-copy x && clipleaf-paste` always sees `x`. The child calls `setsid`, moves to `/`, and points stdio at `/dev/null`, so it survives its terminal closing and never holds a `$(clipleaf-copy x)` open.
- **Bounded memory.** Input over 128 KiB goes to an `O_TMPFILE` file (or a created and immediately unlinked one where the filesystem lacks `O_TMPFILE`). The file has no name, so nothing is left behind even if the process is killed, and the process that keeps a 100 MiB copy available stays at about 1 MiB of its own memory.
- **Where the temp file lives.** It goes to `$TMPDIR`, or `/tmp` when that isn't set. On many distributions `/tmp` is a tmpfs (Arch, Fedora, Debian 13), which keeps files in RAM and swap: there a large copy still uses memory, held by the kernel rather than by the process. On a disk-backed directory the data sits in the page cache instead, which the kernel can drop and read back when memory is short. For very large copies, point it at a disk: `clipleaf-copy --temp-dir ~/.cache < big.iso`. With `clipleafd` running, the entry is also stored in its history under `$XDG_STATE_HOME`, on disk.
- **Zero-copy serving.** A large payload is moved to the paster's pipe with `splice`: the kernel passes page references instead of copying bytes through clipleaf. It is done in two stages, file into a private pipe, then that pipe into the paster's, so the page-cache lookup of the next chunk overlaps with the paster draining the previous one (about 20% faster for 100 MiB than a direct splice, which keeps the paster's pipe locked during the lookup). Pipes are grown from 64 KiB to 1 MiB first, so each call moves more.
- **Paste** asks for one type, grows its receive pipe to 1 MiB and copies it to stdout with `std::io::copy`, which on Linux uses `splice`, `sendfile` or `copy_file_range` where the destination allows.

## The history service (`clipleafd`)

### Threads

```mermaid
flowchart LR
    wl["Main thread<br>one poll loop<br>Wayland, jobs, IPC, signals"]
    fetch["Fetch jobs<br>one thread per copy, up to 8"]
    index["Index thread<br>the only writer of the history"]
    wal["WAL thread<br>the only writer of the WAL and payload files"]
    img["Image workers x2<br>thumbnails, low priority"]
    serve["Serve workers x4<br>pastes from history"]
    ipc["IPC threads<br>a listener plus one per client"]
    snap[("Snapshot<br>immutable, shared")]

    wl -->|"start fetch"| fetch
    fetch -->|"new entry"| index
    index -->|"changes in order"| wal
    index -->|"publish"| snap
    index -->|"make thumbnail"| img
    img -->|"thumbnail done"| index
    wl -->|"paste request with fd"| serve
    ipc -->|"pin, delete, clear"| index
    ipc -->|"restore, paste"| wl
    snap -.->|"read without waiting"| ipc
    snap -.->|"read without waiting"| wl
```

- **The Wayland connection has a single owner.** Only the main thread touches it, so there is no lock around the session and no ordering problem between threads writing to one socket. The loop is one `poll` over five fds: the Wayland socket, an eventfd for finished jobs, one for IPC requests, one for signals, and the auto-paste connection. Deadlines are `poll` timeouts, so with nothing pending it sleeps in the kernel: 0 wakeups and 0 ms of CPU over 30 s idle ([measured](../BENCHMARKS.md)).
- **The main thread never blocks.** It does no file I/O and no decoding; anything slow becomes a job on another thread, which signals the main thread through an eventfd when done.
- **One writer per piece of state.** The index thread is the only writer of the in-memory history, and the WAL thread the only writer of the files. After each change, the index publishes an immutable snapshot (`Arc` swapped under a short `Mutex`), which readers clone and use without waiting: an IPC `List` never stalls the recording.
- **Threads and `poll` instead of async or epoll:** the loop has five fds, where `poll` costs the same as epoll and needs no extra fd; IPC clients are a handful, so a thread per connection with blocking I/O is simpler than a runtime and adds no dependency.

### Recording a copy

```mermaid
sequenceDiagram
    participant A as App
    participant C as Compositor
    participant M as Main thread
    participant F as Fetch job
    participant I as Index thread
    participant L as WAL thread
    A->>C: set selection
    C->>M: data offer with its types, then selection
    M->>M: pick the types to keep
    M->>M: one pipe per type
    M->>C: receive request per type with the pipe's write end, all in one sendmsg
    C->>A: send request per type with the same write end
    M->>F: start the job with the read ends
    A-->>F: the data, written into every pipe
    F->>F: hash each type, small ones in memory, large ones to payload files
    F->>I: entry
    I->>I: duplicate? move it to the top. Otherwise insert and evict the oldest
    I->>L: append the change to the WAL
    I-->>M: published, the selection now points at the entry
```

- **Types, chosen once at offer time:** the best plain text, rich text (HTML or Markdown) next to it, the best image, and every file-list type (each file manager reads a different one). Other app-private types aren't kept, which keeps the history small; MIME names are validated and capped, and copies a password manager marks as secret (`x-kde-passwordManagerHint`) are skipped without being read, unless `record_passwords` is on. Then they are recorded like any copy, with the marker kept so a restore offers them as secret again.
- **All pipes requested at once,** one per type, and read in whatever order the app answers. A slow or stuck app only delays its own entry: each transfer has an idle timeout, and up to 8 fetches run at once, the oldest cancelled when a ninth starts.
- **Never partial.** An entry is stored only if every type completed; a timeout or read error on any type discards the whole entry.
- **Duplicates** are found by XXH3-128 hash and size per type: an identical copy moves the existing entry to the top instead of storing it again.

### Storage

The index lives in memory, but only as a preview of each entry, its thumbnail and some metadata; the disk holds a write-ahead log (WAL), `wal.log`, and payload files under `$XDG_STATE_HOME/clipleaf` (directories `0700`, files `0600`).

- **Small types inline, large ones in files.** A type up to 5 KiB is stored in its WAL record. A larger one goes to `payloads/<id>.<n>` and keeps a head in memory: the first 5 KiB of text, or a thumbnail for an image. The history service stays at 0.7 MiB of its own memory with 100 entries, and serving a 100 MiB entry doesn't raise it.
- **The WAL:** an append-only file of records: length, type, body and an XXH3 checksum salted per file generation (so a stale record from an older file never verifies). Integers are explicit little-endian, so big-endian machines read the same files. At startup it is replayed into memory; a torn tail is cut, unknown record types skipped, and payload files with no live entry swept.
- **Durability:** each payload is `fdatasync`ed before its record is written, and the WAL is synced about 1 s after its first unsynced record, so a burst of copies costs one sync. A delete or clear compacts the WAL at its next sync (write a fresh one, sync, rename), so deleted content doesn't stay on disk; payload files are unlinked as soon as the delete is written to the WAL.
- **Thumbnails:** JPEG, fitting a 256 px box, made by two low-priority (`nice`) workers with a memory budget and a CPU-time deadline. The entry appears at once; its thumbnail follows.
- **A WAL instead of SQLite:** the history is a list with at most a few thousand entries that fits in memory. The WAL gives one sequential write per change, a startup that is one read, and no dependency or schema migration, while payload files let pastes `splice` straight from disk.

### Restoring and serving

When the app that owned the clipboard exits, or the user picks an entry, the daemon offers the entry itself: every stored type, the text under every common text name, and a private marker type so it recognizes its own offer. Pastes are served by a pool of 4 workers with the same two-stage `splice` as `clipleaf-copy`, with a stall timeout so a paster that stops reading can't hold a worker. Restore on clear only acts if the cleared selection was the newest entry, so it never takes over a copy an app still owns.

### IPC

- `$XDG_RUNTIME_DIR/clipleaf/daemon.sock` in a `0700` directory, one instance enforced with `flock`.
- Frames: a 12-byte header (length, type, fd count, flags, request id; request id 0 for pushed events) and a MessagePack body with named fields, so either side can add fields without breaking the other. Entries travel as previews, at most the first 5 KiB of each text type, and as thumbnails for images. A restore or paste names the entry by id, and the daemon serves the data to the pasting app itself.
- Clients subscribe to changes (added, updated, removed, cleared, selection changed). Each subscriber has a bounded queue; one that falls behind is dropped and re-lists, so a slow client never grows the daemon's memory.

### Auto-paste

```mermaid
sequenceDiagram
    participant G as Popup
    participant D as clipleafd
    participant C as Compositor
    participant A as Focused app
    G->>D: restore entry
    D-->>G: restored, the entry is on the clipboard
    G->>G: read layout and lock state, hide
    G->>C: sync, the focus is back on the app
    G->>D: paste with layout and lock state
    D->>C: which app is active? foreign-toplevel
    C-->>D: app_id
    D->>C: Ctrl+V, or Ctrl+Shift+V for a terminal, on the virtual keyboard
    C->>A: key events
    A->>C: receive the clipboard
    C->>D: send, served from history
```

- **The compositor's own keymap.** The virtual keyboard uploads the keymap the compositor gave the daemon, unchanged, and keeps the user's layout group and Caps Lock and NumLock state. Chromium and Electron apps ignore a private keymap, so this is what makes them paste.
- **Terminals** get Ctrl+Shift+V, found by the focused app's `app_id` from `zwlr_foreign_toplevel_manager_v1` (a configurable list). Without that protocol (COSMIC), every app gets the configurable unknown-app shortcut.
- **On its own connection.** The keyboard runs on a second Wayland connection, so if it fails, only auto-paste turns off and recording continues.

### Lifecycle

`systemctl --user reload` (or `SIGHUP`) checks the config and re-`exec`s the daemon into it after a short debounce; a broken config is logged and the running one kept. The signal handler only writes to an eventfd, so shutdown runs in the loop: IPC stops first, then the WAL is synced and compacted. Readiness goes to systemd over `NOTIFY_SOCKET` without libsystemd.

## The popup (`clipleaf-default-gui`)

```mermaid
flowchart LR
    key["Key binding"] --> ctl["clipleaf-default-gui-ctl toggle"]
    ctl -->|"gui.sock"| gtk
    subgraph popup["clipleaf-default-gui"]
        gtk["GTK main thread<br>list, search, preview"]
        worker["Daemon client thread<br>blocking IPC"]
        ptr["Pointer session<br>own Wayland connection"]
        gtk <-->|"bounded channels<br>eventfd into the GLib loop"| worker
        gtk --> ptr
    end
    worker <-->|"IPC"| daemon["clipleafd"]
```

- **Resident and hidden.** It starts once and keeps the history in sync through the daemon's change events, so showing it is only presenting a window that is already built: about 7 ms from the key binding to the first frame ([measured](../BENCHMARKS.md)). At startup it draws itself once invisibly, so even the first open is warm.
- **The GTK thread never waits on IPC.** A worker thread owns the blocking daemon client; results come back over bounded channels that wake the GLib loop through an eventfd. Only visible rows are built (`GtkListView`), and thumbnails are decoded lazily for them.
- **Search** is case-insensitive substring matching over each entry's preview, folded once per entry and once per query.
- **Opening at the pointer.** Wayland deliberately doesn't tell a client where the pointer is. The popup's own connection covers each output with a transparent layer surface; the compositor's `wl_pointer.enter` on one of them gives the output and position. A 1×1 surface mapped afterwards makes wlroots re-check the surface under a still pointer, so no mouse movement is needed. Without an answer within 250 ms, it opens centered.
- **Styling** is GTK CSS: the built-in stylesheet loads at application priority and the user's `style.css` above it, so any user rule wins.

## Robustness

- **Other apps are untrusted.** MIME names with control characters (terminal escape sequences) or invalid UTF-8 are skipped, offer sizes are capped, and a malformed offer never stops `copy` or `paste`.
- **A misbehaving compositor** ends the session with a clean error: no panic, no undefined behavior, no leaked fd. Protocol-legal edge cases (events for destroyed objects, split reads, a global removed) are handled as normal.
- **No panics on input.** A panic in one paste worker drops that paste (the paster sees end of file) and the worker takes the next job.

## Testing

- **522 tests**, mostly integration tests that run the real binaries against `tests-common`'s Wayland test compositor, a raw protocol peer that can also send malformed or out-of-order messages.
- **CI:** formatting, clippy in debug and release with warnings as errors, tests on x86_64 and aarch64, the popup built on Arch and Debian 13, and clippy on 8 cross targets: i686, armv7, powerpc64le, s390x, riscv64, loongarch64, sparc64 and x86_64 musl.
- **Benchmarks:** [`bench/bench.sh`](../bench/bench.sh) runs everything in a private headless sway; every performance change is compared against the previous commit before it lands.
