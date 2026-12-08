# clipargo IPC protocol, version 1

How clients talk to `clipargod`, the history service (called the daemon below): the background program that records copies and keeps the history.
The reference implementation is the `clipargo-ipc` crate: frame layout in
[`src/protocol/header.rs`](../crates/ipc/src/protocol/header.rs), message bodies in
[`src/protocol/v1/models.rs`](../crates/ipc/src/protocol/v1/models.rs) and
[`src/protocol/handshake.rs`](../crates/ipc/src/protocol/handshake.rs).

Status: **draft**. Version 1 is not frozen until the first release that ships `clipargod`.

## 1. Transport

- A Unix stream socket at `$XDG_RUNTIME_DIR/clipargo/daemon.sock`.
  If `XDG_RUNTIME_DIR` is unset, empty or relative, neither side uses a fallback path:
  both report an error.
- The daemon limits the number of open connections. A connection over the limit is accepted
  and closed at once, with no message: the client sees end-of-file or a broken pipe.
- One connection carries any number of requests, replies and events, in both directions,
  for as long as the client keeps it open.

## 2. Frames

Every message is one frame: a fixed 12-byte header followed by `len` bytes of body.
Header integers are little-endian. (Bodies are MessagePack, which has its own big-endian integer encoding.)

Notation used below: `name: T?` is optional (MessagePack `nil` or absent); `name: T = x` defaults to `x` when
absent (`nil` is NOT accepted for a defaulted field); anything else is required.

| Offset | Size | Field      | Meaning |
|-------:|-----:|------------|---------|
| 0      | 4    | `len`      | Body length in bytes, header excluded. |
| 4      | 1    | `category` | 1 request, 2 reply, 3 error, 4 event. |
| 5      | 1    | `index`    | Which request or event (tables below). |
| 6      | 1    | `nfds`     | Reserved hint, sent as 0 (see below). |
| 7      | 1    | `flags`    | Reserved hint, sent as 0 (see below). |
| 8      | 4    | `req_id`   | Request id; 0 for events and connection errors. |

### Size caps

| Frame | Max body + header |
|-------|-------------------|
| Any frame a client sends (the daemon's reader) | 64 KiB |
| Any frame the daemon sends (the client's reader) | 32 MiB |

A reader checks `len` against its cap **before** allocating. A frame over the cap is not
skipped: the peer is broken or hostile, so the reader closes the connection. The largest legitimate frame is a
`List` reply of 100 entries with thumbnails: about 17 MiB with the default settings, about 24 MiB at most.

### Reserved fields

`nfds` and `flags` are sent as 0 in version 1, and receivers ignore their values. Any future
use may only add an optional hint that an older peer can ignore. Anything that changes how
frames are read (for example passing file descriptors) must first be agreed on through
`Hello.features`. A receiver closes any file descriptors that arrive unannounced.

## 3. Message types

The pair `(category, index)` identifies the message. A reply has the same `index` as its request.

| Request    | index | Request frame | Reply frame | Notes |
|------------|------:|---------------|-------------|-------|
| `Hello`    | 1 | `01 01` | `02 01` | Must be the first frame. |
| `List`     | 2 | `01 02` | `02 02` | |
| `Restore`  | 3 | `01 03` | `02 03` | |
| `Pin`      | 4 | `01 04` | `02 04` | |
| `Delete`   | 5 | `01 05` | `02 05` | |
| `Clear`    | 6 | `01 06` | `02 06` | |
| `Subscribe`| 7 | `01 07` | `02 07` | |
| `Paste`    | 8 | `01 08` | `02 08` | Feature `paste`. |

| Event              | index | Frame |
|--------------------|------:|-------|
| `Added`            | 1 | `04 01` |
| `Updated`          | 2 | `04 02` |
| `Removed`          | 3 | `04 03` |
| `Cleared`          | 4 | `04 04` |
| `SelectionChanged` | 5 | `04 05` |

`Error` is `03 00`; category 3 has no other index.

### Unknown types

- **Daemon** receiving a request (category 1) with an unknown index: it replies `Error`
  `unknown_request` with the same `req_id` and keeps the connection open. The body was
  read in full, so the stream stays in sync.
- **Daemon** receiving any other category from a client (a reply, an error, an event or an
  unknown category): `Error` `bad_request` with `req_id` 0, then it closes the connection.
- **Client** receiving an unknown event index, or an unknown category with `req_id` 0:
  it skips the frame. A newer daemon may send event types an older client doesn't know.
- **Client** receiving a frame that carries a pending request's `req_id` but is neither that
  request's reply type nor `Error` (including an unknown type): that request fails; the
  connection stays usable.
- **Client** receiving a reply or error whose `req_id` matches no pending request (a late
  reply after a timeout): it drops the frame.

## 4. Bodies

Every body is a MessagePack **map with field names as keys** (rmp-serde `write_named`).
Each message type is one plain struct. The body carries no type tag, because the header
already says what it is.

Rules, which keep old and new peers compatible:

- **Unknown fields are ignored.** A newer peer may add fields freely.
- **Version 1 fields are required** unless this document marks them optional (`T?`) or
  gives them a default (`= x`). Fields added after version 1 are always optional or defaulted.
- **Integer ranges are fixed:** ids, seqs, sizes, times and totals are `u64`; `limit` and
  `file_count` are `u32`; `orientation` is `u8` (see each field in §6). On the wire any
  MessagePack integer format may carry the value (encoders write the smallest one).
  Ids stay at or below 2^53 − 1, so JSON-based and JavaScript clients can hold them exactly.
- **Byte fields** (`preview`, thumbnail `data`) are MessagePack `bin`, not arrays.
- **Empty messages** are an empty map `{}` (byte `0x80`), so a later version can add fields.
- **Enum-like fields** are snake_case strings. Where an unknown value has a safe meaning, a
  receiver maps it to a fallback:

| Field | Values | Unknown value → |
|-------|--------|-----------------|
| `kind` | `text`, `html`, `markdown`, `image`, `file`, `other` | `other` |
| `file_op` | `copy`, `cut` | `copy` |
| `thumb.state` | `ready`, `pending`, `unavailable` | `unavailable` |
| `code` (errors) | see §8 | `generic` |
| `selection` (`SelectionChanged`) | `clipboard`, `primary` | `other`: the client ignores the event |
| `shortcut` (`Paste`) | `ctrl_v`, `ctrl_shift_v` | **no fallback**: `bad_request` |
| `shortcut` (`PasteReply`) | `ctrl_v`, `ctrl_shift_v` | `other` |

In `Paste`, `shortcut` chooses an action. Guessing on an unknown value would do something
the client didn't ask for, so the request is rejected instead. `kind` in `Restore` keeps its
`other` fallback: an unknown kind restores the entry's `other` types, or fails with `not_found`.

`password` is reserved as a `kind`. The daemon never lists it: the marker a password manager
puts on a secret copy (recorded only with the daemon's `record_passwords` setting) is stored
and restored with the entry, but isn't listed as a type. Clients don't send it in `Restore`.

Decoders also reject a `types` list of more than 256, an `entries` list of more than 1000, a
`features` list of more than 64, and bodies nested deeper than 32 levels.

## 5. Session

### Handshake

The first frame a client sends must be `Hello`. The daemon answers anything else with
`Error` `bad_request` (`req_id` 0) and closes the connection. A second `Hello` later on the
same connection gets `Error` `bad_request` with that frame's `req_id`; the connection stays open.
A `Hello` whose body doesn't decode gets `Error` `bad_request` with `req_id` 0, and the
connection is closed.

```
Hello      { versions: [u32], features: [string] = [] }
HelloReply { version: u32, features: [string] = [], daemon: string? }
```

- `versions` lists every protocol version the client speaks. The daemon picks one of them
  that it also speaks and returns it in `version`; a client must accept any version it
  listed. If there is none, the daemon replies `Error` `unsupported_version` and closes the
  connection.
- `features` lists optional extensions. The reply lists the ones both sides will use: those
  the client offered that the daemon also supports.
  Version 1 defines `paste`: the daemon implements the `Paste` request. Whether a paste is
  possible right now is answered per request.
- `daemon` is a free-form string such as `"clipargod 0.1.0"`, for diagnostics only.

### Request ids

- The client picks a non-zero `req_id` for each request. The reference client counts up from
  1, wraps around and skips 0.
- The daemon copies the request's `req_id` into its `Reply` or `Error`.
- A client may send several requests before reading replies. Replies may arrive **in a
  different order** from the requests (a `List` is answered at once, while a `Restore` waits
  for the daemon's Wayland thread).
- The daemon works on at most 16 requests per connection at a time and stops reading while
  8 MiB of its output is unsent. A client that sends many requests must keep reading replies,
  or its own writes block.
- **Read your writes:** the reply to a request that changes the history (`Restore`, `Pin`,
  `Delete`, `Clear`) is sent only after the change is visible to `List`. A client that gets
  the reply and then sends `List` sees the change.
- A client that stopped waiting for a reply (a timeout) drops it when it arrives later.
  The reply's `req_id` won't match any pending request.

### Errors

```
Error { code: string, message: string = "" }
```

- With the `req_id` of a request: that request failed. The connection stays usable.
- With `req_id` 0: the whole connection failed (for example a
  missing `Hello`). The daemon closes the connection after sending it.
- `message` is human-readable text for logs, not for parsing.

## 6. Requests

Notation as in §2: `T?` optional, `= x` default when absent.

### `List`
```
List      { query: string?, before_seq: u64?, limit: u32?, thumbs: bool = false }
ListReply { entries: [EntrySummary], total: u64, remaining: u64 }
```
- Entries are newest first, by `seq` descending.
- `before_seq`: the page cursor. The daemon lists only entries whose `seq` is smaller; `nil`
  starts at the newest entry. A client pages by sending the `seq` of the last entry it got,
  until `remaining` is 0.
- `limit` is at most 100. The daemon lowers larger values to 100; `nil` means 100. `limit` 0
  returns no entries, only `total` and `remaining`.
- `total` counts every entry that matches, on every page. `remaining` counts the ones after
  this page (0 on the last page).
- Pages are not one snapshot: between two pages, entries can be added, moved to the top or
  removed. An entry that keeps its `seq` is never skipped (pages cover disjoint `seq` ranges);
  an entry that moved to the top can show up twice. For a view that stays current,
  `Subscribe` first and apply events on top of the pages (§7).
- `query`: case-insensitive substring search over the entries' content. Results carry a
  `score`. With `nil`, the daemon lists everything. Not implemented yet: the daemon replies
  `unavailable` to any `query`.
- Matching: both sides fold case per character as `lower(upper(c))` (Unicode simple case
  folding: σ/ς/Σ, s/ſ/S, k/K/K-sign match), with no full folding (ß ≠ ss) and no
  normalization (é ≠ e + U+0301). `clipargo_ipc::search` is the reference implementation; a
  client filtering previews locally uses it so its results agree with the daemon's.
- `thumbs`: include thumbnail image bytes (`thumb.data`). Without it, `thumb` still
  carries the state and dimensions.

### `Restore`
```
Restore      { id: u64, kind: kind? }
RestoreReply {}
```
Makes the daemon offer entry `id` as the clipboard again. Without `kind` it offers every
stored type; with it, only the types of that kind (as listed in the entry's `types`): a
standard plain-text type (`text/plain;charset=utf-8`, `UTF8_STRING`, ...) also under the other
standard names, other text types under their own, `file` with the file manager's cut marker. An entry with no type of that kind fails with `not_found` and the selection is left as it was. The
entry moves to the top of the history.

### `Paste`
```
Paste      { layout: u32?, caps_lock: bool = false, num_lock: bool = false,
             shortcut: "ctrl_v"|"ctrl_shift_v"? }
PasteReply { app_id: string?, shortcut: "ctrl_v"|"ctrl_shift_v"|"other" }
```
Types the paste shortcut into the focused app, for whatever the clipboard holds now. It does
not look up an entry: to paste an entry, `Restore` it first, then send `Paste`.

- The keys go to the app that has keyboard focus when they arrive. A client that shows its
  own window hides it first and waits for the compositor (`wl_display.sync`) before sending.
- `layout`, `caps_lock`, `num_lock`: the keyboard state the user types in, as the client's
  own keyboard sees it (layout index = xkb group). The daemon sends them with the keys, so
  the app stays in the user's layout and lock state afterwards. A client that can't know them
  leaves them out (layout 0, no locks). Then the focused app, and on some compositors the whole
  seat, switches to the first layout with Caps Lock and NumLock off until the user's next key
  press, so clients that can read the keyboard state should send it.
- `shortcut`: the keys to send. With `nil`, the daemon picks them from the focused app:
  `ctrl_shift_v` for terminals and `ctrl_v` for other apps. When the compositor doesn't say
  which app has focus (or not within 100 ms), the daemon's `paste.unknown_app` setting decides:
  Ctrl+V by default, and `none` fails the request with `unavailable`.
- The reply means the keys were sent, not that the app pasted; nobody can know that.
  `app_id` is the focused app the daemon saw (`nil` when the compositor doesn't tell), and
  `shortcut` the keys it sent.
- One paste runs at a time. A `Paste` while another one runs gets `unavailable`.
- Errors: `unavailable` with a reason in `message` (the compositor has no virtual keyboard,
  the compositor didn't answer, a paste is already running). It applies to this request
  only: a later `Paste` may succeed. A daemon without the `paste` feature answers
  `unknown_request`.

### `Pin`
```
Pin      { id: u64, pinned: bool }
PinReply {}
```
Pinned entries are never evicted by the history limit and survive `Clear` by default.
- The entry keeps its `seq`: pinning doesn't move it. `Updated` carries the change; pinning an
  entry to the state it already has changes nothing and sends no event.
- Unpinning evicts nothing right away: the history limit applies when an entry is added.
- `not_found` for an unknown id.

### `Delete`
```
Delete      { id: u64 }
DeleteReply {}
```
- Pinned entries can be deleted. `Removed` carries the change; `not_found` for an unknown id.
- When the daemon offers the deleted entry as the selection, it offers the newest entry left
  instead (with the daemon's `history.restore_on_clear` setting, the default), or empties the
  selection when none is left or the setting is off. A selection an app owns stays as it is,
  and its `SelectionChanged` id becomes `nil`.

### `Clear`
```
Clear      { include_pinned: bool = false }
ClearReply { removed: u64 }
```
- `removed` counts the removed entries. A `Clear` that removes something sends one `Cleared`,
  not a `Removed` per entry; one that removes nothing sends no event.
- The selection follows the same rule as `Delete`.

### `Subscribe`
```
Subscribe      { thumbs: bool = false }
SubscribeReply { entries: u64, clipboard_id: u64?, primary_id: u64? }
```
Starts the event stream on this connection (§7). `thumbs` works as it does in `List`. The
reply is the state the stream starts from: the number of history entries, and the entry each
selection holds now (`nil` when it is empty or its content wasn't recorded); events describe
changes after it. A second `Subscribe` on
the same connection updates `thumbs`, returns the current state again and drops the changes
not sent yet: the events after its reply describe changes after that state.

### `EntrySummary`
```
EntrySummary {
  id: u64,                   // never changes
  seq: u64,                  // order key: newest first by seq; grows when the entry moves to the top
  time_ms: u64, pinned: bool,
  types: [TypeSummary],      // file lists, the image, the plain text, then rich text (html or markdown)
  score: f32?,               // search results only
  file_op: "copy"|"cut"?     // when types holds a file list
}

TypeSummary {
  mime: string, size: u64,   // size of the stored bytes
  kind: "text"|"html"|"markdown"|"image"|"file"|"other",
  thumb: Thumb?,             // image kinds only
  file_count: u32?,          // file kinds only
  preview: bin               // the stored bytes: all of a small payload, or its first
                             // storage.inline_max_bytes (5 KiB by default, at most 8 KiB);
                             // may end mid-character. Empty for image and other kinds.
}

Thumb {
  state: "ready"|"pending"|"unavailable",
  format: string?,           // media type of data, e.g. "image/jpeg"
  width: u32?, height: u32?,
  src_width: u32?, src_height: u32?,   // original image
  orientation: u8?,          // EXIF orientation (1–8), already applied
  has_alpha: bool?,          // original has transparency; the thumbnail is flattened
  data: bin?                 // only when requested (List.thumbs / Subscribe.thumbs)
}
```
`time_ms` is milliseconds since the Unix epoch: when the daemon started recording the copy,
updated whenever the entry moves to the top (a repeated copy or a `Restore`).

## 7. Events

Events are sent only after the `SubscribeReply` (never before it on the connection). Their
`req_id` is 0.

```
Added            { entry: EntrySummary }
Updated          { entry: EntrySummary }
Removed          { id: u64 }
Cleared          {}
SelectionChanged { selection: "clipboard"|"primary", id: u64? }
```

How a client applies them:

- `Added` and `Updated` are **upserts by id**: insert the entry, or replace it if present.
- `Removed` removes the entry if present.
- `Cleared` means **the client's view is stale as a whole: re-`List` it**. The daemon sends
  it after a `Clear` that removed entries (from any client), and may send it after any other change that touches
  many entries at once. It carries no data on purpose: the client doesn't work out what
  survived (pinned entries, for example); `List` tells it. Events that arrive after
  `Cleared` are applied on top of the new `List` result, as usual. A client handles it the
  same way as falling behind (below).
- `SelectionChanged`: the selection now holds entry `id`, or `nil` when it is empty or
  unrecorded. For a new copy it is sent when the daemon has finished reading it: the
  recorded entry, or `nil` when the copy wasn't recorded.

Guarantees from the daemon:

- **Ordered:** events and replies on one connection arrive in the order the daemon sent them.
- **Visible first:** an event is sent only after its change is visible to `List`.
- **Every change:** each change is sent as its own event, including short-lived ones (an entry
  added and soon evicted arrives as `Added`, then `Removed`). Updates arrive in the order they
  happened. The events of one update, such as a copy and the evictions it causes, describe one
  new state and may come in any order: each names a different entry, so they never conflict.
- **An entry before the selection that names it:** a `SelectionChanged` naming a new entry
  comes after that entry's `Added` or `Updated`.

Together these make the usual start-up race-free: send `Subscribe`, then page with `List`
(`before_seq`), and apply every frame in the order it arrives: events that arrived before a
page's reply first, then the page. A page is never older than the events before it, and every
change after the `SubscribeReply` produces an event, so nothing is missed; an event or a page
that repeats what the client has is applied again, which does nothing because every event is
an upsert or a remove.

### Falling behind

If a client stops reading, the daemon doesn't keep an unbounded queue for it: it encodes no
new events while more than 1 MiB of the connection's output is unsent, and keeps at most 1024
changes waiting. When more arrive, the client still gets the 1024 waiting ones, then one
`Cleared` for everything after them, then the changes that follow. The reference client library caps its
own queue at 1024 events. When the cap is hit, it drops the queued events and every new one,
then reports the gap once (`ClientError::EventQueueFull`). The client then sends `List` again
and continues from that snapshot.

## 8. Error codes

| Code | Meaning |
|------|---------|
| `unknown_request` | The request index is not known to this daemon. |
| `bad_request` | The body didn't decode, a field is out of range, or a frame was out of order (no `Hello` first, a non-request from the client). |
| `not_found` | No entry with that id, or (`Restore` with `kind`) no type of that kind. |
| `unsupported_version` | No common protocol version (`req_id` 0; connection closed). |
| `internal` | The daemon failed (I/O, storage). The request may be retried. |
| `cancelled` | Reserved: a newer request replaced this one. The daemon doesn't send it yet. |
| `unavailable` | The daemon can't do this now; `message` says why. A later request may succeed. |
| `generic` | Fallback for a code this client doesn't know. |
