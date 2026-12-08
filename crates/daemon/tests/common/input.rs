//! The compositor's side of the daemon's input connection (auto-paste): the seat, its keyboard,
//! the virtual keyboard manager and the foreign-toplevel manager, scripted byte for byte.
//!
//! Requests are read in order into a queue; `expect` takes the next one and checks what it is.
//! Every read is bounded by `WAIT`, and `quiet` checks that the daemon sends nothing for a while.

use std::{
    collections::VecDeque,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    os::fd::{AsFd, OwnedFd},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use clipargo_core::ffi::poll::{PollEvents, PollFd, PollResult, poll};
use clipargo_test_common::raw::{
    self, RawPeer,
    proto::*,
    wire::{self, Request},
};

use super::WAIT;

pub const SEAT_V1: (u32, &str, u32) = (1, "wl_seat", 1);
pub const VKBD_MANAGER: (u32, &str, u32) = (2, "zwp_virtual_keyboard_manager_v1", 1);
pub const TOPLEVEL_MANAGER: (u32, &str, u32) = (3, "zwlr_foreign_toplevel_manager_v1", 3);

// wl_seat
const SEAT_CAPABILITIES: u16 = 0;
const SEAT_GET_KEYBOARD: u16 = 1;
const CAPABILITY_KEYBOARD: u32 = 2;
// wl_keyboard
const KEYBOARD_KEYMAP: u16 = 0;
const KEYMAP_XKB_V1: u32 = 1;
// zwp_virtual_keyboard_manager_v1 / zwp_virtual_keyboard_v1
const VKBD_CREATE: u16 = 0;
pub const VKBD_KEYMAP: u16 = 0;
pub const VKBD_KEY: u16 = 1;
pub const VKBD_MODIFIERS: u16 = 2;
// zwlr_foreign_toplevel_manager_v1 / zwlr_foreign_toplevel_handle_v1
pub const TOPLEVEL_STOP: u16 = 0;
const TOPLEVEL_EVENT: u16 = 0;
const TOPLEVEL_FINISHED: u16 = 1;
const HANDLE_APP_ID: u16 = 1;
const HANDLE_STATE: u16 = 4;
pub const HANDLE_DONE: u16 = 5;
pub const HANDLE_DESTROY: u16 = 7;
const STATE_ACTIVATED: u32 = 2;

/// A key event or a modifiers event the daemon typed on its virtual keyboard.
#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    /// A keymap upload, with its bytes.
    Keymap(Vec<u8>),
    Key {
        key: u32,
        pressed: bool,
    },
    Modifiers {
        depressed: u32,
        latched: u32,
        locked: u32,
        group: u32,
    },
}

/// What one focus query looked like from the compositor's side.
pub struct FocusQuery {
    pub manager: u32,
    pub handles: Vec<u32>,
}

pub struct InputPeer {
    peer: RawPeer,
    queue: VecDeque<Request>,
    fds: VecDeque<OwnedFd>,
    next_handle: u32,
    pub seat: u32,
    pub vkbd_manager: u32,
    pub keyboard: Option<u32>,
    pub vkbd: Option<u32>,
}

impl InputPeer {
    pub fn new(peer: RawPeer) -> Self {
        Self {
            peer,
            queue: VecDeque::new(),
            fds: VecDeque::new(),
            next_handle: SERVER_ID_START,
            seat: 0,
            vkbd_manager: 0,
            keyboard: None,
            vkbd: None,
        }
    }

    /// Answers the registry round trip with these globals and takes the binds of the seat and the
    /// virtual keyboard manager, when both are offered.
    pub fn setup(&mut self, globals: &[(u32, &str, u32)]) {
        self.expect(DISPLAY, DISPLAY_GET_REGISTRY, "get_registry");
        self.expect(DISPLAY, DISPLAY_SYNC, "the setup sync");
        self.peer.send(&[raw::registry_reply(globals), delete_id(CALLBACK)].concat());
        if globals.contains(&SEAT_V1) && globals.contains(&VKBD_MANAGER) {
            for _ in 0..2 {
                let (interface, id) = self.expect_bind();
                match interface.as_str() {
                    "wl_seat" => self.seat = id,
                    "zwp_virtual_keyboard_manager_v1" => self.vkbd_manager = id,
                    other => panic!("unexpected bind of {other}"),
                }
            }
        }
    }

    /// The seat gains a keyboard: the daemon asks for it.
    pub fn add_keyboard(&mut self) {
        self.peer
            .send(&wire::msg(self.seat, SEAT_CAPABILITIES, &CAPABILITY_KEYBOARD.to_ne_bytes()));
        let request = self.expect(self.seat, SEAT_GET_KEYBOARD, "get_keyboard");
        self.keyboard = Some(request.u32_at(0));
    }

    /// The full setup for a seat with a keyboard and keymap `keymap`, which the daemon uploads
    /// at once.
    pub fn ready(&mut self, keymap: &[u8]) {
        self.setup(&[SEAT_V1, VKBD_MANAGER, TOPLEVEL_MANAGER]);
        self.add_keyboard();
        self.send_keymap(keymap);
        assert_eq!(self.expect_keymap_upload(), keymap);
    }

    /// The keyboard's keymap event, with the keymap in a file like a compositor's.
    pub fn send_keymap(&self, keymap: &[u8]) {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("clipargo-keymap-{}-{n}", std::process::id()));
        let mut file = fs::File::options().read(true).write(true).create_new(true).open(&path).unwrap();
        fs::remove_file(&path).unwrap();
        file.write_all(keymap).unwrap();
        let body = wire::u32s(&[KEYMAP_XKB_V1, keymap.len() as u32]);
        let keyboard = self.keyboard.expect("no keyboard yet");
        self.peer.send_with_fds(&wire::msg(keyboard, KEYBOARD_KEYMAP, &body), &[file.as_fd()]);
    }

    /// The daemon uploads a keymap to its virtual keyboard (creating it first): its bytes.
    pub fn expect_keymap_upload(&mut self) -> Vec<u8> {
        if self.vkbd.is_none() {
            let create = self.expect(self.vkbd_manager, VKBD_CREATE, "create_virtual_keyboard");
            assert_eq!(create.u32_at(0), self.seat, "virtual keyboard on another seat");
            self.vkbd = Some(create.u32_at(4));
        }
        let upload = self.expect(self.vkbd.unwrap(), VKBD_KEYMAP, "the keymap upload");
        self.uploaded_keymap(&upload)
    }

    fn uploaded_keymap(&mut self, upload: &Request) -> Vec<u8> {
        assert_eq!(upload.u32_at(0), KEYMAP_XKB_V1);
        let mut file = fs::File::from(self.fds.pop_front().expect("keymap without an fd"));
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes.len(), upload.u32_at(4) as usize, "keymap size");
        bytes
    }

    /// Answers the daemon's focus query with these toplevels, `(app_id, activated)` each.
    pub fn answer_focus(&mut self, toplevels: &[(&str, bool)]) -> FocusQuery {
        let (interface, manager) = self.expect_bind();
        assert_eq!(interface, TOPLEVEL_MANAGER.1);
        let callback = self.expect(DISPLAY, DISPLAY_SYNC, "the focus query sync").u32_at(0);
        let mut events = Vec::new();
        let mut handles = Vec::new();
        for &(app_id, activated) in toplevels {
            let handle = self.next_handle;
            self.next_handle += 1;
            handles.push(handle);
            events.extend(wire::msg(manager, TOPLEVEL_EVENT, &handle.to_ne_bytes()));
            events.extend(wire::msg(handle, HANDLE_APP_ID, &wire::string(app_id.as_bytes())));
            events.extend(state(handle, activated));
            events.extend(wire::msg(handle, HANDLE_DONE, &[]));
        }
        events.extend(raw::callback_done(callback));
        events.extend(delete_id(callback));
        self.peer.send(&events);
        FocusQuery { manager, handles }
    }

    /// A toplevel of the query becomes activated, as when the focus comes back late.
    pub fn activate(&self, handle: u32) {
        self.peer.send(&[state(handle, true), wire::msg(handle, HANDLE_DONE, &[])].concat());
    }

    /// The manager announces one more toplevel (with no state): its handle id.
    pub fn announce(&mut self, manager: u32) -> u32 {
        let handle = self.next_handle;
        self.next_handle += 1;
        self.peer.send(&wire::msg(manager, TOPLEVEL_EVENT, &handle.to_ne_bytes()));
        handle
    }

    pub fn send(&self, bytes: &[u8]) {
        self.peer.send(bytes);
    }

    /// The end of a query from the compositor's side: `finished` after `stop`, and the manager's id freed.
    pub fn finish(&self, manager: u32) {
        self.peer.send(&[wire::msg(manager, TOPLEVEL_FINISHED, &[]), delete_id(manager)].concat());
    }

    /// Reads requests until a whole paste arrived on the virtual keyboard: what reached the
    /// virtual keyboard (keymap uploads too), and the other requests read on the way.
    pub fn expect_paste(&mut self) -> (Vec<Typed>, Vec<Request>) {
        let vkbd = self.vkbd.expect("no virtual keyboard");
        let (mut typed, mut other) = (Vec::new(), Vec::new());
        // A paste ends with its second modifiers event, after the key releases.
        while typed.iter().filter(|t| matches!(t, Typed::Modifiers { .. })).count() < 2 {
            let request = self.next("the paste keys");
            match (request.object_id == vkbd, request.opcode) {
                (true, VKBD_KEYMAP) => {
                    let keymap = self.uploaded_keymap(&request);
                    typed.push(Typed::Keymap(keymap));
                }
                (true, VKBD_KEY) => typed.push(Typed::Key {
                    key: request.u32_at(4),
                    pressed: request.u32_at(8) == 1,
                }),
                (true, VKBD_MODIFIERS) => typed.push(Typed::Modifiers {
                    depressed: request.u32_at(0),
                    latched: request.u32_at(4),
                    locked: request.u32_at(8),
                    group: request.u32_at(12),
                }),
                _ => other.push(request),
            }
        }
        (typed, other)
    }

    /// The next request, which must be `opcode` on `object`.
    pub fn expect(&mut self, object: u32, opcode: u16, what: &str) -> Request {
        let request = self.next(what);
        assert_eq!((request.object_id, request.opcode), (object, opcode), "expected {what}, got {request:?}");
        request
    }

    /// A `wl_registry.bind`: the interface name and the new id.
    pub fn expect_bind(&mut self) -> (String, u32) {
        let request = self.expect(REGISTRY, REGISTRY_BIND, "a bind");
        let (interface, after) = request.string_at(4);
        let interface = String::from_utf8(interface.to_vec()).unwrap();
        (interface, request.u32_at(after + 4))
    }

    /// Nothing more arrives for `duration`.
    pub fn quiet(&mut self, duration: Duration) -> bool {
        self.queue.is_empty() && !self.readable(duration)
    }

    pub fn next(&mut self, what: &str) -> Request {
        if self.queue.is_empty() {
            assert!(self.readable(WAIT), "no {what} from clipargod");
            let batches = self.peer.recv_batches();
            assert!(!batches.is_empty(), "clipargod closed its input connection");
            for batch in batches {
                self.fds.extend(batch.fds);
                self.queue.extend(wire::parse(&batch.bytes));
            }
        }
        self.queue.pop_front().unwrap()
    }

    fn readable(&self, timeout: Duration) -> bool {
        let mut fds = [PollFd::new(self.peer.as_fd(), PollEvents::IN)];
        matches!(poll(&mut fds, Some(timeout)), Ok(PollResult::Ready(_)))
    }

    pub fn close(self) {
        self.peer.close();
    }
}

fn state(handle: u32, activated: bool) -> Vec<u8> {
    let states: &[u32] = if activated { &[STATE_ACTIVATED] } else { &[] };
    let mut body = ((states.len() * 4) as u32).to_ne_bytes().to_vec();
    body.extend(wire::u32s(states));
    wire::msg(handle, HANDLE_STATE, &body)
}

pub fn delete_id(id: u32) -> Vec<u8> {
    wire::msg(DISPLAY, DISPLAY_DELETE_ID, &id.to_ne_bytes())
}
