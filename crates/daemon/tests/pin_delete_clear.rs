//! `Pin`, `Delete` and `Clear` through the real `clipleafd` binary (PROTOCOL.md §6): what `List`
//! and the events show once the reply arrives, what the WAL keeps across a restart, eviction with
//! pinned entries, and the clipboard when the entry it holds is removed.
//!
//! The history's limit is 100 entries. A test waits for a change through a subscriber that reads:
//! every copy ends with the `SelectionChanged` that names it, so `copy_seen` returns once the copy
//! is visible to every client.

mod common;

use clipleaf_ipc::{
    client::{Client, error::ClientError},
    protocol::{
        handshake::ErrorCode,
        v1::models::{
            Clear, ClearReply, Delete, DeleteReply, EntrySummary, Event, EventSelection, Formats, List, ListReply, Pin, PinReply, Removed, Restore,
            Selection, SelectionChanged, Subscribe,
        },
    },
};
use common::{ipc::*, *};

const LIMIT: usize = 100;

fn client(daemon: &mut Daemon) -> Client {
    drop(connect(daemon)); // waits until the daemon listens
    Client::connect_handshake(daemon.socket(), 4096, 64 * 1024, Some(GUARD)).expect("handshake")
}

fn subscribe(client: &mut Client) {
    client.call(&Subscribe { thumbs: false }).expect("Subscribe");
}

/// Every entry, newest first, paged by `before_seq`.
fn list_all(client: &mut Client) -> Vec<EntrySummary> {
    let mut entries: Vec<EntrySummary> = Vec::new();
    loop {
        let page: ListReply = client
            .call(&List {
                query: None,
                before_seq: entries.last().map(|e| e.seq),
                limit: None,
                thumbs: false,
            })
            .expect("List");
        let done = page.remaining == 0;
        entries.extend(page.entries);
        if done {
            return entries;
        }
    }
}

fn ids(entries: &[EntrySummary]) -> Vec<u64> {
    entries.iter().map(|e| e.id).collect()
}

fn pin(client: &mut Client, id: u64, pinned: bool) -> Result<PinReply, ClientError> {
    client.call(&Pin { id, pinned })
}

fn delete(client: &mut Client, id: u64) -> Result<DeleteReply, ClientError> {
    client.call(&Delete { id })
}

fn clear(client: &mut Client, include_pinned: bool) -> ClearReply {
    client.call(&Clear { include_pinned }).expect("Clear")
}

fn restore(client: &mut Client, id: u64) {
    client
        .call(&Restore {
            id,
            selection: Selection::Clipboard,
            formats: Formats::All,
            mime: None,
        })
        .expect("Restore");
}

fn error_code<T: std::fmt::Debug>(res: Result<T, ClientError>) -> ErrorCode {
    match res {
        Err(ClientError::ResponseError(e)) => e.code,
        other => panic!("expected an error reply, got {other:?}"),
    }
}

/// The next event, read from the socket if none is queued; fails after `GUARD` of silence.
fn next(client: &mut Client) -> Event {
    client.next_event(Some(GUARD)).expect("an event").expect("no event within GUARD")
}

/// Events until (and including) the next `SelectionChanged` of the clipboard.
fn until_selection(client: &mut Client) -> Vec<Event> {
    let mut events = Vec::new();
    loop {
        let event = next(client);
        let done = matches!(&event, Event::SelectionChanged(s) if s.selection == EventSelection::Clipboard);
        events.push(event);
        if done {
            return events;
        }
    }
}

fn sel(id: Option<u64>) -> Event {
    Event::SelectionChanged(SelectionChanged {
        selection: EventSelection::Clipboard,
        id,
    })
}

fn removed(id: u64) -> Event {
    Event::Removed(Removed { id })
}

/// One copy of `text`, and its events up to the selection that names it, as `reader` sees them.
fn copy_seen(daemon: &mut Daemon, reader: &mut Client, text: &[u8]) -> Vec<Event> {
    daemon.copy(&[(UTF8, text)]);
    until_selection(reader)
}

/// The id a new copy's events added.
fn added_id(events: &[Event]) -> u64 {
    let ids: Vec<u64> = events
        .iter()
        .filter_map(|e| match e {
            Event::Added(a) => Some(a.entry.id),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 1, "expected one Added in {events:?}");
    ids[0]
}

fn removed_ids(events: &[Event]) -> Vec<u64> {
    let mut ids: Vec<u64> = events
        .iter()
        .filter_map(|e| match e {
            Event::Removed(r) => Some(r.id),
            _ => None,
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn updated_pinned(event: &Event) -> (u64, bool) {
    match event {
        Event::Updated(u) => (u.entry.id, u.entry.pinned),
        other => panic!("expected an Updated, got {other:?}"),
    }
}

fn has_payload(state: &StateDir, id: u64) -> bool {
    state.payload_files().iter().any(|(name, _)| id_and_type(name).0 == id)
}

fn text(i: usize) -> Vec<u8> {
    format!("entry {i}").into_bytes()
}

#[test]
fn a_pinned_entry_keeps_its_seq_and_place_and_is_still_pinned_after_a_restart() {
    let state = StateDir::new();
    let mut daemon = Daemon::start_in(&state);
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    let older = added_id(&copy_seen(&mut daemon, &mut c, b"older"));
    let newer = added_id(&copy_seen(&mut daemon, &mut c, b"newer"));
    let before = list_all(&mut c);

    pin(&mut c, older, true).expect("Pin");
    // No polling: the reply is sent only after the change is visible.
    let after = list_all(&mut c);
    assert_eq!(ids(&after), [newer, older]);
    assert!(after[1].pinned && !after[0].pinned);
    assert_eq!(after[1].seq, before[1].seq);
    assert_eq!(updated_pinned(&next(&mut c)), (older, true));
    daemon.next_insert();
    daemon.next_insert();
    assert_eq!(daemon.next_record(), wal::Record::Pin { id: older, pinned: true });

    // The state it already has: no event, no record.
    pin(&mut c, older, true).expect("Pin again");
    let events = copy_seen(&mut daemon, &mut c, b"third");
    assert_eq!(events.len(), 2, "only the copy's Added and selection: {events:?}");
    assert_eq!(daemon.next_insert().id, added_id(&events));

    assert_eq!(error_code(pin(&mut c, 9999, true)), ErrorCode::NotFound);

    daemon.stop();
    let mut daemon = Daemon::start_in(&state);
    let mut c = client(&mut daemon);
    let restored = list_all(&mut c);
    let pinned: Vec<(u64, bool)> = restored.iter().map(|e| (e.id, e.pinned)).collect();
    assert!(pinned.contains(&(older, true)) && pinned.contains(&(newer, false)), "{pinned:?}");
}

#[test]
fn pinned_entries_are_never_evicted_and_an_unpinned_one_goes_with_the_next_copy() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    let kept = added_id(&copy_seen(&mut daemon, &mut c, b"keep me"));
    pin(&mut c, kept, true).expect("Pin");
    assert_eq!(updated_pinned(&next(&mut c)), (kept, true));

    // The limit counts unpinned entries only: these fill it without an eviction.
    let mut events = Vec::new();
    let rest: Vec<u64> = (0..LIMIT)
        .map(|i| {
            let seen = copy_seen(&mut daemon, &mut c, &text(i));
            events.extend(seen.iter().cloned());
            added_id(&seen)
        })
        .collect();
    assert_eq!(removed_ids(&events), [] as [u64; 0]);
    assert_eq!(list_all(&mut c).len(), LIMIT + 1);

    let events = copy_seen(&mut daemon, &mut c, b"one over");
    assert_eq!(removed_ids(&events), [rest[0]], "the oldest unpinned entry goes: {events:?}");

    // Unpinned over the limit: nothing goes until the next copy, which evicts down to the limit.
    pin(&mut c, kept, false).expect("unpin");
    assert_eq!(updated_pinned(&next(&mut c)), (kept, false));
    assert_eq!(list_all(&mut c).len(), LIMIT + 1);
    let events = copy_seen(&mut daemon, &mut c, b"two over");
    let mut expected = vec![kept, rest[1]];
    expected.sort_unstable();
    assert_eq!(removed_ids(&events), expected, "{events:?}");
    assert_eq!(list_all(&mut c).len(), LIMIT);
}

#[test]
fn a_deleted_entry_is_gone_from_the_list_its_files_and_the_compacted_log_also_after_a_restart() {
    let state = StateDir::new();
    let mut daemon = Daemon::start_in(&state);
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    let kept = added_id(&copy_seen(&mut daemon, &mut c, b"kept"));
    let gone = added_id(&copy_seen(&mut daemon, &mut c, &vec![b'x'; 64 * 1024]));
    assert!(has_payload(&state, gone));
    let salt = wal::salt_of(&state.wal_bytes());

    delete(&mut c, gone).expect("Delete");
    assert_eq!(ids(&list_all(&mut c)), [kept]);
    // The app's copy was that entry: the clipboard stays, its entry is gone.
    assert_eq!(until_selection(&mut c), [removed(gone), sel(None)]);

    let records = daemon.wait_compacted(salt);
    assert!(
        matches!(&records[..], [wal::Record::Insert(i)] if i.id == kept),
        "only the kept entry is left in the log: {records:?}"
    );
    assert!(!has_payload(&state, gone), "{:?}", state.payload_files());

    daemon.stop();
    let mut daemon = Daemon::start_in(&state);
    let mut c = client(&mut daemon);
    assert_eq!(ids(&list_all(&mut c)), [kept]);
}

#[test]
fn a_pinned_entry_can_be_deleted_and_an_unknown_id_is_not_found() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    let id = added_id(&copy_seen(&mut daemon, &mut c, b"pinned"));
    pin(&mut c, id, true).expect("Pin");

    delete(&mut c, id).expect("Delete");
    assert!(list_all(&mut c).is_empty());
    assert_eq!(error_code(delete(&mut c, id)), ErrorCode::NotFound);
}

#[test]
fn when_the_daemon_offers_a_deleted_entry_it_offers_the_newest_one_left_instead() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    let older = added_id(&copy_seen(&mut daemon, &mut c, b"older"));
    let newer = added_id(&copy_seen(&mut daemon, &mut c, b"newer"));
    restore(&mut c, older);
    daemon.wait_restore();
    // The selection first, then the index's move to the top.
    assert_eq!(until_selection(&mut c), [sel(Some(older))]);
    assert_eq!(updated_pinned(&next(&mut c)), (older, false));

    delete(&mut c, older).expect("Delete");
    let source = daemon.wait_restore();
    assert_eq!(daemon.paste(source.id, UTF8.as_bytes()), b"newer");
    assert_eq!(until_selection(&mut c), [removed(older), sel(Some(newer))]);
}

#[test]
fn deleting_the_only_entry_the_daemon_offers_empties_the_clipboard() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    let only = added_id(&copy_seen(&mut daemon, &mut c, b"only"));
    restore(&mut c, only);
    daemon.wait_restore();
    // The clipboard already named it: only the move to the top.
    assert_eq!(updated_pinned(&next(&mut c)), (only, false));

    delete(&mut c, only).expect("Delete");
    let set = daemon.next_set_selection();
    assert!(!set.primary && set.source == 0, "a NULL selection: {set:?}");
    assert_eq!(until_selection(&mut c), [removed(only), sel(None)]);
}

#[test]
fn an_apps_copy_stays_when_its_entry_is_deleted() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    let id = added_id(&copy_seen(&mut daemon, &mut c, b"the app's"));

    delete(&mut c, id).expect("Delete");
    assert_eq!(until_selection(&mut c), [removed(id), sel(None)]);
    // A later copy has been through the Wayland thread after the removal check.
    copy_seen(&mut daemon, &mut c, b"later");
    assert!(daemon.sets().is_empty(), "the daemon took the clipboard: {:?}", daemon.sets());
}

#[test]
fn clear_keeps_the_pinned_entries_sends_one_cleared_and_compacts_the_log_to_them() {
    let state = StateDir::new();
    let mut daemon = Daemon::start_in(&state);
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    copy_seen(&mut daemon, &mut c, b"a");
    let big = added_id(&copy_seen(&mut daemon, &mut c, &vec![b'x'; 64 * 1024]));
    let kept = added_id(&copy_seen(&mut daemon, &mut c, b"pinned"));
    pin(&mut c, kept, true).expect("Pin");
    assert_eq!(updated_pinned(&next(&mut c)), (kept, true));
    copy_seen(&mut daemon, &mut c, b"last");
    let salt = wal::salt_of(&state.wal_bytes());

    assert_eq!(clear(&mut c, false).removed, 3);
    assert_eq!(ids(&list_all(&mut c)), [kept]);
    // One Cleared, not a Removed per entry, then the app's copy that was removed too.
    assert_eq!(until_selection(&mut c), [Event::Cleared, sel(None)]);

    let records = daemon.wait_compacted(salt);
    assert!(
        matches!(&records[..], [wal::Record::Insert(i)] if i.id == kept && i.pinned),
        "only the pinned entry is left in the log: {records:?}"
    );
    assert!(!has_payload(&state, big), "{:?}", state.payload_files());

    daemon.stop();
    let mut daemon = Daemon::start_in(&state);
    let mut c = client(&mut daemon);
    let restored = list_all(&mut c);
    assert_eq!(ids(&restored), [kept]);
    assert!(restored[0].pinned);
}

#[test]
fn a_clear_with_nothing_to_remove_sends_no_event_and_include_pinned_empties_the_history() {
    let mut daemon = Daemon::start();
    let mut c = client(&mut daemon);
    subscribe(&mut c);
    let kept = added_id(&copy_seen(&mut daemon, &mut c, b"pinned"));
    pin(&mut c, kept, true).expect("Pin");
    assert_eq!(updated_pinned(&next(&mut c)), (kept, true));

    assert_eq!(clear(&mut c, false).removed, 0);
    let events = copy_seen(&mut daemon, &mut c, b"later");
    assert_eq!(events.len(), 2, "no Cleared before the copy's events: {events:?}");

    assert_eq!(clear(&mut c, true).removed, 2);
    assert!(list_all(&mut c).is_empty());
    assert_eq!(until_selection(&mut c), [Event::Cleared, sel(None)]);
}
