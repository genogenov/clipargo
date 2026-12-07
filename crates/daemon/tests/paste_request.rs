//! The `Paste` request: the daemon types the paste shortcut into the focused app on a virtual
//! keyboard of its own, on a second Wayland connection the test plays (`common::input`).
//!
//! A paste waits for a sync on the clipboard connection (the selection is set), asks the
//! foreign-toplevel manager which app is activated (waiting a little when none is), then types like
//! a keyboard: Ctrl (and Shift) down, modifiers, V down, V up, Shift and Ctrl up, modifiers, with the
//! client's layout and locks. Ctrl and Shift are the keys the keymap maps them to; without them, only
//! the modifiers. The keymap is the compositor's own, forwarded unchanged. Whatever goes wrong on the input connection, the
//! answer is `unavailable` and the clipboard side keeps working.

mod common;

use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use clipleaf_ipc::{
    client::{Client, error::ClientError},
    protocol::{
        handshake::{ErrorCode, Hello, HelloReply},
        v1::models::{Paste, PasteReply, SentShortcut, Shortcut},
    },
};
use clipleaf_test_common::raw::wire;
use common::{
    input::*,
    ipc::{Conn, GUARD, connect, frame},
    *,
};

const KEYMAP: &[u8] = b"xkb_keymap { xkb_symbols { modifier_map Mod3 { <NMLK> }; }; };\0";
/// The shape libxkbcommon serializes: keycodes first, the modifier maps at the end.
const KEYMAP_WITH_KEYS: &[u8] = b"xkb_keymap {\n\txkb_keycodes \"evdev\" {\n\t\tminimum = 8;\n\t\t<CAPS> = 66;\n\t\t<LCTL> = 37;\n\t\t<LFSH> = 50;\n\t\t<RCTL> = 105;\n\t\talias <LCTX> = <LCTL>;\n\t};\n\txkb_symbols {\n\t\tkey <LCTL> {\t[ Control_L ] };\n\t\tmodifier_map Shift { <LFSH> };\n\t\tmodifier_map Control { <LCTL>, <RCTL> };\n\t};\n};\0";
/// ctrl:swapcaps: Ctrl is the Caps Lock key.
const KEYMAP_SWAPCAPS: &[u8] = b"xkb_keymap { xkb_keycodes { <CAPS> = 66; <LCTL> = 37; <LFSH> = 50; }; xkb_symbols { modifier_map Shift { <LFSH> }; modifier_map Control { <CAPS>, <RCTL> }; }; };\0";
const CTRL_KEY: u32 = 29;
const SHIFT_KEY: u32 = 42;
const CAPS_KEY: u32 = 58;
const QUIET: Duration = Duration::from_millis(100);
const V: u32 = 47;
const SHIFT: u32 = 1;
const LOCK: u32 = 2;
const CONTROL: u32 = 4;
const MOD3: u32 = 1 << 5;

fn paste(layout: Option<u32>, caps_lock: bool, num_lock: bool, shortcut: Option<Shortcut>) -> Paste {
    Paste {
        layout,
        caps_lock,
        num_lock,
        shortcut,
    }
}

/// Sends `req` from another thread, so the test can play both compositor connections meanwhile.
fn send_paste(daemon: &mut Daemon, req: Paste) -> JoinHandle<Result<PasteReply, ClientError>> {
    drop(connect(daemon)); // waits until the daemon listens
    let socket = daemon.socket().to_path_buf();
    thread::spawn(move || Client::connect_handshake(&socket, 4096, 64 * 1024, Some(GUARD))?.call(&req))
}

fn unavailable(reply: Result<PasteReply, ClientError>) -> String {
    match reply {
        Err(ClientError::ResponseError(e)) if e.code == ErrorCode::Unavailable => e.message,
        other => panic!("expected unavailable, got {other:?}"),
    }
}

fn keys(depressed: u32, locked: u32, group: u32) -> Vec<Typed> {
    let modifiers = |depressed| Typed::Modifiers {
        depressed,
        latched: 0,
        locked,
        group,
    };
    vec![
        modifiers(depressed),
        Typed::Key { key: V, pressed: true },
        Typed::Key { key: V, pressed: false },
        modifiers(0),
    ]
}

/// `keys`, with the `held` keys (Ctrl, then Shift) pressed before and released after.
fn keys_around(held: &[u32], depressed: u32, locked: u32, group: u32) -> Vec<Typed> {
    let mut only = keys(depressed, locked, group);
    let last = only.pop().unwrap();
    let key = |key, pressed| Typed::Key { key, pressed };
    held.iter()
        .map(|&k| key(k, true))
        .chain(only)
        .chain(held.iter().rev().map(|&k| key(k, false)))
        .chain([last])
        .collect()
}

fn start() -> (Daemon, InputPeer) {
    let daemon = Daemon::start();
    let mut input = daemon.accept_input();
    input.ready(KEYMAP);
    (daemon, input)
}

/// `start`, with a config file and the compositor's keymap `keymap`. The state dir lives as long as the daemon.
fn start_configured(config: &str, keymap: &[u8]) -> (StateDir, Daemon, InputPeer) {
    let state = StateDir::new();
    let file = config_file(&state, "paste", config);
    let daemon = Daemon::start_launched_in(&state, &Launch::config(&file));
    let mut input = daemon.accept_input();
    input.ready(keymap);
    (state, daemon, input)
}

/// One full paste into the toplevels `windows`: its keys, the other input requests, the reply.
fn paste_into(daemon: &mut Daemon, input: &mut InputPeer, req: Paste, windows: &[(&str, bool)]) -> (Vec<Typed>, Vec<u32>, PasteReply) {
    let reply = send_paste(daemon, req);
    daemon.answer_sync();
    let query = input.answer_focus(windows);
    let (typed, other) = input.expect_paste();
    let destroyed: Vec<u32> = other.iter().filter(|r| r.opcode == HANDLE_DESTROY).map(|r| r.object_id).collect();
    assert!(
        other.iter().any(|r| r.object_id == query.manager && r.opcode == TOPLEVEL_STOP),
        "{other:?}"
    );
    input.finish(query.manager);
    (typed, destroyed, reply.join().unwrap().expect("Paste"))
}

#[test]
fn a_terminal_gets_ctrl_shift_v_with_the_users_layout_and_locks_after_the_selection_is_set() {
    let (mut daemon, mut input) = start();
    let reply = send_paste(&mut daemon, paste(Some(1), true, true, None));

    // Nothing is typed before the clipboard connection's sync comes back.
    assert!(input.quiet(QUIET));
    daemon.answer_sync();
    let query = input.answer_focus(&[("org.gnome.TextEditor", false), ("KITTY", true)]);
    let (typed, other) = input.expect_paste();

    // NumLock is the modifier the keymap maps <NMLK> to.
    assert_eq!(typed, keys(CONTROL | SHIFT, LOCK | MOD3, 1));
    let mut destroyed: Vec<u32> = other.iter().filter(|r| r.opcode == HANDLE_DESTROY).map(|r| r.object_id).collect();
    destroyed.sort();
    assert_eq!(destroyed, query.handles);
    assert_eq!(
        reply.join().unwrap().expect("Paste"),
        PasteReply {
            app_id: Some("KITTY".into()),
            shortcut: SentShortcut::CtrlShiftV,
        }
    );
}

#[test]
fn an_app_gets_ctrl_v_and_an_explicit_shortcut_wins_over_the_detection() {
    let (mut daemon, mut input) = start();
    let app = [("org.gnome.TextEditor", true)];

    let (typed, _, reply) = paste_into(&mut daemon, &mut input, paste(None, false, false, None), &app);
    assert_eq!(typed, keys(CONTROL, 0, 0));
    assert_eq!(reply.shortcut, SentShortcut::CtrlV);

    let (typed, _, reply) = paste_into(&mut daemon, &mut input, paste(None, false, false, Some(Shortcut::CtrlShiftV)), &app);
    assert_eq!(typed, keys(CONTROL | SHIFT, 0, 0));
    assert_eq!(reply.shortcut, SentShortcut::CtrlShiftV);
}

#[test]
fn without_an_activated_toplevel_the_paste_waits_for_one_and_then_falls_back_to_ctrl_v() {
    let (mut daemon, mut input) = start();

    // The focus comes back late: the paste goes to the toplevel that becomes activated.
    let reply = send_paste(&mut daemon, paste(None, false, false, None));
    daemon.answer_sync();
    let query = input.answer_focus(&[("foot", false)]);
    assert!(input.quiet(Duration::from_millis(30)));
    input.activate(query.handles[0]);
    let (typed, _) = input.expect_paste();
    assert_eq!(typed, keys(CONTROL | SHIFT, 0, 0));
    assert_eq!(reply.join().unwrap().unwrap().app_id.as_deref(), Some("foot"));
    input.finish(query.manager);

    // Nothing becomes activated: after the wait, Ctrl+V with no app.
    let started = Instant::now();
    let (typed, destroyed, reply) = paste_into(&mut daemon, &mut input, paste(None, false, false, None), &[("foot", false)]);
    assert!(started.elapsed() >= Duration::from_millis(90), "{:?}", started.elapsed());
    assert_eq!(typed, keys(CONTROL, 0, 0));
    assert_eq!(destroyed.len(), 1);
    assert_eq!(reply.app_id, None);
}

#[test]
fn the_compositors_keymap_is_forwarded_and_uploaded_again_only_when_a_paste_needs_a_changed_one() {
    let (mut daemon, mut input) = start();
    let app = [("org.gnome.TextEditor", true)];

    // The same keymap again, then another tool's keymap that the user's own replaces: no upload.
    input.send_keymap(KEYMAP);
    input.send_keymap(b"xkb_keymap { private };\0");
    input.send_keymap(KEYMAP);
    assert!(input.quiet(QUIET));
    let reply = send_paste(&mut daemon, paste(None, false, false, None));
    daemon.answer_sync();
    let query = input.answer_focus(&app);
    let (typed, _) = input.expect_paste();
    assert_eq!(typed, keys(CONTROL, 0, 0));
    reply.join().unwrap().unwrap();
    input.finish(query.manager);

    // A changed keymap goes up at the next paste, before its keys, and NumLock falls back to Mod2.
    let changed = b"xkb_keymap { changed };\0";
    input.send_keymap(changed);
    assert!(input.quiet(QUIET));
    let reply = send_paste(&mut daemon, paste(None, false, true, None));
    daemon.answer_sync();
    let query = input.answer_focus(&app);
    let (typed, _) = input.expect_paste();
    let mut expected = vec![Typed::Keymap(changed.to_vec())];
    expected.extend(keys(CONTROL, 1 << 4, 0));
    assert_eq!(typed, expected);
    reply.join().unwrap().unwrap();
    input.finish(query.manager);
}

#[test]
fn the_keyboard_is_asked_for_only_once_the_seat_has_one() {
    let daemon = Daemon::start();
    let mut input = daemon.accept_input();
    input.setup(&[SEAT_V1, VKBD_MANAGER, TOPLEVEL_MANAGER]);
    assert!(input.quiet(QUIET));
    input.add_keyboard();
    input.send_keymap(KEYMAP);
    assert_eq!(input.expect_keymap_upload(), KEYMAP);
}

#[test]
fn a_paste_without_a_virtual_keyboard_manager_is_unavailable_and_recording_goes_on() {
    let mut daemon = Daemon::start();
    let mut input = daemon.accept_input();
    input.setup(&[SEAT_V1, TOPLEVEL_MANAGER]);

    let reason = unavailable(send_paste(&mut daemon, paste(None, false, false, None)).join().unwrap());
    assert!(reason.contains("zwp_virtual_keyboard_manager_v1"), "{reason}");
    daemon.copy_new(&[(UTF8, b"still recorded")]);
}

#[test]
fn a_second_paste_while_one_runs_is_unavailable() {
    let (mut daemon, mut input) = start();
    let first = send_paste(&mut daemon, paste(None, false, false, None));
    daemon.wait_sync();
    let reason = unavailable(send_paste(&mut daemon, paste(None, false, false, None)).join().unwrap());
    assert!(reason.contains("already running"), "{reason}");

    daemon.answer_sync();
    let query = input.answer_focus(&[("org.gnome.TextEditor", true)]);
    input.expect_paste();
    first.join().unwrap().expect("the first paste");
    input.finish(query.manager);
}

#[test]
fn a_compositor_that_never_answers_gets_unavailable_after_the_deadline() {
    let (mut daemon, _input) = start();
    let started = Instant::now();
    let reason = unavailable(send_paste(&mut daemon, paste(None, false, false, None)).join().unwrap());
    assert!(reason.contains("did not answer"), "{reason}");
    assert!(started.elapsed() >= Duration::from_millis(450), "{:?}", started.elapsed());
}

#[test]
fn events_for_destroyed_toplevels_and_toplevels_of_a_stopped_manager_are_normal() {
    let (mut daemon, mut input) = start();
    let app = [("org.gnome.TextEditor", true)];
    let reply = send_paste(&mut daemon, paste(None, false, false, None));
    daemon.answer_sync();
    let query = input.answer_focus(&app);
    input.expect_paste();
    reply.join().unwrap().unwrap();

    // Before "finished": an event for the destroyed handle, and a new toplevel, which the daemon destroys.
    let late = input.announce(query.manager);
    input.send(&wire::msg(query.handles[0], HANDLE_DONE, &[]));
    input.expect(late, HANDLE_DESTROY, "the late toplevel's destroy");
    input.finish(query.manager);

    let (typed, _, _) = paste_into(&mut daemon, &mut input, paste(None, false, false, None), &app);
    assert_eq!(typed, keys(CONTROL, 0, 0));
}

#[test]
fn a_lost_input_connection_makes_pastes_unavailable_until_a_later_paste_reconnects() {
    let (mut daemon, input) = start();
    input.close();
    let reason = unavailable(send_paste(&mut daemon, paste(None, false, false, None)).join().unwrap());
    assert!(reason.contains("input connection"), "{reason}");

    // The reconnect waits 5 s after the failure, then happens on a paste, which still goes through.
    thread::sleep(Duration::from_millis(5100));
    let reply = send_paste(&mut daemon, paste(None, false, false, None));
    let mut input = daemon.accept_input();
    input.ready(KEYMAP);
    daemon.answer_sync();
    let query = input.answer_focus(&[("org.gnome.TextEditor", true)]);
    let (typed, _) = input.expect_paste();
    assert_eq!(typed, keys(CONTROL, 0, 0));
    reply.join().unwrap().expect("the paste after the reconnect");
    input.finish(query.manager);
}

#[test]
fn hello_offers_the_paste_feature_to_clients_that_ask_for_it() {
    let mut daemon = Daemon::start();
    for (offered, agreed) in [(vec!["paste", "unknown"], vec!["paste"]), (vec![], vec![])] {
        let mut conn = Conn::open(&mut daemon);
        conn.send(&frame(
            1,
            &Hello {
                versions: vec![1],
                features: offered.iter().map(|f| f.to_string()).collect(),
            },
        ));
        assert_eq!(conn.recv_msg::<HelloReply>(1).features, agreed);
    }
}

#[test]
fn a_malformed_event_ends_only_the_input_connection() {
    let (mut daemon, mut input) = start();
    let reply = send_paste(&mut daemon, paste(None, false, false, None));
    daemon.answer_sync();
    let query = input.answer_focus(&[("foot", false)]);
    // A state array whose length is not a whole number of states.
    input.send(&wire::msg(query.handles[0], 4, &[3, 0, 0, 0, 2, 0, 0, 0]));
    let reason = unavailable(reply.join().unwrap());
    assert!(reason.contains("input connection failed"), "{reason}");
    daemon.copy_new(&[(UTF8, b"still recorded")]);
}

#[test]
fn ctrl_and_shift_are_pressed_around_v_with_the_keys_the_keymap_maps_them_to() {
    let daemon = Daemon::start();
    let mut input = daemon.accept_input();
    input.ready(KEYMAP_WITH_KEYS);
    let mut daemon = daemon;
    let app = [("org.gnome.TextEditor", true)];

    let (typed, _, _) = paste_into(&mut daemon, &mut input, paste(Some(1), true, false, None), &app);
    assert_eq!(typed, keys_around(&[CTRL_KEY], CONTROL, LOCK, 1));
    let (typed, _, _) = paste_into(&mut daemon, &mut input, paste(None, false, false, None), &[("kitty", true)]);
    assert_eq!(typed, keys_around(&[CTRL_KEY, SHIFT_KEY], CONTROL | SHIFT, 0, 0));

    // With Ctrl on Caps Lock the Caps Lock key is pressed, after the new keymap goes up.
    input.send_keymap(KEYMAP_SWAPCAPS);
    let (typed, _, _) = paste_into(&mut daemon, &mut input, paste(None, false, false, None), &app);
    let mut expected = vec![Typed::Keymap(KEYMAP_SWAPCAPS.to_vec())];
    expected.extend(keys_around(&[CAPS_KEY], CONTROL, 0, 0));
    assert_eq!(typed, expected);
}

#[test]
fn without_all_the_keys_of_the_shortcut_in_the_keymap_only_the_modifiers_are_sent() {
    // Ctrl is a key name, Shift isn't mapped: Ctrl+V has its key, Ctrl+Shift+V only the modifiers.
    let ctrl_only = b"xkb_keymap { xkb_keycodes { <LCTL> = 37; }; xkb_symbols { modifier_map Control { <LCTL> }; }; };\0";
    let daemon = Daemon::start();
    let mut input = daemon.accept_input();
    input.ready(ctrl_only);
    let mut daemon = daemon;
    let app = [("org.gnome.TextEditor", true)];

    let (typed, _, _) = paste_into(&mut daemon, &mut input, paste(None, false, false, None), &app);
    assert_eq!(typed, keys_around(&[CTRL_KEY], CONTROL, 0, 0));
    let (typed, _, _) = paste_into(&mut daemon, &mut input, paste(None, false, false, Some(Shortcut::CtrlShiftV)), &app);
    assert_eq!(typed, keys(CONTROL | SHIFT, 0, 0));

    // A modifier map given as keysyms names no key.
    let keysyms = b"xkb_keymap { xkb_keycodes { <LCTL> = 37; }; xkb_symbols { modifier_map Control { Control_L }; }; };\0";
    input.send_keymap(keysyms);
    let (typed, _, _) = paste_into(&mut daemon, &mut input, paste(None, false, false, None), &app);
    let mut expected = vec![Typed::Keymap(keysyms.to_vec())];
    expected.extend(keys(CONTROL, 0, 0));
    assert_eq!(typed, expected);
}

#[test]
fn the_ctrl_and_shift_keycode_settings_win_over_the_keymap() {
    let (_state, mut daemon, mut input) = start_configured("[paste]\nctrl_keycode = 97\nshift_keycode = 54\n", KEYMAP_WITH_KEYS);
    let (typed, _, _) = paste_into(&mut daemon, &mut input, paste(None, false, false, None), &[("kitty", true)]);
    assert_eq!(typed, keys_around(&[97, 54], CONTROL | SHIFT, 0, 0));
}

#[test]
fn the_paste_delay_holds_the_focus_query_and_the_keys_back() {
    let (_state, mut daemon, mut input) = start_configured("[paste]\ndelay_ms = 300\n", KEYMAP);
    let started = Instant::now();
    let reply = send_paste(&mut daemon, paste(None, false, false, None));
    daemon.answer_sync();

    // Nothing, not even the focus query, before the delay: the query must see the app the focus went back to.
    assert!(input.quiet(Duration::from_millis(200)));
    let query = input.answer_focus(&[("org.gnome.TextEditor", true)]);
    let (typed, _) = input.expect_paste();
    assert!(started.elapsed() >= Duration::from_millis(300), "{:?}", started.elapsed());
    assert_eq!(typed, keys(CONTROL, 0, 0));
    reply.join().unwrap().expect("Paste");
    input.finish(query.manager);
}
