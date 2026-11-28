//! The `Restore` request: a client picks an entry and the daemon takes the clipboard with it,
//! offering every stored type like a restore on clear. The entry moves to the top of the history
//! before the reply, so a `List` right after the reply already shows it first, and the move is
//! logged, so it survives a restart. An unknown id gets `not_found`; the primary selection is not
//! supported yet and gets `bad_request`.

mod common;

use clipleaf_ipc::{
    client::{Client, error::ClientError},
    protocol::{
        handshake::ErrorCode,
        header::RequestType,
        v1::models::{Formats, List, ListReply, Restore, RestoreReply, Selection},
    },
};
use common::{ipc::*, *};

const TEXT_NAMES: [&str; 5] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING", "TEXT"];
const RESTORE: [u8; 2] = [1, RequestType::Restore as u8];

fn client(daemon: &mut Daemon) -> Client {
    drop(connect(daemon)); // waits until the daemon listens
    Client::connect_handshake(daemon.socket(), 4096, 64 * 1024, Some(GUARD)).expect("handshake")
}

fn restore(client: &mut Client, id: u64, selection: Selection) -> Result<RestoreReply, ClientError> {
    client.call(&Restore {
        id,
        selection,
        formats: Formats::All,
        mime: None,
    })
}

fn ids(client: &mut Client) -> Vec<u64> {
    let reply: ListReply = client
        .call(&List {
            query: None,
            before_seq: None,
            limit: None,
            thumbs: false,
        })
        .expect("List");
    reply.entries.iter().map(|e| e.id).collect()
}

fn error_code(res: Result<RestoreReply, ClientError>) -> ErrorCode {
    match res {
        Err(ClientError::ResponseError(e)) => e.code,
        other => panic!("expected an error reply, got {other:?}"),
    }
}

#[test]
fn a_restored_entry_is_offered_with_every_stored_type_and_is_listed_first_once_the_reply_arrives() {
    let mut daemon = Daemon::start();
    let mut client = client(&mut daemon);
    let image = vec![7u8; 64 * 1024];
    let older = daemon.copy_new(&[(UTF8, b"older text"), (PNG, &image)]).id;
    let newer = daemon.copy_new(&[(UTF8, b"newer")]).id;

    assert_eq!(restore(&mut client, older, Selection::Clipboard).expect("Restore"), RestoreReply {});
    // No polling: the reply is sent only after the move to the top is visible.
    assert_eq!(ids(&mut client), [older, newer]);

    let source = daemon.wait_restore();
    let mut expected: Vec<&str> = vec![PNG];
    expected.extend(TEXT_NAMES);
    assert_eq!(source.mimes[..6], expected[..], "{:?}", source.mimes);
    assert!(source.mimes[6].starts_with("x-clipleaf/"), "{:?}", source.mimes);
    assert_eq!(daemon.paste(source.id, b"UTF8_STRING"), b"older text");
    assert!(daemon.paste(source.id, PNG.as_bytes()) == image, "image bytes differ");

    match daemon.next_record() {
        wal::Record::Touch { id, .. } => assert_eq!(id, older),
        other => panic!("expected the Touch of the restored entry, got {other:?}"),
    }
}

#[test]
fn a_copy_after_a_restore_is_listed_above_the_restored_entry() {
    let mut daemon = Daemon::start();
    let mut client = client(&mut daemon);
    let a = daemon.copy_new(&[(UTF8, b"a")]).id;
    let b = daemon.copy_new(&[(UTF8, b"b")]).id;
    restore(&mut client, a, Selection::Clipboard).expect("Restore");
    let source = daemon.wait_restore();
    assert!(matches!(daemon.next_record(), wal::Record::Touch { id, .. } if id == a));

    // What the compositor sends next: our own offer as the selection, which records nothing.
    let own = daemon.new_offer();
    let mimes: Vec<&str> = source.mimes.iter().map(String::as_str).collect();
    daemon.send(&[offer(own, &mimes), selection(own)]);
    let c = daemon.copy_new(&[(UTF8, b"c")]).id;
    assert_eq!(ids(&mut client), [c, a, b]);
}

#[test]
fn the_restored_entry_stays_first_after_a_restart() {
    let state = StateDir::new();
    let mut daemon = Daemon::start_in(&state);
    let mut client = client(&mut daemon);
    let a = daemon.copy_new(&[(UTF8, b"a")]).id;
    let b = daemon.copy_new(&[(UTF8, b"b")]).id;
    restore(&mut client, a, Selection::Clipboard).expect("Restore");
    assert!(matches!(daemon.next_record(), wal::Record::Touch { id, .. } if id == a));
    drop(client);
    daemon.stop();

    let mut daemon = Daemon::start_in(&state);
    let mut client = self::client(&mut daemon);
    assert_eq!(ids(&mut client), [a, b]);
}

#[test]
fn an_unknown_id_gets_not_found_and_takes_no_selection() {
    let mut daemon = Daemon::start();
    let mut client = client(&mut daemon);
    let a = daemon.copy_new(&[(UTF8, b"a")]).id;

    assert_eq!(error_code(restore(&mut client, a + 1000, Selection::Clipboard)), ErrorCode::NotFound);
    // The connection stays usable, and the next selection the daemon sets is this restore's.
    restore(&mut client, a, Selection::Clipboard).expect("Restore");
    let source = daemon.wait_restore();
    assert_eq!(daemon.paste(source.id, UTF8.as_bytes()), b"a");
    assert_eq!(daemon.sets().len(), 1, "{:?}", daemon.sets());
}

#[test]
fn the_primary_selection_gets_bad_request_and_the_connection_stays_usable() {
    let mut daemon = Daemon::start();
    let mut client = client(&mut daemon);
    let a = daemon.copy_new(&[(UTF8, b"a")]).id;

    for selection in [Selection::Primary, Selection::Both] {
        assert_eq!(error_code(restore(&mut client, a, selection)), ErrorCode::BadRequest, "{selection:?}");
    }
    restore(&mut client, a, Selection::Clipboard).expect("Restore");
    let source = daemon.wait_restore();
    assert_eq!(daemon.sets().len(), 1, "{:?}", daemon.sets());
    assert_eq!(daemon.paste(source.id, UTF8.as_bytes()), b"a");
}

#[test]
fn a_restore_that_does_not_decode_gets_bad_request_with_its_id_and_the_connection_stays_usable() {
    let mut daemon = Daemon::start();
    let mut conn = Conn::ready(&mut daemon);
    conn.send(&raw_frame(RESTORE, 2, b"not cbor"));
    conn.recv_error(2, ErrorCode::BadRequest);
    conn.assert_usable(3);
}
