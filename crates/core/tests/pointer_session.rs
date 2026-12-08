//! `WlPointerSession` against a raw compositor: the setup, finding the pointer through backdrops
//! and the dummy surface, the deadline fallback, hiding, the re-check, seat and output changes, and
//! how errors and malformed events end the session.

use std::{
    fs::File,
    io::{self, ErrorKind},
    time::{Duration, Instant},
};

use clipargo_core::{WlBufferedStream, WlPointerPlacement, WlPointerSession};
use clipargo_test_common::raw::{
    RawCompositor, RawPeer, all_bytes,
    proto::{DISPLAY, DISPLAY_DELETE_ID, DISPLAY_ERROR, DISPLAY_GET_REGISTRY, DISPLAY_SYNC, REGISTRY, REGISTRY_BIND},
    registry_reply,
    wire::{self, Request},
};

const NAMESPACE: &str = "clipargo-test-probe";

// The globals of a usual compositor: two outputs, every interface the session needs.
const OUTPUT_A: u32 = 10;
const OUTPUT_B: u32 = 11;
const GLOBALS: [(u32, &str, u32); 7] = [
    (1, "wl_compositor", 6),
    (2, "wl_shm", 2),
    (3, "wp_viewporter", 1),
    (4, "zwlr_layer_shell_v1", 5),
    (5, "wl_seat", 9),
    (OUTPUT_A, "wl_output", 4),
    (OUTPUT_B, "wl_output", 4),
];

// Request opcodes.
const REGISTRY_GLOBAL_REMOVE: u16 = 1;
const COMPOSITOR_CREATE_SURFACE: u16 = 0;
const COMPOSITOR_CREATE_REGION: u16 = 1;
const SHM_CREATE_POOL: u16 = 0;
const POOL_CREATE_BUFFER: u16 = 0;
const POOL_DESTROY: u16 = 1;
const VIEWPORTER_GET_VIEWPORT: u16 = 1;
const VIEWPORT_DESTROY: u16 = 0;
const VIEWPORT_SET_DESTINATION: u16 = 2;
const LAYER_SHELL_GET_LAYER_SURFACE: u16 = 0;
const LAYER_SET_SIZE: u16 = 0;
const LAYER_SET_ANCHOR: u16 = 1;
const LAYER_SET_EXCLUSIVE_ZONE: u16 = 2;
const LAYER_ACK_CONFIGURE: u16 = 6;
const LAYER_DESTROY: u16 = 7;
const SURFACE_DESTROY: u16 = 0;
const SURFACE_ATTACH: u16 = 1;
const SURFACE_DAMAGE: u16 = 2;
const SURFACE_SET_INPUT_REGION: u16 = 5;
const SURFACE_COMMIT: u16 = 6;
const SEAT_GET_POINTER: u16 = 0;
const POINTER_RELEASE: u16 = 1;
const OUTPUT_RELEASE: u16 = 0;

// Event opcodes.
const SEAT_CAPABILITIES: u16 = 0;
const OUTPUT_NAME: u16 = 4;
const LAYER_CONFIGURE: u16 = 0;
const LAYER_CLOSED: u16 = 1;
const SURFACE_ENTER: u16 = 0;
const POINTER_ENTER: u16 = 0;

const CAPABILITY_POINTER: u32 = 1;
const CAPABILITY_KEYBOARD: u32 = 2;
const LAYER_OVERLAY: u32 = 3;
const ANCHOR_ALL: u32 = 0b1111;

// --- events ---

fn capabilities(seat: u32, caps: u32) -> Vec<u8> {
    wire::msg(seat, SEAT_CAPABILITIES, &wire::u32s(&[caps]))
}

fn output_name(output: u32, name: &str) -> Vec<u8> {
    wire::msg(output, OUTPUT_NAME, &wire::string(name.as_bytes()))
}

fn configure(layer: u32, serial: u32, width: u32, height: u32) -> Vec<u8> {
    wire::msg(layer, LAYER_CONFIGURE, &wire::u32s(&[serial, width, height]))
}

fn closed(layer: u32) -> Vec<u8> {
    wire::msg(layer, LAYER_CLOSED, &[])
}

fn surface_enter(surface: u32, output: u32) -> Vec<u8> {
    wire::msg(surface, SURFACE_ENTER, &wire::u32s(&[output]))
}

// x and y as 24.8 fixed point.
fn pointer_enter(pointer: u32, surface: u32, x: f64, y: f64) -> Vec<u8> {
    let fixed = |v: f64| (v * 256.0) as i32 as u32;
    wire::msg(pointer, POINTER_ENTER, &wire::u32s(&[7, surface, fixed(x), fixed(y)]))
}

fn global_remove(name: u32) -> Vec<u8> {
    wire::msg(REGISTRY, REGISTRY_GLOBAL_REMOVE, &wire::u32s(&[name]))
}

fn delete_id(id: u32) -> Vec<u8> {
    wire::msg(DISPLAY, DISPLAY_DELETE_ID, &wire::u32s(&[id]))
}

// --- requests ---

fn req(object_id: u32, opcode: u16, args: &[u32]) -> Request {
    Request {
        object_id,
        opcode,
        body: wire::u32s(args),
    }
}

fn i(v: i32) -> u32 {
    v as u32
}

// --- the rig ---

struct Rig {
    session: WlPointerSession,
    peer: RawPeer,
    _comp: RawCompositor,
    ids: Ids,
}

// The client ids of what the setup created, read from its requests.
struct Ids {
    compositor: u32,
    viewporter: u32,
    layer_shell: u32,
    seat: u32,
    buffer: u32,
    region: u32,
    // (global name, client id), in bind order.
    outputs: Vec<(u32, u32)>,
    pointer: u32,
}

impl Ids {
    fn output(&self, global_name: u32) -> u32 {
        self.outputs.iter().find(|o| o.0 == global_name).expect("bound output").1
    }
}

// What a "locate_pointer" created.
struct Located {
    backdrops: Vec<Backdrop>,
    dummy: Dummy,
}

#[derive(Clone, Copy)]
struct Backdrop {
    surface: u32,
    viewport: u32,
    layer: u32,
    output: u32,
}

#[derive(Clone, Copy)]
struct Dummy {
    surface: u32,
    layer: u32,
}

// Connects, starts the session and lets the peer answer the registry round trip with "globals".
fn try_setup(globals: &[(u32, &str, u32)]) -> io::Result<(WlPointerSession, RawPeer, RawCompositor, Vec<Request>)> {
    let comp = RawCompositor::new();
    let mut session = WlPointerSession::start(WlBufferedStream::connect(comp.path())?, NAMESPACE)?;
    let peer = comp.accept();
    peer.send(&registry_reply(globals));
    assert!(session.try_next_event()?.is_none());
    session.flush()?;
    let requests = peer.requests();
    Ok((session, peer, comp, requests))
}

// (global name, interface, version, client id) of each bind.
fn binds(requests: &[Request]) -> Vec<(u32, String, u32, u32)> {
    requests
        .iter()
        .filter(|r| (r.object_id, r.opcode) == (REGISTRY, REGISTRY_BIND))
        .map(|r| {
            let (interface, after) = r.string_at(4);
            (
                r.u32_at(0),
                String::from_utf8(interface.to_vec()).unwrap(),
                r.u32_at(after),
                r.u32_at(after + 4),
            )
        })
        .collect()
}

fn bound_id(requests: &[Request], interface: &str) -> u32 {
    binds(requests).into_iter().find(|b| b.1 == interface).expect(interface).3
}

fn new_id_of(requests: &[Request], object_id: u32, opcode: u16) -> u32 {
    requests
        .iter()
        .find(|r| (r.object_id, r.opcode) == (object_id, opcode))
        .unwrap_or_else(|| panic!("no request {opcode} on {object_id}"))
        .u32_at(0)
}

// Without a pointer: the setup done, the outputs named, no capabilities yet.
fn rig_without_pointer() -> Rig {
    let (session, peer, comp, requests) = try_setup(&GLOBALS).expect("setup");
    let compositor = bound_id(&requests, "wl_compositor");
    let shm = bound_id(&requests, "wl_shm");
    let pool = new_id_of(&requests, shm, SHM_CREATE_POOL);
    let ids = Ids {
        compositor,
        viewporter: bound_id(&requests, "wp_viewporter"),
        layer_shell: bound_id(&requests, "zwlr_layer_shell_v1"),
        seat: bound_id(&requests, "wl_seat"),
        buffer: new_id_of(&requests, pool, POOL_CREATE_BUFFER),
        region: new_id_of(&requests, compositor, COMPOSITOR_CREATE_REGION),
        outputs: binds(&requests).into_iter().filter(|b| b.1 == "wl_output").map(|b| (b.0, b.3)).collect(),
        pointer: 0,
    };
    let mut rig = Rig {
        session,
        peer,
        _comp: comp,
        ids,
    };
    rig.send(&[
        output_name(rig.ids.output(OUTPUT_A), "HDMI-A-1"),
        output_name(rig.ids.output(OUTPUT_B), "DP-1"),
    ]);
    assert!(rig.events().is_empty());
    rig
}

// The setup done, both outputs named, and a pointer.
fn rig() -> Rig {
    let mut rig = rig_without_pointer();
    rig.send(&[capabilities(rig.ids.seat, CAPABILITY_POINTER)]);
    assert!(rig.events().is_empty());
    rig.ids.pointer = new_id_of(&rig.requests(), rig.ids.seat, SEAT_GET_POINTER);
    rig
}

impl Rig {
    fn send(&self, events: &[Vec<u8>]) {
        self.peer.send(&events.concat());
    }

    // Every placement the session has ready now.
    fn events(&mut self) -> Vec<WlPointerPlacement> {
        let mut placements = Vec::new();
        while let Some(placement) = self.session.try_next_event().expect("try_next_event") {
            placements.push(placement);
        }
        placements
    }

    fn requests(&mut self) -> Vec<Request> {
        self.session.flush().expect("flush");
        self.peer.requests()
    }

    // Locates and reads the backdrops and the dummy surface it created off the wire.
    fn locate(&mut self) -> Located {
        self.locate_with_requests().0
    }

    fn locate_with_requests(&mut self) -> (Located, Vec<Request>) {
        assert!(self.session.locate_pointer().expect("locate_pointer"));
        let requests = self.requests();
        let surfaces: Vec<u32> = requests
            .iter()
            .filter(|r| (r.object_id, r.opcode) == (self.ids.compositor, COMPOSITOR_CREATE_SURFACE))
            .map(|r| r.u32_at(0))
            .collect();
        let viewport_of = |surface| {
            requests
                .iter()
                .find(|r| (r.object_id, r.opcode) == (self.ids.viewporter, VIEWPORTER_GET_VIEWPORT) && r.u32_at(4) == surface)
                .map(|r| r.u32_at(0))
        };
        let layer_of = |surface| {
            let r = requests
                .iter()
                .find(|r| (r.object_id, r.opcode) == (self.ids.layer_shell, LAYER_SHELL_GET_LAYER_SURFACE) && r.u32_at(4) == surface)
                .expect("layer surface");
            assert_eq!(r.u32_at(12), LAYER_OVERLAY);
            assert_eq!(r.string_at(16).0, NAMESPACE.as_bytes());
            (r.u32_at(0), r.u32_at(8))
        };
        let mut backdrops = Vec::new();
        let mut dummy = None;
        for surface in surfaces {
            let (layer, output) = layer_of(surface);
            match viewport_of(surface) {
                Some(viewport) => backdrops.push(Backdrop {
                    surface,
                    viewport,
                    layer,
                    output,
                }),
                None => {
                    assert_eq!(output, 0, "the dummy surface is created without an output");
                    assert!(dummy.replace(Dummy { surface, layer }).is_none(), "one dummy surface");
                }
            }
        }
        let located = Located {
            backdrops,
            dummy: dummy.expect("dummy surface"),
        };
        (located, requests)
    }

    fn backdrop_on(&self, located: &Located, global_name: u32) -> Backdrop {
        let output = self.ids.output(global_name);
        *located.backdrops.iter().find(|b| b.output == output).expect("backdrop on the output")
    }

    fn backdrop_mapped(&self, b: &Backdrop, serial: u32, width: i32, height: i32) -> Vec<Request> {
        vec![
            req(b.layer, LAYER_ACK_CONFIGURE, &[serial]),
            req(b.viewport, VIEWPORT_SET_DESTINATION, &[i(width), i(height)]),
            req(b.surface, SURFACE_ATTACH, &[self.ids.buffer, 0, 0]),
            req(b.surface, SURFACE_DAMAGE, &[0, 0, i(width), i(height)]),
            req(b.surface, SURFACE_COMMIT, &[]),
        ]
    }

    fn dummy_mapped(&self, d: &Dummy, serial: u32) -> Vec<Request> {
        vec![
            req(d.layer, LAYER_ACK_CONFIGURE, &[serial]),
            req(d.surface, SURFACE_ATTACH, &[self.ids.buffer, 0, 0]),
            req(d.surface, SURFACE_DAMAGE, &[0, 0, 1, 1]),
            req(d.surface, SURFACE_COMMIT, &[]),
        ]
    }

    // Both backdrops and the dummy surface configured and mapped, the requests drained.
    fn locate_and_map(&mut self) -> Located {
        let located = self.locate();
        let mut events: Vec<Vec<u8>> = located.backdrops.iter().map(|b| configure(b.layer, 1, 1280, 720)).collect();
        events.push(configure(located.dummy.layer, 2, 1, 1));
        self.send(&events);
        assert!(self.events().is_empty());
        let requests = self.requests();
        let attaches = requests.iter().filter(|r| r.opcode == SURFACE_ATTACH && r.body.len() == 12).count();
        assert_eq!(attaches, 3, "{requests:?}");
        located
    }
}

fn err_of<T>(result: io::Result<T>) -> io::Error {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(e) => e,
    }
}

fn placement(p: &WlPointerPlacement) -> (Option<&str>, Option<(f64, f64)>) {
    (p.output.as_deref(), p.pointer)
}

// --- setup ---

#[test]
fn setup_binds_the_globals_after_the_sync_and_creates_the_pixel_and_the_empty_region() {
    let comp = RawCompositor::new();
    let mut session = WlPointerSession::start(WlBufferedStream::connect(comp.path()).unwrap(), NAMESPACE).unwrap();
    let peer = comp.accept();
    let start = peer.requests();
    assert_eq!(
        start.iter().map(|r| (r.object_id, r.opcode)).collect::<Vec<_>>(),
        [(DISPLAY, DISPLAY_GET_REGISTRY), (DISPLAY, DISPLAY_SYNC)]
    );

    peer.send(&registry_reply(&GLOBALS));
    assert!(session.try_next_event().unwrap().is_none());
    session.flush().unwrap();
    let batches = peer.recv_batches();
    let requests = wire::parse(&all_bytes(&batches));

    // Outputs are bound as they are announced; the singletons at the sync's done, at their highest supported version.
    let bound: Vec<(u32, String, u32)> = binds(&requests).into_iter().map(|b| (b.0, b.1, b.2)).collect();
    let expected: Vec<(u32, String, u32)> = [
        (OUTPUT_A, "wl_output", 4),
        (OUTPUT_B, "wl_output", 4),
        (1, "wl_compositor", 1),
        (2, "wl_shm", 1),
        (3, "wp_viewporter", 1),
        (4, "zwlr_layer_shell_v1", 1),
        (5, "wl_seat", 3),
    ]
    .into_iter()
    .map(|(n, s, v)| (n, s.to_string(), v))
    .collect();
    assert_eq!(bound, expected);

    let shm = bound_id(&requests, "wl_shm");
    let compositor = bound_id(&requests, "wl_compositor");
    let create_pool = requests.iter().find(|r| (r.object_id, r.opcode) == (shm, SHM_CREATE_POOL)).unwrap();
    let pool = create_pool.u32_at(0);
    assert_eq!(create_pool.u32_at(4), 4, "pool size: one ARGB8888 pixel");
    let buffer = new_id_of(&requests, pool, POOL_CREATE_BUFFER);
    let tail: Vec<Request> = requests
        .iter()
        .skip_while(|r| r.object_id != shm || r.opcode != SHM_CREATE_POOL)
        .cloned()
        .collect();
    let region = new_id_of(&requests, compositor, COMPOSITOR_CREATE_REGION);
    assert_eq!(
        tail,
        [
            req(shm, SHM_CREATE_POOL, &[pool, 4]),
            // offset 0, 1x1, stride 4, ARGB8888
            req(pool, POOL_CREATE_BUFFER, &[buffer, 0, 1, 1, 4, 0]),
            req(pool, POOL_DESTROY, &[]),
            req(compositor, COMPOSITOR_CREATE_REGION, &[region]),
        ]
    );

    // The pool's fd: a 4-byte in-memory file of zeros, the one transparent pixel.
    let fds: Vec<_> = batches.into_iter().flat_map(|b| b.fds).collect();
    assert_eq!(fds.len(), 1);
    let file = File::from(fds.into_iter().next().unwrap());
    assert_eq!(file.metadata().unwrap().len(), 4);
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut &file, &mut bytes).unwrap();
    assert_eq!(bytes, [0; 4]);
}

#[test]
fn setup_without_a_needed_global_is_unsupported() {
    for missing in ["wl_compositor", "wl_shm", "wp_viewporter", "zwlr_layer_shell_v1", "wl_seat"] {
        let globals: Vec<_> = GLOBALS.into_iter().filter(|g| g.1 != missing).collect();
        let err = err_of(try_setup(&globals));
        assert_eq!(err.kind(), ErrorKind::Unsupported, "{missing}: {err}");
        assert!(err.to_string().contains(missing), "{err}");
    }
}

#[test]
fn an_output_below_version_4_or_a_seat_below_version_3_is_unsupported() {
    let mut globals = GLOBALS;
    globals[6] = (OUTPUT_B, "wl_output", 3);
    let err = err_of(try_setup(&globals));
    assert_eq!(err.kind(), ErrorKind::Unsupported, "{err}");

    let mut globals = GLOBALS;
    globals[4] = (5, "wl_seat", 2);
    let err = err_of(try_setup(&globals));
    assert_eq!(err.kind(), ErrorKind::Unsupported, "{err}");
}

// --- when there is nothing to locate with ---

#[test]
fn locate_pointer_is_false_before_the_setup_is_done() {
    let comp = RawCompositor::new();
    let mut session = WlPointerSession::start(WlBufferedStream::connect(comp.path()).unwrap(), NAMESPACE).unwrap();
    let peer = comp.accept();
    assert!(!session.locate_pointer().unwrap());
    assert!(session.next_deadline().is_none());
    session.flush().unwrap();
    assert_eq!(peer.requests().len(), 2, "only get_registry and sync");
}

#[test]
fn locate_pointer_is_false_without_a_pointer() {
    let mut rig = rig_without_pointer();
    assert!(!rig.session.locate_pointer().unwrap());

    // A keyboard is not a pointer.
    rig.send(&[capabilities(rig.ids.seat, CAPABILITY_KEYBOARD)]);
    assert!(rig.events().is_empty());
    assert!(!rig.session.locate_pointer().unwrap());
    assert!(rig.session.next_deadline().is_none());
    assert!(rig.requests().is_empty(), "no pointer, no surface");
}

#[test]
fn locate_pointer_is_false_without_outputs() {
    let globals: Vec<_> = GLOBALS.into_iter().filter(|g| g.1 != "wl_output").collect();
    let (mut session, peer, _comp, requests) = try_setup(&globals).unwrap();
    let seat = bound_id(&requests, "wl_seat");
    peer.send(&capabilities(seat, CAPABILITY_POINTER));
    assert!(session.try_next_event().unwrap().is_none());
    assert!(!session.locate_pointer().unwrap());
    session.flush().unwrap();
    let requests = peer.requests();
    assert_eq!(
        requests.iter().map(|r| (r.object_id, r.opcode)).collect::<Vec<_>>(),
        [(seat, SEAT_GET_POINTER)]
    );
}

// --- locating ---

#[test]
fn locate_puts_a_backdrop_on_every_output_and_maps_the_dummy_surface_after_all_of_them() {
    let mut rig = rig();
    let (located, created) = rig.locate_with_requests();
    assert_eq!(located.backdrops.len(), 2);
    assert!(rig.session.next_deadline().is_some());
    let a = rig.backdrop_on(&located, OUTPUT_A);
    let b = rig.backdrop_on(&located, OUTPUT_B);
    let d = located.dummy;

    // The creation requests, exactly (the layer surface requests checked in "locate"): each backdrop
    // full-output over everything, then the dummy 1x1 without input, each committed without a buffer.
    let shape: Vec<(u32, u16)> = created
        .iter()
        .filter(|r| r.object_id != rig.ids.compositor && r.object_id != rig.ids.viewporter && r.object_id != rig.ids.layer_shell)
        .map(|r| (r.object_id, r.opcode))
        .collect();
    let mut expected = Vec::new();
    for backdrop in &located.backdrops {
        expected.extend([
            (backdrop.layer, LAYER_SET_ANCHOR),
            (backdrop.layer, LAYER_SET_EXCLUSIVE_ZONE),
            (backdrop.surface, SURFACE_COMMIT),
        ]);
    }
    expected.extend([
        (d.layer, LAYER_SET_SIZE),
        (d.surface, SURFACE_SET_INPUT_REGION),
        (d.surface, SURFACE_COMMIT),
    ]);
    assert_eq!(shape, expected);
    assert_eq!(created.len(), 2 * 6 + 5, "{created:?}");
    let anchors: Vec<u32> = created
        .iter()
        .filter(|r| r.opcode == LAYER_SET_ANCHOR && r.body.len() == 4)
        .map(|r| r.u32_at(0))
        .collect();
    assert_eq!(anchors, [ANCHOR_ALL, ANCHOR_ALL]);
    let zones: Vec<i32> = created
        .iter()
        .filter(|r| (r.object_id, r.opcode) == (a.layer, LAYER_SET_EXCLUSIVE_ZONE) || (r.object_id, r.opcode) == (b.layer, LAYER_SET_EXCLUSIVE_ZONE))
        .map(|r| r.u32_at(0) as i32)
        .collect();
    assert_eq!(zones, [-1, -1]);
    let region: Vec<u32> = created
        .iter()
        .filter(|r| r.opcode == SURFACE_SET_INPUT_REGION)
        .map(|r| r.u32_at(0))
        .collect();
    assert_eq!(region, [rig.ids.region]);

    // The dummy's configure is held while a backdrop is unmapped.
    rig.send(&[configure(d.layer, 30, 1, 1), configure(a.layer, 31, 1280, 720)]);
    assert!(rig.events().is_empty());
    assert_eq!(rig.requests(), rig.backdrop_mapped(&a, 31, 1280, 720));

    // The last backdrop maps, then the dummy.
    rig.send(&[configure(b.layer, 32, 1280, 720)]);
    assert!(rig.events().is_empty());
    let mut expected = rig.backdrop_mapped(&b, 32, 1280, 720);
    expected.extend(rig.dummy_mapped(&d, 30));
    assert_eq!(rig.requests(), expected);

    // Every later configure is answered too; the dummy is not mapped twice.
    rig.send(&[configure(a.layer, 33, 1920, 1080)]);
    assert!(rig.events().is_empty());
    assert_eq!(rig.requests(), rig.backdrop_mapped(&a, 33, 1920, 1080));
}

#[test]
fn a_dummy_configured_after_the_backdrops_maps_at_once() {
    let mut rig = rig();
    let located = rig.locate();
    let events: Vec<Vec<u8>> = located.backdrops.iter().map(|b| configure(b.layer, 1, 1280, 720)).collect();
    rig.send(&events);
    assert!(rig.events().is_empty());
    rig.requests();
    rig.send(&[configure(located.dummy.layer, 9, 1, 1)]);
    assert!(rig.events().is_empty());
    assert_eq!(rig.requests(), rig.dummy_mapped(&located.dummy, 9));
}

#[test]
fn a_zero_size_configure_is_left_unanswered_and_keeps_the_dummy_surface_waiting() {
    let mut rig = rig();
    let located = rig.locate();
    let a = rig.backdrop_on(&located, OUTPUT_A);
    let b = rig.backdrop_on(&located, OUTPUT_B);
    rig.send(&[
        configure(a.layer, 1, 1280, 720),
        configure(b.layer, 2, 0, 720),
        configure(located.dummy.layer, 3, 1, 1),
    ]);
    assert!(rig.events().is_empty());
    assert_eq!(rig.requests(), rig.backdrop_mapped(&a, 1, 1280, 720));
}

#[test]
fn a_closed_backdrop_is_destroyed_and_no_longer_holds_the_dummy_surface() {
    let mut rig = rig();
    let located = rig.locate();
    let a = rig.backdrop_on(&located, OUTPUT_A);
    let b = rig.backdrop_on(&located, OUTPUT_B);
    rig.send(&[configure(a.layer, 1, 1280, 720), configure(located.dummy.layer, 2, 1, 1)]);
    assert!(rig.events().is_empty());
    rig.requests();

    rig.send(&[closed(b.layer)]);
    assert!(rig.events().is_empty());
    let mut expected = vec![
        req(b.layer, LAYER_DESTROY, &[]),
        req(b.viewport, VIEWPORT_DESTROY, &[]),
        req(b.surface, SURFACE_DESTROY, &[]),
    ];
    expected.extend(rig.dummy_mapped(&located.dummy, 2));
    assert_eq!(rig.requests(), expected);
}

#[test]
fn a_closed_dummy_surface_is_destroyed() {
    let mut rig = rig();
    let located = rig.locate();
    rig.send(&[closed(located.dummy.layer)]);
    assert!(rig.events().is_empty());
    assert_eq!(
        rig.requests(),
        [
            req(located.dummy.layer, LAYER_DESTROY, &[]),
            req(located.dummy.surface, SURFACE_DESTROY, &[])
        ]
    );
}

#[test]
fn the_pointer_entering_a_backdrop_is_the_placement() {
    let mut rig = rig();
    let located = rig.locate_and_map();
    let b = rig.backdrop_on(&located, OUTPUT_B);
    rig.send(&[pointer_enter(rig.ids.pointer, b.surface, 100.5, 40.25)]);
    let events = rig.events();
    assert_eq!(events.len(), 1);
    assert_eq!(placement(&events[0]), (Some("DP-1"), Some((100.5, 40.25))));
    assert!(rig.session.next_deadline().is_none());
    assert!(rig.session.on_timeout(Instant::now() + Duration::from_secs(1)).is_none());

    // Not locating any more: another enter on a backdrop is nothing.
    rig.send(&[pointer_enter(rig.ids.pointer, rig.backdrop_on(&located, OUTPUT_A).surface, 1.0, 1.0)]);
    assert!(rig.events().is_empty());
}

#[test]
fn an_enter_on_a_surface_that_is_not_a_backdrop_is_not_a_placement() {
    let mut rig = rig();
    let located = rig.locate_and_map();
    rig.send(&[pointer_enter(rig.ids.pointer, located.dummy.surface, 0.0, 0.0)]);
    assert!(rig.events().is_empty());
    assert!(rig.session.next_deadline().is_some(), "still locating");
}

#[test]
fn an_unnamed_output_is_placed_without_a_name() {
    let (session, peer, comp, requests) = try_setup(&GLOBALS).unwrap();
    let seat = bound_id(&requests, "wl_seat");
    let mut rig = Rig {
        session,
        peer,
        _comp: comp,
        ids: Ids {
            compositor: bound_id(&requests, "wl_compositor"),
            viewporter: bound_id(&requests, "wp_viewporter"),
            layer_shell: bound_id(&requests, "zwlr_layer_shell_v1"),
            seat,
            buffer: 0,
            region: 0,
            outputs: binds(&requests).into_iter().filter(|b| b.1 == "wl_output").map(|b| (b.0, b.3)).collect(),
            pointer: 0,
        },
    };
    rig.send(&[capabilities(seat, CAPABILITY_POINTER)]);
    assert!(rig.events().is_empty());
    rig.ids.pointer = new_id_of(&rig.requests(), seat, SEAT_GET_POINTER);
    let located = rig.locate();
    rig.send(&[pointer_enter(rig.ids.pointer, rig.backdrop_on(&located, OUTPUT_A).surface, 3.0, 4.0)]);
    let events = rig.events();
    assert_eq!(placement(&events[0]), (None, Some((3.0, 4.0))));
}

// --- the deadline ---

#[test]
fn without_an_enter_the_deadline_places_on_the_dummy_surfaces_output_without_a_pointer() {
    let mut rig = rig();
    let located = rig.locate_and_map();
    let deadline = rig.session.next_deadline().expect("a deadline while locating");
    assert!(deadline > Instant::now());
    assert!(deadline <= Instant::now() + Duration::from_millis(250));
    assert!(rig.session.on_timeout(Instant::now()).is_none(), "before the deadline");

    rig.send(&[surface_enter(located.dummy.surface, rig.ids.output(OUTPUT_A))]);
    assert!(rig.events().is_empty());
    let late = rig.session.on_timeout(deadline).expect("placement at the deadline");
    assert_eq!(placement(&late), (Some("HDMI-A-1"), None));
    assert!(rig.session.next_deadline().is_none());
    assert!(rig.session.on_timeout(deadline + Duration::from_secs(1)).is_none());

    // A late enter after the deadline is nothing.
    rig.send(&[pointer_enter(rig.ids.pointer, located.backdrops[0].surface, 1.0, 1.0)]);
    assert!(rig.events().is_empty());
}

#[test]
fn without_any_enter_the_deadline_places_nowhere_in_particular() {
    let mut rig = rig();
    rig.locate();
    let deadline = rig.session.next_deadline().unwrap();
    let late = rig.session.on_timeout(deadline).unwrap();
    assert_eq!(placement(&late), (None, None));
}

#[test]
fn the_dummy_surface_entering_a_removed_output_places_nowhere_in_particular() {
    let mut rig = rig();
    let located = rig.locate_and_map();
    rig.send(&[surface_enter(located.dummy.surface, rig.ids.output(OUTPUT_B)), global_remove(OUTPUT_B)]);
    assert!(rig.events().is_empty());
    let late = rig.session.on_timeout(rig.session.next_deadline().unwrap()).unwrap();
    assert_eq!(placement(&late), (None, None));
}

// --- hide ---

#[test]
fn hide_destroys_the_dummy_surface_and_every_backdrop_and_late_events_for_them_are_dropped() {
    let mut rig = rig();
    let located = rig.locate_and_map();
    let a = rig.backdrop_on(&located, OUTPUT_A);
    let b = rig.backdrop_on(&located, OUTPUT_B);
    let d = located.dummy;
    rig.session.hide().unwrap();
    assert!(rig.session.next_deadline().is_none());
    let destroy = |b: &Backdrop| {
        [
            req(b.layer, LAYER_DESTROY, &[]),
            req(b.viewport, VIEWPORT_DESTROY, &[]),
            req(b.surface, SURFACE_DESTROY, &[]),
        ]
    };
    let mut expected = vec![req(d.layer, LAYER_DESTROY, &[]), req(d.surface, SURFACE_DESTROY, &[])];
    // Backdrops in output order.
    let (first, second) = if a.layer < b.layer { (a, b) } else { (b, a) };
    expected.extend(destroy(&first));
    expected.extend(destroy(&second));
    assert_eq!(rig.requests(), expected);
    assert!(rig.session.on_timeout(Instant::now() + Duration::from_secs(1)).is_none());

    // Protocol-legal: events the compositor sent before it saw the destroys.
    rig.send(&[
        configure(a.layer, 5, 1280, 720),
        closed(b.layer),
        surface_enter(d.surface, rig.ids.output(OUTPUT_A)),
        pointer_enter(rig.ids.pointer, a.surface, 1.0, 1.0),
    ]);
    assert!(rig.events().is_empty());
    assert!(rig.requests().is_empty());

    // Their ids are freed and reused by the next locate.
    let ids = [d.layer, d.surface, a.layer, a.viewport, a.surface, b.layer, b.viewport, b.surface];
    rig.send(&ids.map(delete_id));
    assert!(rig.events().is_empty());
    let again = rig.locate();
    let mut reused: Vec<u32> = again
        .backdrops
        .iter()
        .flat_map(|b| [b.layer, b.viewport, b.surface])
        .chain([again.dummy.layer, again.dummy.surface])
        .collect();
    reused.sort();
    let mut freed = ids.to_vec();
    freed.sort();
    assert_eq!(reused, freed);
}

#[test]
fn hide_when_nothing_is_shown_sends_nothing() {
    let mut rig = rig();
    rig.session.hide().unwrap();
    assert!(rig.requests().is_empty());
}

// --- the re-check ---

#[test]
fn recheck_maps_a_fresh_dummy_surface_and_replaces_the_previous_one() {
    let mut rig = rig();
    rig.session.recheck_pointer_focus().unwrap();
    let requests = rig.requests();
    let surface = new_id_of(&requests, rig.ids.compositor, COMPOSITOR_CREATE_SURFACE);
    let layer = new_id_of(&requests, rig.ids.layer_shell, LAYER_SHELL_GET_LAYER_SURFACE);
    let mut namespace = wire::string(NAMESPACE.as_bytes());
    let mut get_layer = wire::u32s(&[layer, surface, 0, LAYER_OVERLAY]);
    get_layer.append(&mut namespace);
    assert_eq!(
        requests,
        [
            req(rig.ids.compositor, COMPOSITOR_CREATE_SURFACE, &[surface]),
            Request {
                object_id: rig.ids.layer_shell,
                opcode: LAYER_SHELL_GET_LAYER_SURFACE,
                body: get_layer,
            },
            req(layer, LAYER_SET_SIZE, &[1, 1]),
            req(surface, SURFACE_SET_INPUT_REGION, &[rig.ids.region]),
            req(surface, SURFACE_COMMIT, &[]),
        ]
    );

    // No backdrops to wait for: its configure maps it.
    let dummy = Dummy { surface, layer };
    rig.send(&[configure(layer, 4, 1, 1)]);
    assert!(rig.events().is_empty());
    assert_eq!(rig.requests(), rig.dummy_mapped(&dummy, 4));

    rig.session.recheck_pointer_focus().unwrap();
    let requests = rig.requests();
    assert_eq!(requests[..2], [req(layer, LAYER_DESTROY, &[]), req(surface, SURFACE_DESTROY, &[])]);
    assert_eq!(requests.len(), 2 + 5);
}

#[test]
fn recheck_does_nothing_while_locating_or_without_a_pointer() {
    let mut rig = rig();
    rig.locate();
    rig.session.recheck_pointer_focus().unwrap();
    assert!(rig.requests().is_empty());

    let mut rig = rig_without_pointer();
    rig.session.recheck_pointer_focus().unwrap();
    assert!(rig.requests().is_empty());
}

// --- seat and outputs changing ---

#[test]
fn a_pointer_that_goes_away_is_released_and_one_that_comes_back_is_asked_for_again() {
    let mut rig = rig();
    rig.send(&[capabilities(rig.ids.seat, CAPABILITY_KEYBOARD)]);
    assert!(rig.events().is_empty());
    assert_eq!(rig.requests(), [req(rig.ids.pointer, POINTER_RELEASE, &[])]);
    assert!(!rig.session.locate_pointer().unwrap());

    // The same capabilities again change nothing.
    rig.send(&[capabilities(rig.ids.seat, CAPABILITY_KEYBOARD)]);
    assert!(rig.events().is_empty());
    assert!(rig.requests().is_empty());

    rig.send(&[
        delete_id(rig.ids.pointer),
        capabilities(rig.ids.seat, CAPABILITY_POINTER | CAPABILITY_KEYBOARD),
    ]);
    assert!(rig.events().is_empty());
    let requests = rig.requests();
    assert_eq!(
        requests.iter().map(|r| (r.object_id, r.opcode)).collect::<Vec<_>>(),
        [(rig.ids.seat, SEAT_GET_POINTER)]
    );
    assert!(rig.session.locate_pointer().unwrap());
}

#[test]
fn a_removed_output_is_released_and_its_backdrop_no_longer_holds_the_dummy_surface() {
    let mut rig = rig();
    let located = rig.locate();
    let a = rig.backdrop_on(&located, OUTPUT_A);
    let b = rig.backdrop_on(&located, OUTPUT_B);
    rig.send(&[configure(a.layer, 1, 1280, 720), configure(located.dummy.layer, 2, 1, 1)]);
    assert!(rig.events().is_empty());
    rig.requests();

    rig.send(&[global_remove(OUTPUT_B)]);
    assert!(rig.events().is_empty());
    let mut expected = vec![
        req(b.layer, LAYER_DESTROY, &[]),
        req(b.viewport, VIEWPORT_DESTROY, &[]),
        req(b.surface, SURFACE_DESTROY, &[]),
        req(rig.ids.output(OUTPUT_B), OUTPUT_RELEASE, &[]),
    ];
    expected.extend(rig.dummy_mapped(&located.dummy, 2));
    assert_eq!(rig.requests(), expected);

    // Its late name event is dropped; the next locate covers only the output that is left.
    rig.send(&[output_name(rig.ids.output(OUTPUT_B), "DP-1")]);
    assert!(rig.events().is_empty());
    rig.session.hide().unwrap();
    rig.requests();
    assert_eq!(rig.locate().backdrops.len(), 1);
}

#[test]
fn a_removed_output_without_a_backdrop_is_only_released_and_other_removals_are_ignored() {
    let mut rig = rig();
    rig.send(&[global_remove(OUTPUT_A), global_remove(999), global_remove(5)]);
    assert!(rig.events().is_empty());
    assert_eq!(rig.requests(), [req(rig.ids.output(OUTPUT_A), OUTPUT_RELEASE, &[])]);
}

#[test]
fn an_output_announced_later_is_bound_and_covered_by_the_next_locate() {
    let mut rig = rig();
    let mut body = 12u32.to_ne_bytes().to_vec();
    body.extend(wire::string(b"wl_output"));
    body.extend(4u32.to_ne_bytes());
    rig.send(&[wire::msg(REGISTRY, 0, &body)]);
    assert!(rig.events().is_empty());
    let new_output = binds(&rig.requests()).into_iter().find(|b| b.0 == 12).expect("bound").3;
    rig.ids.outputs.push((12, new_output));
    assert_eq!(rig.locate().backdrops.len(), 3);
}

// --- errors ---

#[test]
fn a_display_error_ends_the_session_with_its_message() {
    let mut rig = rig();
    let mut body = wire::u32s(&[rig.ids.layer_shell, 1]);
    body.extend(wire::string(b"invalid layer"));
    rig.send(&[wire::msg(DISPLAY, DISPLAY_ERROR, &body)]);
    let err = err_of(rig.session.try_next_event());
    assert!(err.to_string().contains("invalid layer"), "{err}");
}

#[test]
fn a_malformed_pointer_enter_ends_the_session() {
    let mut rig = rig();
    rig.send(&[wire::msg(rig.ids.pointer, POINTER_ENTER, &wire::u32s(&[1, 2]))]);
    assert_eq!(err_of(rig.session.try_next_event()).kind(), ErrorKind::InvalidData);
}

#[test]
fn a_malformed_output_name_ends_the_session() {
    let mut rig = rig();
    // A string length past the end of the message.
    rig.send(&[wire::msg(rig.ids.output(OUTPUT_A), OUTPUT_NAME, &wire::u32s(&[64]))]);
    assert_eq!(err_of(rig.session.try_next_event()).kind(), ErrorKind::InvalidData);
}

#[test]
fn a_malformed_surface_enter_ends_the_session() {
    let mut rig = rig();
    let located = rig.locate();
    rig.send(&[wire::msg(located.dummy.surface, SURFACE_ENTER, &[])]);
    assert_eq!(err_of(rig.session.try_next_event()).kind(), ErrorKind::InvalidData);
}

#[test]
fn a_malformed_layer_surface_configure_ends_the_session() {
    let mut rig = rig();
    let located = rig.locate();
    rig.send(&[wire::msg(located.dummy.layer, LAYER_CONFIGURE, &wire::u32s(&[1, 1]))]);
    assert_eq!(err_of(rig.session.try_next_event()).kind(), ErrorKind::InvalidData);
}
