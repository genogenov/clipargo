//! The zwlr_data_control_manager_v1 fallback against the scripted raw peer: which manager is
//! bound, and the primary selection, which zwlr only has from version 2 on. Everything after the
//! bind is the same wire protocol as ext, so raw_session.rs covers the rest.

mod helpers;

use std::io::ErrorKind;

use clipargo_test_common::{fds, raw::wire};
use helpers::*;

const ZWLR: &str = "zwlr_data_control_manager_v1";
const EXT: &str = "ext_data_control_manager_v1";

/// The interface name and version of the manager bind (the third request, after
/// get_registry and sync), and the get_data_device after it.
fn bound_manager(requests: &[wire::Request]) -> (Vec<u8>, u32) {
    let bind = &requests[2];
    assert_eq!((bind.object_id, bind.opcode), (REGISTRY, REGISTRY_BIND));
    let (name, next) = bind.string_at(4);
    assert_eq!(bind.u32_at(next + 4), MANAGER);
    assert_eq!((requests[4].object_id, requests[4].opcode), (MANAGER, MANAGER_GET_DATA_DEVICE));
    (name.to_vec(), bind.u32_at(next))
}

#[test]
fn without_ext_zwlr_is_bound_and_carries_both_selections() {
    let mut rig = try_rig(&[(1, "wl_seat", 1), (8, ZWLR, 5)]).unwrap();
    // version 5 is clamped to the 2 we implement
    assert_eq!(bound_manager(&rig.flush_and_drain()), (ZWLR.as_bytes().to_vec(), 2));
    assert!(rig.session.supports_primary_selection());

    let source = rig.session.create_data_source().unwrap();
    rig.session.set_selection(source.local_id).unwrap();
    rig.session.set_primary_selection(source.local_id).unwrap();
    let requests = rig.flush_and_drain();
    let device_requests: Vec<_> = requests
        .iter()
        .filter(|r| r.object_id == DEVICE)
        .map(|r| (r.opcode, r.u32_at(0)))
        .collect();
    assert_eq!(
        device_requests,
        [(DEVICE_SET_SELECTION, source.local_id), (DEVICE_SET_PRIMARY_SELECTION, source.local_id)]
    );

    rig.send_events(&[
        new_offer(OFFER_A, "text/plain"),
        selection(OFFER_A),
        new_offer(OFFER_B, "image/png"),
        primary_selection(OFFER_B),
        done(CALLBACK),
    ]);
    let mut events = Vec::new();
    while !matches!(events.last(), Some(clipargo_core::WlSessionEvent::SyncDone { .. })) {
        events.push(rig.session.next_event().unwrap());
    }
    assert_eq!(
        kinds(&events),
        [("selection", Some(OFFER_A)), ("primary", Some(OFFER_B)), ("sync", Some(CALLBACK))]
    );
}

#[test]
fn zwlr_version_1_refuses_the_primary_selection_without_sending_anything() {
    let mut rig = try_rig(&[(1, "wl_seat", 1), (8, ZWLR, 1)]).unwrap();
    assert_eq!(bound_manager(&rig.flush_and_drain()), (ZWLR.as_bytes().to_vec(), 1));
    assert!(!rig.session.supports_primary_selection());

    let source = rig.session.create_data_source().unwrap();
    rig.flush_and_drain();
    assert_eq!(err_of(rig.session.set_primary_selection(source.local_id)).kind(), ErrorKind::Unsupported);
    let (_payload, fd) = fds::channel();
    assert_eq!(err_of(rig.session.receive_offer(true, None, fd)).kind(), ErrorKind::Unsupported);
    assert!(rig.flush_and_drain().is_empty(), "a request the compositor doesn't know was sent");

    // the clipboard itself works as with ext
    rig.session.set_selection(source.local_id).unwrap();
    let requests = rig.flush_and_drain();
    assert_eq!(
        requests.iter().map(|r| (r.object_id, r.opcode)).collect::<Vec<_>>(),
        [(DEVICE, DEVICE_SET_SELECTION)]
    );
}

#[test]
fn ext_is_bound_when_both_are_offered() {
    let mut rig = try_rig(&[(1, "wl_seat", 1), (8, ZWLR, 2), (54, EXT, 1)]).unwrap();
    assert_eq!(bound_manager(&rig.flush_and_drain()), (EXT.as_bytes().to_vec(), 1));
}

#[test]
fn without_either_manager_initialize_names_both() {
    let Err(err) = try_rig(&[(1, "wl_seat", 1)]) else {
        panic!("initialized without a data-control manager");
    };
    assert_eq!(err.kind(), ErrorKind::Unsupported);
    let message = err.to_string();
    assert!(message.contains(EXT) && message.contains(ZWLR), "{message}");
}
